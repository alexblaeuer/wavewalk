// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog for limits, channels and the user's own networks.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::glib;
use wavewalk_core::Thresholds;

use crate::settings::Store;

/// Sets of channels in 2.4 GHz that do not overlap.
const CHANNEL_SETS: [(&str, &[u8]); 2] = [
    ("1, 6, 11", &[1, 6, 11]),
    ("1, 5, 9, 13 (Most of the World)", &[1, 5, 9, 13]),
];
/// The position after the sets.
const OWN_LIST: u32 = 2;
/// More would make the list hard to use. Others can be typed.
const MAX_HEARD: usize = 30;

/// A name that can be marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub name: String,
    pub is_connected: bool,
}

struct Editor {
    dialog: glib::WeakRef<adw::PreferencesDialog>,
    store: Rc<Store>,
    changed: Box<dyn Fn()>,
    /// The program changes the rows, not the user.
    is_filling: Cell<bool>,
    snr: adw::SpinRow,
    high_use: adw::SpinRow,
    narrow: adw::ComboRow,
    channels: adw::ComboRow,
    channel_list: adw::EntryRow,
    marked: adw::PreferencesGroup,
    marked_rows: RefCell<Vec<gtk::Widget>>,
    heard: Vec<Heard>,
    heard_row: adw::ExpanderRow,
    heard_rows: RefCell<Vec<gtk::Widget>>,
}

/// Opens the dialog. `heard` are the names to offer, the best first, and
/// `changed` is called after each change.
pub fn show_dialog(
    parent: &impl IsA<gtk::Widget>,
    store: &Rc<Store>,
    heard: Vec<Heard>,
    start_with_networks: bool,
    changed: impl Fn() + 'static,
) {
    let snr = spin_row(
        "Low SNR Below (dB)",
        "Signal to noise. Skipped if the adapter reports no noise.",
        Thresholds::SNR_RANGE,
    );
    let high_use = spin_row(
        "High Channel Use From (%)",
        "As the access points report it",
        Thresholds::USE_RANGE,
    );
    let widths = Thresholds::NARROW_WIDTHS.map(|mhz| format!("{mhz} MHz"));
    let widths: Vec<_> = widths.iter().map(String::as_str).collect();
    let narrow = adw::ComboRow::builder()
        .title("Narrow Channel Below")
        .subtitle("In 5 and 6 GHz, for your own networks")
        .model(&gtk::StringList::new(&widths))
        .build();
    let limits = adw::PreferencesGroup::builder().title("Limits").build();
    limits.add(&snr);
    limits.add(&high_use);
    limits.add(&narrow);

    let names: Vec<_> = CHANNEL_SETS
        .iter()
        .map(|(name, _)| *name)
        .chain(["Own List"])
        .collect();
    let channels = adw::ComboRow::builder()
        .title("Channels")
        .model(&gtk::StringList::new(&names))
        .build();
    let channel_list = adw::EntryRow::builder()
        .title("Own List, for Example 1, 7, 13")
        .show_apply_button(true)
        .build();
    let ghz2 = adw::PreferencesGroup::builder()
        .title("2.4 GHz Channels")
        .description(
            "Networks on other channels overlap these. Only these are suggested. Which ones are \
             right depends on your country and on your neighbors.",
        )
        .build();
    ghz2.add(&channels);
    ghz2.add(&channel_list);

    let marked = adw::PreferencesGroup::builder()
        .title("My Networks")
        .description("The view “My Network” checks these names.")
        .build();
    let add = adw::PreferencesGroup::new();
    let heard_row = adw::ExpanderRow::builder()
        .title("Mark a Network in Range")
        .build();
    let typed = adw::EntryRow::builder()
        .title("Mark Another Name")
        .show_apply_button(true)
        .build();
    add.add(&heard_row);
    add.add(&typed);

    let reset = gtk::Button::builder()
        .label("Reset to Defaults")
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    reset.set_tooltip_text(Some("Limits and channels. Your networks stay marked."));
    let last = adw::PreferencesGroup::new();
    last.add(&reset);

    let page = adw::PreferencesPage::new();
    for group in [&limits, &ghz2, &marked, &add, &last] {
        page.add(group);
    }
    let dialog = adw::PreferencesDialog::builder()
        .title("Analysis Settings")
        .build();
    dialog.add(&page);

    let editor = Rc::new(Editor {
        dialog: dialog.downgrade(),
        store: store.clone(),
        changed: Box::new(changed),
        is_filling: Cell::new(false),
        snr,
        high_use,
        narrow,
        channels,
        channel_list,
        marked,
        marked_rows: RefCell::default(),
        heard,
        heard_row,
        heard_rows: RefCell::default(),
    });
    editor.connect();
    let weak = Rc::downgrade(&editor);
    typed.connect_apply(move |row| {
        // Spaces can be a part of the name.
        let name = row.text().to_string();
        if let Some(editor) = weak.upgrade()
            && !name.trim().is_empty()
        {
            row.set_text("");
            editor.mark(&name);
        }
    });
    let weak = Rc::downgrade(&editor);
    reset.connect_clicked(move |_| {
        if let Some(editor) = weak.upgrade() {
            editor.change(|t| *t = Thresholds::default());
            editor.show_limits();
        }
    });
    editor.show_limits();
    editor.show_names();
    let networks = start_with_networks.then(|| editor.heard_row.clone());
    // The dialog keeps the editor alive. Everything else refers to it weakly.
    dialog.connect_closed(move |_| {
        let _ = &editor;
    });
    dialog.present(Some(parent));
    if let Some(networks) = networks {
        networks.set_expanded(true);
        // The page scrolls to what has the focus.
        glib::idle_add_local_once(move || {
            networks.child_focus(gtk::DirectionType::TabForward);
        });
    }
}

