// SPDX-License-Identifier: GPL-3.0-or-later

//! One color per network, the same in every view.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

use gtk::{gdk::RGBA, prelude::*};
use wavewalk_core::Bssid;
use wavewalk_ie::Ssid;

use crate::{row::Row, settings::RuleColor};

/// For the light and the dark style, in the order of use.
const COLORS: [(u32, u32); 9] = [
    (0x1c71d8, 0x78aeed),
    (0xa83a00, 0xffa06b),
    (0x0b6f6a, 0x5fd0c8),
    (0x7a3696, 0xd49aee),
    (0x5e5c64, 0xc0bfbc),
    (0xa82d6b, 0xff9ac6),
    (0x77551f, 0xdcb67c),
    (0x3f6b12, 0xa9d86e),
    (0x4b4fc4, 0xa5a8ff),
];

/// Names are chosen by strangers, who can send new ones without end.
const REMEMBERED: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    /// All radios of a network share a color.
    Name(Ssid),
    Radio(Bssid),
}

/// Remembers which network has which color, also while it is away.
#[derive(Debug, Default)]
pub struct Palette {
    colors: HashMap<Key, usize>,
    /// Keeps the color of a radio when its hidden name becomes known.
    radios: HashMap<Bssid, usize>,
    next: usize,
}

impl Palette {
    /// The number of the color for a network.
    pub fn assign(&mut self, row: &Row) -> usize {
        if let Some(color) = self.radios.get(&row.bssid) {
            return *color;
        }
        let key = match &row.ssid {
            Some(name @ Ssid::Name(_)) => Key::Name(name.clone()),
            _ => Key::Radio(row.bssid),
        };
        let color = *self.colors.entry(key).or_insert_with(|| {
            let color = self.next;
            self.next = (self.next + 1) % COLORS.len();
            color
        });
        self.radios.insert(row.bssid, color);
        color
    }

    /// Forgets networks that are gone, but only if there are too many.
    pub fn limit<'a>(&mut self, present: impl Iterator<Item = &'a Row>) {
        if self.colors.len().max(self.radios.len()) <= REMEMBERED {
            return;
        }
        let (mut names, mut radios) = (HashSet::new(), HashSet::new());
        for row in present {
            names.extend(row.ssid.clone());
            radios.insert(row.bssid);
        }
        self.radios.retain(|bssid, _| radios.contains(bssid));
        self.colors.retain(|key, _| match key {
            Key::Name(name) => names.contains(name),
            Key::Radio(bssid) => radios.contains(bssid),
        });
    }
}

pub fn color(number: usize, dark: bool) -> RGBA {
    let (for_light, for_dark) = COLORS
        .get(number % COLORS.len())
        .copied()
        .unwrap_or_default();
    rgba(if dark { for_dark } else { for_light })
}

fn rgba(hex: u32) -> RGBA {
    let [_, r, g, b] = hex.to_be_bytes();
    let part = |byte| f32::from(byte) / 255.0;
    RGBA::new(part(r), part(g), part(b), 1.0)
}

/// The names of [`COLORS`] in the style sheet.
const CLASSES: [&str; COLORS.len()] = [
    "network-0",
    "network-1",
    "network-2",
    "network-3",
    "network-4",
    "network-5",
    "network-6",
    "network-7",
    "network-8",
];

pub fn css_class(number: usize) -> &'static str {
    let class = CLASSES.get(number % CLASSES.len());
    class.copied().unwrap_or_default()
}

/// Behind text, so they must stay readable with the text color of the style.
fn rule_color(color: RuleColor, dark: bool) -> RGBA {
    let (for_light, for_dark) = match color {
        RuleColor::Yellow => (0xfae3a0, 0x5c4a00),
        RuleColor::Orange => (0xffd3a8, 0x6b3a08),
        RuleColor::Red => (0xffc9c4, 0x6e2420),
        RuleColor::Purple => (0xe6cdf2, 0x4f2c63),
        RuleColor::Blue => (0xc4dcf8, 0x1b426f),
        RuleColor::Green => (0xc9ebc3, 0x1f5130),
    };
    rgba(if dark { for_dark } else { for_light })
}

