// SPDX-License-Identifier: GPL-3.0-or-later

//! Which channels the networks of a band occupy, and how strongly.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::cairo;
use wavewalk_core::{State, band_range, channels, occupied};
use wavewalk_ie::Band;

use crate::{
    draw, palette,
    plot::{Axis, Occupied, dbm_range, tick_step},
    row,
    table::Entry,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub label: String,
    pub color: usize,
    pub is_selected: bool,
    pub is_stale: bool,
    /// The network does not tell its width. Only its primary channel is known.
    pub is_width_unknown: bool,
    /// In MHz.
    pub ranges: Vec<(u32, u32)>,
    /// As reported.
    pub dbm: f64,
}

impl Shape {
    /// `None` without a signal in dBm or a frequency.
    pub fn new(entry: &Entry, is_selected: bool) -> Option<Self> {
        let row = &entry.row;
        let primary = row.primary_mhz?;
        Some(Self {
            label: row.name(),
            color: entry.color,
            is_selected,
            is_stale: row.state == State::Stale,
            is_width_unknown: row.channel.is_none(),
            ranges: match &row.channel {
                Some(channel) => occupied(channel),
                None => vec![(primary.saturating_sub(10), primary + 10)],
            },
            dbm: row.dbm()?,
        })
    }
}

/// More would cover the graph. The strongest and the selected ones come first.
const MAX_LABELS: usize = 16;

pub struct Data {
    pub band: Band,
    pub shapes: Vec<Shape>,
    pub offset_db: f64,
}

pub struct ChannelGraph {
    area: gtk::DrawingArea,
    data: Rc<RefCell<Data>>,
}