fn spin_row(title: &str, subtitle: &str, (low, high): (f64, f64)) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(low, high, 1.0);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row
}

impl Editor {
    fn connect(self: &Rc<Self>) {
        let on = |then: fn(&Rc<Self>)| {
            let weak: Weak<Self> = Rc::downgrade(self);
            move || {
                if let Some(this) = weak.upgrade()
                    && !this.is_filling.get()
                {
                    then(&this);
                }
            }
        };
        let changed = on(|e| {
            let value = e.snr.value();
            e.change(|t| t.low_snr_db = value);
        });
        self.snr.connect_value_notify(move |_| changed());
        let changed = on(|e| {
            let value = e.high_use.value();
            e.change(|t| t.high_use_percent = value);
        });
        self.high_use.connect_value_notify(move |_| changed());
        let changed = on(|e| {
            let position = usize::try_from(e.narrow.selected()).ok();
            let width = position.and_then(|p| Thresholds::NARROW_WIDTHS.get(p));
            if let Some(width) = width.copied() {
                e.change(|t| t.narrow_below_mhz = width);
            }
        });
        self.narrow.connect_selected_notify(move |_| changed());
        let changed = on(|e| {
            let chosen = usize::try_from(e.channels.selected()).ok();
            let set = chosen.and_then(|p| CHANNEL_SETS.get(p));
            e.channel_list.set_visible(set.is_none());
            if let Some((_, channels)) = set {
                e.change(|t| t.channels_2ghz = channels.to_vec());
            } else {
                e.channel_list.grab_focus();
            }
        });
        self.channels.connect_selected_notify(move |_| changed());
        let changed = on(
            |e| match Thresholds::parse_channels(&e.channel_list.text()) {
                Some(channels) => {
                    e.channel_list.remove_css_class("error");
                    e.change(|t| t.channels_2ghz.clone_from(&channels));
                }
                None => {
                    e.channel_list.add_css_class("error");
                    e.toast("Enter channel numbers from 1 to 14, separated by commas.");
                }
            },
        );
        self.channel_list.connect_apply(move |_| changed());
        self.channel_list
            .connect_changed(|row| row.remove_css_class("error"));
    }

    fn toast(&self, text: &str) {
        if let Some(dialog) = self.dialog.upgrade() {
            let toast = adw::Toast::builder().use_markup(false).title(text).build();
            dialog.add_toast(toast);
        }
    }

    fn change(&self, change: impl Fn(&mut Thresholds)) {
        self.store.change(|s| change(&mut s.thresholds));
        (self.changed)();
    }

