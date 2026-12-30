// SPDX-License-Identifier: GPL-3.0-or-later

//! Every element that an access point advertises, decoded and as raw bytes.

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use gtk::{pango, prelude::*};
use wavewalk_core::{Bssid, vendor};
use wavewalk_ie::{Data, Detail, Element};

/// The text of one element.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    title: String,
    id: String,
    lines: Vec<Line>,
    hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    depth: i32,
    name: String,
    value: String,
}

impl Section {
    fn new(element: &Element, sender: Bssid) -> Self {
        fn flatten(details: Vec<Detail>, depth: i32, lines: &mut Vec<Line>) {
            for Detail { name, value, parts } in details {
                lines.push(Line { depth, name, value });
                flatten(parts, depth + 1, lines);
            }
        }
        let mut lines = Vec::new();
        flatten(element.details(sender.0), 0, &mut lines);
        let mut title = element.name().unwrap_or("Unknown element").to_owned();
        if let Data::Vendor {
            oui: [a, b, c],
            kind,
        } = element.data
            && let Some(vendor) = vendor(Bssid([a, b, c, 0, 0, 0]))
        {
            title = match kind {
                Some(kind) => format!("{title}: {vendor}, type {kind}"),
                None => format!("{title}: {vendor}"),
            };
        }
        Self {
            title,
            id: match element.extension_id {
                Some(extension) => format!("ID {}, extension {extension}", element.id),
                None => format!("ID {}", element.id),
            },
            lines,
            hex: element.hex(),
        }
    }

    /// The same widgets can show both.
    fn has_form_of(&self, other: &Self) -> bool {
        let form = |s: &Self| -> Vec<_> {
            let lines = s.lines.iter();
            lines.map(|l| (l.depth, l.name.clone())).collect()
        };
        self.title == other.title && self.id == other.id && form(self) == form(other)
    }
}

/// What to show.
pub struct Content<'a> {
    pub name: String,
    /// Address and channel.
    pub place: String,
    pub sender: Bssid,
    pub elements: &'a [Element],
}

pub struct Details {
    widget: gtk::Box,
    title: gtk::Label,
    note: gtk::Label,
    toggle_all: gtk::Button,
    scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    shown: RefCell<Shown>,
    /// Titles of the elements that the user has closed. They stay closed for
    /// other networks, too.
    closed: Rc<RefCell<HashSet<String>>>,
}

#[derive(Default)]
struct Shown {
    sender: Option<Bssid>,
    sections: Vec<(Section, Widgets)>,
}

/// The parts that change.
struct Widgets {
    expander: gtk::Expander,
    values: Vec<gtk::Label>,
    hex: gtk::Label,
}