fn rule_class(color: RuleColor) -> &'static str {
    match color {
        RuleColor::Yellow => "rule-yellow",
        RuleColor::Orange => "rule-orange",
        RuleColor::Red => "rule-red",
        RuleColor::Purple => "rule-purple",
        RuleColor::Blue => "rule-blue",
        RuleColor::Green => "rule-green",
    }
}

/// Sets the class for a rule, or none.
pub fn mark(widget: &gtk::Widget, color: Option<RuleColor>) {
    for other in RuleColor::ALL {
        let class = rule_class(other);
        if color == Some(other) {
            widget.add_css_class(class);
        } else if widget.has_css_class(class) {
            widget.remove_css_class(class);
        }
    }
}

/// Style sheet with one class per color.
pub fn css(dark: bool) -> String {
    let mut css = String::new();
    for number in 0..COLORS.len() {
        let _ = writeln!(
            css,
            ".{} {{ background-color: {}; }}",
            css_class(number),
            color(number, dark)
        );
    }
    for color in RuleColor::ALL {
        let _ = writeln!(
            css,
            ".{} {{ background-color: {}; }}",
            rule_class(color),
            rule_color(color, dark)
        );
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;

    #[test]
    fn radios_with_the_same_name_share_a_color() {
        let mut palette = Palette::default();
        assert_eq!(palette.assign(&row(1, "a", -50)), 0);
        assert_eq!(palette.assign(&row(2, "b", -50)), 1);
        assert_eq!(palette.assign(&row(3, "a", -50)), 0);
        assert_eq!(palette.assign(&row(4, "", -50)), 2);
        assert_eq!(palette.assign(&row(5, "", -50)), 3, "hidden ones differ");
        assert_eq!(palette.assign(&row(4, "a", -50)), 2, "colors are fixed");
    }

    #[test]
    fn colors_repeat() {
        let mut palette = Palette::default();
        let colors: Vec<_> = (0..11)
            .map(|i| palette.assign(&row(i, &i.to_string(), -50)))
            .collect();
        assert_eq!(colors, [0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 1]);
    }

    #[test]
    fn memory_is_limited() {
        let mut palette = Palette::default();
        let stays = row(1, "stays", -50);
        assert_eq!(palette.assign(&row(2, "first", -50)), 0);
        let color = palette.assign(&stays);
        for i in 0..5000u32 {
            let mut other = row(0, &format!("n{i}"), -50);
            let [_, a, b, c] = i.to_be_bytes();
            other.bssid = Bssid([6, 0, 0, a, b, c]);
            palette.assign(&other);
            palette.limit([&stays].into_iter());
        }
        assert!(palette.colors.len() <= REMEMBERED && palette.radios.len() <= REMEMBERED);
        assert_eq!(palette.assign(&stays), color);
    }

    fn luminance(c: RGBA) -> f32 {
        let part = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    }

    fn contrast(a: f32, b: f32) -> f32 {
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// WCAG contrast of at least 3 : 1 for graphical objects, against the
    /// view backgrounds of libadwaita.
    #[test]
    fn colors_are_readable() {
        for (dark, background) in [(false, 1.0), (true, 0.0131)] {
            for number in 0..COLORS.len() {
                let contrast = contrast(luminance(color(number, dark)), background);
                assert!(contrast >= 3.0, "{number} dark {dark}: {contrast}");
            }
        }
    }

    /// WCAG contrast of at least 4.5 : 1 for text. The light style writes in
    /// black with 80 % opacity, the dark one in white.
    #[test]
    fn text_on_rule_colors_is_readable() {
        for rule in RuleColor::ALL {
            let light = rule_color(rule, false);
            let part = |v: f32| v * 0.2;
            let text = RGBA::new(
                part(light.red()),
                part(light.green()),
                part(light.blue()),
                1.0,
            );
            let contrasts = [
                contrast(luminance(text), luminance(light)),
                contrast(1.0, luminance(rule_color(rule, true))),
            ];
            assert!(
                contrasts.iter().all(|c| *c >= 4.5),
                "{rule:?} {contrasts:?}"
            );
        }
    }
}