    fn show_limits(&self) {
        let thresholds = self.store.get().thresholds.clone();
        self.is_filling.set(true);
        self.snr.set_value(thresholds.low_snr_db);
        self.high_use.set_value(thresholds.high_use_percent);
        let widths = Thresholds::NARROW_WIDTHS;
        let width = widths
            .iter()
            .position(|w| *w == thresholds.narrow_below_mhz);
        let position = width.and_then(|p| u32::try_from(p).ok());
        self.narrow.set_selected(position.unwrap_or(0));
        let used = &thresholds.channels_2ghz;
        let set = CHANNEL_SETS.iter().position(|(_, c)| c == used);
        let set = set.and_then(|p| u32::try_from(p).ok());
        self.channels.set_selected(set.unwrap_or(OWN_LIST));
        self.channel_list.set_visible(set.is_none());
        let list: Vec<_> = used.iter().map(ToString::to_string).collect();
        self.channel_list.set_text(&list.join(", "));
        self.is_filling.set(false);
    }

    fn mark(self: &Rc<Self>, name: &str) {
        self.store.change(|s| {
            if !s.own_networks.iter().any(|n| n == name) {
                s.own_networks.push(name.to_owned());
            }
        });
        self.names_changed();
    }

    fn unmark(self: &Rc<Self>, name: &str) {
        self.store.change(|s| s.own_networks.retain(|n| n != name));
        self.names_changed();
    }

    fn names_changed(self: &Rc<Self>) {
        self.show_names();
        (self.changed)();
    }

    /// Lists the names anew.
    fn show_names(self: &Rc<Self>) {
        for row in self.marked_rows.take() {
            self.marked.remove(&row);
        }
        for row in self.heard_rows.take() {
            self.heard_row.remove(&row);
        }
        let names = self.store.get().own_networks.clone();
        if names.is_empty() {
            let row = adw::ActionRow::builder()
                .title("No network marked yet")
                .css_classes(["dim-label"])
                .build();
            self.marked.add(&row);
            self.marked_rows.borrow_mut().push(row.upcast());
        }
        for name in &names {
            let remove = |e: &Rc<Self>, name: &str| e.unmark(name);
            let row = self.name_row(name, "", "user-trash-symbolic", "Remove Mark", remove);
            self.marked.add(&row);
            self.marked_rows.borrow_mut().push(row.upcast());
        }
        let others = offered(&self.heard, &names);
        self.heard_row.set_sensitive(!others.is_empty());
        for heard in others {
            let note = if heard.is_connected {
                "This computer is connected to it"
            } else {
                ""
            };
            let mark = |e: &Rc<Self>, name: &str| e.mark(name);
            let row = self.name_row(&heard.name, note, "list-add-symbolic", "Mark", mark);
            self.heard_row.add_row(&row);
            self.heard_rows.borrow_mut().push(row.upcast());
        }
    }

    fn name_row(
        self: &Rc<Self>,
        name: &str,
        note: &str,
        icon: &str,
        what: &str,
        then: fn(&Rc<Self>, &str),
    ) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        // This must come before the texts, which come from strangers.
        row.set_use_markup(false);
        row.set_title(name);
        row.set_subtitle(note);
        let button = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(what)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let (weak, name) = (Rc::downgrade(self), name.to_owned());
        button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                then(&editor, &name);
            }
        });
        row.add_suffix(&button);
        row.set_activatable_widget(Some(&button));
        row
    }
}

/// What is not marked yet, the connected network first.
fn offered<'a>(heard: &'a [Heard], marked: &[String]) -> Vec<&'a Heard> {
    let mut others: Vec<_> = heard.iter().filter(|h| !marked.contains(&h.name)).collect();
    // Stable, so the order stays otherwise.
    others.sort_by_key(|h| !h.is_connected);
    others.truncate(MAX_HEARD);
    others
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_connected_network_comes_first() {
        let heard: Vec<_> = ["a", "b", "c", "d"]
            .map(|name| Heard {
                name: name.into(),
                is_connected: name == "c",
            })
            .into();
        let names = |marked: &[String]| -> Vec<&str> {
            let offered = offered(&heard, marked);
            offered.iter().map(|h| h.name.as_str()).collect()
        };
        assert_eq!(names(&[]), ["c", "a", "b", "d"]);
        assert_eq!(names(&["c".into(), "x".into()]), ["a", "b", "d"]);
    }

    #[test]
    fn the_sets_are_valid() {
        for (_, channels) in CHANNEL_SETS {
            let mut thresholds = Thresholds {
                channels_2ghz: channels.to_vec(),
                ..Thresholds::default()
            };
            thresholds.repair();
            assert_eq!(thresholds.channels_2ghz, channels);
        }
        assert_eq!(usize::try_from(OWN_LIST), Ok(CHANNEL_SETS.len()));
    }
}