impl Details {
    pub fn new() -> Rc<Self> {
        let title = label(&["heading"]);
        title.set_ellipsize(pango::EllipsizeMode::End);
        let note = label(&["dim-label"]);
        note.set_ellipsize(pango::EllipsizeMode::End);
        note.set_hexpand(true);
        let toggle_all = gtk::Button::builder().css_classes(["flat"]).build();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&title);
        line.append(&note);
        line.append(&toggle_all);
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(6)
            .margin_bottom(12)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .min_content_height(140)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .build();
        widget.append(&line);
        widget.append(&scroller);
        let this = Rc::new(Self {
            widget,
            title,
            note,
            toggle_all,
            scroller,
            list,
            shown: RefCell::default(),
            closed: Rc::default(),
        });
        let weak = Rc::downgrade(&this);
        this.toggle_all.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let open = !this.is_any_open();
                for expander in this.expanders() {
                    expander.set_expanded(open);
                }
            }
        });
        this
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    /// Changes only the texts if the elements are of the same kind, so that
    /// nothing moves while somebody reads.
    pub fn show(self: &Rc<Self>, content: Option<Content>) {
        let Some(content) = content else {
            self.title.set_text("Details");
            self.note
                .set_text("Select a network in the table to see what it advertises.");
            self.clear();
            self.show_toggle();
            return;
        };
        self.title.set_text(&content.name);
        self.note.set_text(&match content.elements.len() {
            0 => format!("{} · No elements received", content.place),
            1 => format!("{} · 1 element", content.place),
            n => format!("{} · {n} elements", content.place),
        });
        let new: Vec<_> = content
            .elements
            .iter()
            .map(|element| Section::new(element, content.sender))
            .collect();

        let is_same_sender = self.shown.borrow().sender == Some(content.sender);
        let is_same_form = {
            let shown = &self.shown.borrow().sections;
            shown.len() == new.len() && shown.iter().zip(&new).all(|((a, _), b)| a.has_form_of(b))
        };
        if is_same_form {
            let mut shown = self.shown.borrow_mut();
            for ((old, widgets), new) in shown.sections.iter_mut().zip(new) {
                for (label, line) in widgets.values.iter().zip(&new.lines) {
                    set_text(label, &line.value);
                }
                set_text(&widgets.hex, &new.hex);
                *old = new;
            }
        } else {
            self.clear();
            let sections = new
                .into_iter()
                .map(|section| {
                    let widgets = self.build(&section);
                    self.list.append(&widgets.expander);
                    (section, widgets)
                })
                .collect();
            self.shown.borrow_mut().sections = sections;
        }
        self.shown.borrow_mut().sender = Some(content.sender);
        if !is_same_sender {
            self.scroller.vadjustment().set_value(0.0);
        }
        self.show_toggle();
    }

    fn clear(&self) {
        let old = self.shown.take();
        for (_, widgets) in old.sections {
            self.list.remove(&widgets.expander);
        }
    }

    fn expanders(&self) -> Vec<gtk::Expander> {
        let shown = self.shown.borrow();
        let sections = shown.sections.iter();
        sections.map(|(_, w)| w.expander.clone()).collect()
    }

    fn is_any_open(&self) -> bool {
        self.expanders().iter().any(gtk::Expander::is_expanded)
    }

    fn show_toggle(&self) {
        self.toggle_all
            .set_visible(!self.shown.borrow().sections.is_empty());
        self.toggle_all.set_label(if self.is_any_open() {
            "Collapse All"
        } else {
            "Expand All"
        });
    }

    fn build(self: &Rc<Self>, section: &Section) -> Widgets {
        let title = label(&["heading"]);
        title.set_text(&section.title);
        title.set_ellipsize(pango::EllipsizeMode::End);
        let id = label(&["dim-label"]);
        id.set_text(&section.id);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header.append(&title);
        header.append(&id);

        let grid = gtk::Grid::builder()
            .column_spacing(18)
            .row_spacing(3)
            .margin_start(18)
            .margin_top(6)
            .build();
        let mut values = Vec::new();
        let mut row = 0;
        for line in &section.lines {
            let name = label(&["dim-label"]);
            name.set_text(&line.name);
            name.set_margin_start(line.depth * 18);
            name.set_valign(gtk::Align::Start);
            let value = label(&[]);
            value.set_text(&line.value);
            wrap(&value);
            grid.attach(&name, 0, row, 1, 1);
            grid.attach(&value, 1, row, 1, 1);
            values.push(value);
            row += 1;
        }
        let hex = label(&["monospace", "caption", "dim-label"]);
        hex.set_text(&section.hex);
        hex.set_selectable(true);
        hex.set_margin_top(3);
        wrap(&hex);
        hex.update_property(&[gtk::accessible::Property::Label("Raw bytes")]);
        grid.attach(&hex, 0, row, 2, 1);

        let expander = gtk::Expander::builder()
            .label_widget(&header)
            .child(&grid)
            .expanded(!self.closed.borrow().contains(&section.title))
            .build();
        let (weak, title) = (Rc::downgrade(self), section.title.clone());
        expander.connect_expanded_notify(move |expander| {
            let Some(this) = weak.upgrade() else { return };
            if expander.is_expanded() {
                this.closed.borrow_mut().remove(&title);
            } else {
                this.closed.borrow_mut().insert(title.clone());
            }
            this.show_toggle();
        });
        Widgets {
            expander,
            values,
            hex,
        }
    }
}

fn label(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .xalign(0.0)
        .css_classes(classes.to_vec())
        .build()
}

fn wrap(label: &gtk::Label) {
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_hexpand(true);
}

/// Setting a text ends a selection, so only when it differs.
fn set_text(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavewalk_ie::decode;

    fn sections(bytes: &[u8]) -> Vec<Section> {
        let sender = Bssid([2, 0, 0, 0, 0, 1]);
        let elements = decode(bytes);
        elements.iter().map(|e| Section::new(e, sender)).collect()
    }

    #[test]
    fn nothing_is_left_out() {
        let all =
            sections(b"\x00\x02Hi\xc8\x01\xaa\xdd\x04\x00\x00\x01\x07\xff\x02\x63\x01\x0b\x09");
        let titles: Vec<_> = all.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Network name (SSID)",
                "Unknown element",
                "Vendor specific: XEROX CORPORATION, type 7",
                "Unknown element",
                "BSS load",
            ]
        );
        assert_eq!(all[3].id, "ID 255, extension 99");
        let hex: Vec<_> = all.iter().map(|s| s.hex.as_str()).collect();
        assert_eq!(hex[0], "00 02 48 69");
        assert_eq!(hex[4], "0B 09");
        assert!(all[1].lines.is_empty());
    }

    #[test]
    fn new_values_need_no_new_widgets() {
        let load = |use_: u8| sections(&[11, 5, 1, 0, use_, 0, 0]).remove(0);
        assert_ne!(load(3), load(4));
        assert!(load(3).has_form_of(&load(4)));
        assert!(!load(3).has_form_of(&sections(&[11, 1, 0]).remove(0)));
    }
}