impl ChannelGraph {
    pub fn new() -> Self {
        let data = Rc::new(RefCell::new(Data {
            band: Band::Ghz2,
            shapes: Vec::new(),
            offset_db: 0.0,
        }));
        let area = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .content_height(140)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        area.set_draw_func({
            let data = data.clone();
            move |area, cr, width, height| {
                // Cairo keeps an error in the context. There is nobody to tell.
                let _ = draw(area, cr, (width.into(), height.into()), &data.borrow());
            }
        });
        Self { area, data }
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    pub fn set(&self, mut data: Data) {
        // Strongest first.
        data.shapes.sort_by(|a, b| b.dbm.total_cmp(&a.dbm));
        let strongest: Vec<_> = data
            .shapes
            .iter()
            .take(5)
            .map(|s| format!("{} {} dBm", s.label, row::number(s.dbm + data.offset_db)))
            .collect();
        let description = format!(
            "Channels in {}, {} networks. Strongest: {}",
            data.band,
            data.shapes.len(),
            strongest.join("; ")
        );
        self.area
            .update_property(&[gtk::accessible::Property::Label(&description)]);
        self.data.replace(data);
        self.area.queue_draw();
    }
}

fn draw(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    (width, height): (f64, f64),
    data: &Data,
) -> Result<(), cairo::Error> {
    let foreground = area.color();
    let dark = adw::StyleManager::for_display(&area.display()).is_dark();
    let (from, to) = band_range(data.band);
    let x = Axis {
        from: from.into(),
        to: to.into(),
        from_px: 44.0,
        to_px: (width - 12.0).max(45.0),
    };
    let (low, high) = dbm_range(data.shapes.iter().map(|s| s.dbm + data.offset_db));
    let y = Axis {
        from: low,
        // Room for the labels.
        to: high,
        from_px: (height - 24.0).max(23.0),
        to_px: 22.0,
    };
    draw::dbm_grid(area, cr, &y, (x.from_px, x.to_px))?;

    let ticks: Vec<_> = channels(data.band).collect();
    let apart = match ticks.as_slice() {
        [(_, a), (_, b), ..] => x.px(f64::from(*b)) - x.px(f64::from(*a)),
        _ => 0.0,
    };
    let widest = draw::size(&draw::text(area, "000", false)).0;
    draw::set_color(cr, foreground, 0.7);
    // Counted anew after each gap, so that 100 and 149 have a label too.
    let (mut position, mut last) = (0, None);
    for (number, mhz) in ticks {
        if last.is_some_and(|last| mhz - last > 20) {
            position = 0;
        }
        if position % tick_step(apart, widest + 6.0) == 0 {
            let label = draw::text(area, &number.to_string(), false);
            let left = x.px(mhz.into()) - draw::size(&label).0 / 2.0;
            draw::show(cr, &label, left, y.from_px + 5.0);
        }
        position += 1;
        last = Some(mhz);
    }

    // The strongest and the selected ones on top.
    let (selected, others): (Vec<_>, Vec<_>) = data.shapes.iter().partition(|s| s.is_selected);
    // Many layers of color would hide everything else.
    let fill_others = (1.5 / data.shapes.len().max(1) as f64).min(0.1);
    for shape in others.iter().rev().chain(selected.iter().rev()) {
        let color = palette::color(shape.color, dark);
        let top = y.px_clamped(shape.dbm + data.offset_db);
        let faded = if shape.is_stale { 0.4 } else { 1.0 };
        cr.set_line_width(if shape.is_selected { 3.0 } else { 1.5 });
        if shape.is_width_unknown || shape.is_stale {
            cr.set_dash(&[4.0, 3.0], 0.0);
        }
        for (from, to) in &shape.ranges {
            let (left, right) = (x.px(f64::from(*from)), x.px(f64::from(*to)));
            let slope = ((right - left) * 0.08).min(8.0);
            cr.move_to(left, y.from_px);
            cr.line_to(left + slope, top);
            cr.line_to(right - slope, top);
            cr.line_to(right, y.from_px);
            let fill = if shape.is_selected { 0.35 } else { fill_others };
            draw::set_color(cr, color, fill * faded);
            cr.fill_preserve()?;
            draw::set_color(cr, color, faded);
            cr.stroke()?;
        }
        cr.set_dash(&[], 0.0);
    }

    // The most important labels get the space.
    let mut space = Occupied::default();
    for shape in selected.iter().chain(&others).take(MAX_LABELS) {
        let (Some((from, _)), Some((_, to))) = (shape.ranges.first(), shape.ranges.last()) else {
            continue;
        };
        let (left, right) = (x.px(f64::from(*from)), x.px(f64::from(*to)));
        let label = draw::text(area, &shape.label, shape.is_selected);
        if draw::size(&label).0 > (right - left).max(120.0) {
            draw::shorten(&label, (right - left).max(120.0));
        }
        let (label_width, label_height) = draw::size(&label);
        let start = ((left + right - label_width) / 2.0)
            .min(x.to_px - label_width)
            .max(x.from_px);
        let top = y.px_clamped(shape.dbm + data.offset_db) - label_height - 3.0;
        if space.take(start, top, label_width + 6.0, label_height) {
            // Lines behind the text would make it hard to read.
            let background = if dark { 0.13 } else { 0.98 };
            cr.set_source_rgba(background, background, background, 0.75);
            cr.rectangle(start - 2.0, top, label_width + 4.0, label_height);
            cr.fill()?;
            draw::set_color(cr, palette::color(shape.color, dark), 1.0);
            draw::show(cr, &label, start, top);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;

    #[test]
    fn shapes() {
        let mut entry = Entry {
            row: row(1, "Home", -48),
            color: 3,
            rule: None,
        };
        let shape = Shape::new(&entry, true).unwrap();
        assert_eq!((shape.ranges, shape.dbm), (vec![(5170, 5250)], -48.0));
        assert!(!shape.is_width_unknown);

        entry.row.channel = None;
        let shape = Shape::new(&entry, false).unwrap();
        assert_eq!(shape.ranges, [(5170, 5190)]);
        assert!(shape.is_width_unknown);

        entry.row.signal = None;
        assert_eq!(Shape::new(&entry, false), None, "no guess without a value");
    }
}
