// SPDX-License-Identifier: GPL-3.0-or-later

//! Adapter information and antenna profiles.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::glib;
use serde::{Deserialize, Serialize};
use wavewalk_source::{Adapter, Bus, InterfaceMode};

use crate::{row, settings::Store};

const TYPES: [&str; 4] = ["Built-in", "Omnidirectional", "Directional", "Other"];
const MAX_OFFSET: f64 = 40.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// One of `TYPES`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub notes: String,
    pub offset_db: f64,
}

/// The antenna profiles of one adapter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Antennas {
    /// The position in `profiles`.
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<usize>,
    profiles: Vec<Profile>,
}

impl Antennas {
    #[cfg(test)]
    pub fn with(profile: Profile) -> Self {
        Self {
            active: Some(0),
            profiles: vec![profile],
        }
    }

    /// Makes values from a file usable.
    pub fn repair(&mut self) {
        for profile in &mut self.profiles {
            profile.offset_db = if profile.offset_db.is_finite() {
                profile.offset_db.clamp(-MAX_OFFSET, MAX_OFFSET)
            } else {
                0.0
            };
        }
        self.active = self.active.filter(|i| *i < self.profiles.len());
    }

    pub fn active(&self) -> Option<&Profile> {
        self.profiles.get(self.active?)
    }

    pub fn offset_db(&self) -> f64 {
        self.active().map_or(0.0, |p| p.offset_db)
    }

    fn save(&mut self, index: Option<usize>, profile: Profile) {
        match index.and_then(|i| self.profiles.get_mut(i)) {
            Some(known) => *known = profile,
            None => {
                self.profiles.push(profile);
                // Whoever adds an antenna is about to use it.
                self.active = Some(self.profiles.len() - 1);
            }
        }
    }

    fn delete(&mut self, index: usize) {
        if index < self.profiles.len() {
            self.profiles.remove(index);
        }
        self.active = match self.active {
            Some(active) if active == index => None,
            Some(active) if active > index => Some(active - 1),
            other => other,
        };
    }
}

/// How an adapter is called in the interface.
pub fn adapter_label(adapter: &Adapter) -> String {
    let name = &adapter.interface.name;
    match adapter.bus {
        Some(Bus::Internal) => format!("Built-in ({name})"),
        Some(Bus::Usb) => format!("USB ({name})"),
        None => name.clone(),
    }
}

/// What the scans have shown so far. `None` before the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reports {
    pub noise: bool,
    pub survey: bool,
}

fn mode(mode: InterfaceMode) -> &'static str {
    match mode {
        InterfaceMode::Managed => "Managed (normal)",
        InterfaceMode::AccessPoint => "Access point",
        InterfaceMode::Monitor => "Monitor",
        InterfaceMode::Other => "Other",
    }
}

fn facts(adapter: &Adapter, reports: Option<Reports>) -> Vec<(&'static str, String)> {
    let not_reported = || row::NOT_REPORTED.to_owned();
    let yes_no = |value: Option<bool>| match value {
        Some(true) => "Yes".to_owned(),
        Some(false) => "No".to_owned(),
        None => not_reported(),
    };
    let bands: Vec<_> = adapter
        .bands
        .iter()
        .map(|b| match b.is_allowed {
            true => format!("{} (up to {})", b.band, b.widest),
            false => format!("{} (not allowed in this region)", b.band),
        })
        .collect();
    let seen = |value: Option<bool>| match value {
        Some(true) => "Yes".to_owned(),
        Some(false) => "Not so far".to_owned(),
        None => "Not known before the first scan".to_owned(),
    };
    vec![
        ("Interface", adapter.interface.name.clone()),
        ("Mode", mode(adapter.interface.mode).to_owned()),
        (
            "Driver",
            adapter.driver.clone().unwrap_or_else(not_reported),
        ),
        (
            "Bands",
            if bands.is_empty() {
                not_reported()
            } else {
                bands.join(", ")
            },
        ),
        (
            "Widest channel",
            adapter
                .widest()
                .map_or_else(not_reported, |w| w.to_string()),
        ),
        ("Supports monitor mode", yes_no(adapter.can_monitor)),
        ("Reports noise", seen(reports.map(|r| r.noise))),
        (
            "Reports channel statistics",
            seen(reports.map(|r| r.survey)),
        ),
    ]
}

/// Opens the dialog. `changed` is called whenever another offset or name may
/// apply.
pub fn show_dialog(
    parent: &impl IsA<gtk::Widget>,
    adapter: &Adapter,
    reports: Option<Reports>,
    store: &Rc<Store>,
    changed: impl Fn() + 'static,
) {
    let dialog = adw::PreferencesDialog::builder()
        .title("Adapter and Antenna")
        .build();
    let page = adw::PreferencesPage::new();
    let info = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&adapter_label(adapter)))
        .build();
    for (title, value) in facts(adapter, reports) {
        let row = plain_row(title, &value);
        row.set_subtitle_selectable(true);
        row.add_css_class("property");
        info.add(&row);
    }
    page.add(&info);

    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add Antenna Profile")
        .css_classes(["flat"])
        .build();
    let list = adw::PreferencesGroup::builder()
        .title("Antenna")
        .description(
            "Software cannot detect the antenna, so choose it here. The offset is added to all \
             signal values that are shown.",
        )
        .header_suffix(&add)
        .build();
    page.add(&list);
    dialog.add(&page);

    let editor = Rc::new(Editor {
        dialog: dialog.downgrade(),
        list,
        rows: RefCell::default(),
        store: store.clone(),
        adapter: adapter.interface.name.clone(),
        changed: Box::new(changed),
    });
    add.connect_clicked({
        let weak = Rc::downgrade(&editor);
        move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.edit(None);
            }
        }
    });
    editor.fill();
    // The dialog keeps the editor alive. Everything else refers to it weakly.
    dialog.connect_closed(move |_| {
        let _ = &editor;
    });
    dialog.present(Some(parent));
}

/// A row whose texts are never read as markup.
fn plain_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    // This must come before the texts.
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row
}

struct Editor {
    dialog: glib::WeakRef<adw::PreferencesDialog>,
    list: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    store: Rc<Store>,
    adapter: String,
    changed: Box<dyn Fn()>,
}

impl Editor {
    fn antennas(&self) -> Antennas {
        self.store
            .get()
            .antennas
            .get(&self.adapter)
            .cloned()
            .unwrap_or_default()
    }

    fn change(self: &Rc<Self>, change: impl Fn(&mut Antennas)) {
        // The whole entry is replaced, because profiles are found by position.
        let mut antennas = self.antennas();
        change(&mut antennas);
        self.store.change(|settings| {
            settings
                .antennas
                .insert(self.adapter.clone(), antennas.clone());
        });
        (self.changed)();
    }

    /// Lists the profiles anew.
    fn fill(self: &Rc<Self>) {
        for row in self.rows.take() {
            self.list.remove(&row);
        }
        let antennas = self.antennas();
        let none = gtk::CheckButton::builder()
            .active(antennas.active.is_none())
            .valign(gtk::Align::Center)
            .build();
        self.add_row(&none, "No profile", "No offset", None);
        for (index, profile) in antennas.profiles.iter().enumerate() {
            let radio = gtk::CheckButton::builder()
                .group(&none)
                .active(antennas.active == Some(index))
                .valign(gtk::Align::Center)
                .build();
            let mut details = vec![profile.kind.clone(), row::offset(profile.offset_db)];
            details.extend(Some(profile.notes.clone()).filter(|n| !n.is_empty()));
            self.add_row(&radio, &profile.name, &details.join(" · "), Some(index));
        }
    }

    fn add_row(
        self: &Rc<Self>,
        radio: &gtk::CheckButton,
        title: &str,
        subtitle: &str,
        index: Option<usize>,
    ) {
        let row = plain_row(title, subtitle);
        row.set_activatable_widget(Some(radio));
        row.add_prefix(radio);
        let weak = Rc::downgrade(self);
        radio.connect_toggled(move |radio| {
            if let Some(editor) = weak.upgrade()
                && radio.is_active()
            {
                editor.change(|a| a.active = index);
            }
        });
        if let Some(index) = index {
            let button = |icon: &str, what: &str| {
                let button = gtk::Button::builder()
                    .icon_name(icon)
                    .tooltip_text(what)
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                row.add_suffix(&button);
                button
            };
            let weak = Rc::downgrade(self);
            button("document-edit-symbolic", "Edit").connect_clicked(move |_| {
                if let Some(editor) = weak.upgrade() {
                    editor.edit(Some(index));
                }
            });
            let weak = Rc::downgrade(self);
            button("user-trash-symbolic", "Delete").connect_clicked(move |_| {
                if let Some(editor) = weak.upgrade() {
                    editor.change(|a| a.delete(index));
                    editor.fill();
                }
            });
        }
        self.list.add(&row);
        self.rows.borrow_mut().push(row);
    }

    /// Shows the form for one profile, or for a new one.
    fn edit(self: &Rc<Self>, index: Option<usize>) {
        let Some(dialog) = self.dialog.upgrade() else {
            return;
        };
        let known = index.and_then(|i| self.antennas().profiles.get(i).cloned());
        let title = match known {
            Some(_) => "Edit Antenna Profile",
            None => "New Antenna Profile",
        };
        let name = adw::EntryRow::builder().title("Name").build();
        let kind = adw::ComboRow::builder()
            .title("Type")
            .model(&gtk::StringList::new(&TYPES))
            .build();
        let notes = adw::EntryRow::builder().title("Notes").build();
        let offset = adw::SpinRow::with_range(-MAX_OFFSET, MAX_OFFSET, 0.5);
        offset.set_title("Signal Offset (dB)");
        offset.set_subtitle("Added to the values shown. Usually the gain minus the cable loss.");
        offset.set_digits(1);
        // It would start at the lowest value.
        offset.set_value(known.as_ref().map_or(0.0, |k| k.offset_db));
        if let Some(known) = &known {
            name.set_text(&known.name);
            notes.set_text(&known.notes);
            let position = TYPES.iter().position(|t| *t == known.kind);
            kind.set_selected(position.and_then(|p| u32::try_from(p).ok()).unwrap_or(0));
        }

        let group = adw::PreferencesGroup::new();
        group.add(&name);
        group.add(&kind);
        group.add(&notes);
        group.add(&offset);
        let page = adw::PreferencesPage::new();
        page.add(&group);
        let save = gtk::Button::builder()
            .label("Save")
            .css_classes(["suggested-action"])
            .sensitive(!name.text().trim().is_empty())
            .build();
        name.connect_changed({
            let save = save.downgrade();
            move |name| {
                if let Some(save) = save.upgrade() {
                    save.set_sensitive(!name.text().trim().is_empty());
                }
            }
        });
        let header = adw::HeaderBar::new();
        header.pack_end(&save);
        let view = adw::ToolbarView::builder().content(&page).build();
        view.add_top_bar(&header);
        let subpage = adw::NavigationPage::new(&view, title);

        let weak = Rc::downgrade(self);
        let focus = name.clone();
        save.connect_clicked(move |_| {
            let Some(editor) = weak.upgrade() else { return };
            let position = usize::try_from(kind.selected()).unwrap_or(0);
            let profile = Profile {
                name: name.text().trim().to_owned(),
                kind: TYPES.get(position).copied().unwrap_or("Other").to_owned(),
                notes: notes.text().trim().to_owned(),
                offset_db: offset.value(),
            };
            editor.change(|a| a.save(index, profile.clone()));
            editor.fill();
            if let Some(dialog) = editor.dialog.upgrade() {
                dialog.pop_subpage();
            }
        });
        dialog.push_subpage(&subpage);
        focus.grab_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavewalk_ie::{Band, Width};
    use wavewalk_source::{AdapterBand, Interface};

    fn profile(name: &str, offset_db: f64) -> Profile {
        Profile {
            name: name.into(),
            kind: "Other".into(),
            notes: String::new(),
            offset_db,
        }
    }

    #[test]
    fn the_right_profile_stays_active() {
        let mut antennas = Antennas::default();
        assert_eq!(antennas.offset_db(), 0.0);
        for (name, offset) in [("a", 1.0), ("b", 2.0), ("c", 3.0)] {
            antennas.save(None, profile(name, offset));
        }
        assert_eq!(antennas.offset_db(), 3.0, "the new one");
        antennas.delete(0);
        assert_eq!(antennas.offset_db(), 3.0, "still the same one");
        antennas.save(Some(1), profile("c", -4.0));
        assert_eq!(antennas.offset_db(), -4.0);
        antennas.delete(1);
        assert_eq!((antennas.offset_db(), antennas.active()), (0.0, None));
        assert_eq!(antennas.profiles, [profile("b", 2.0)]);
        antennas.delete(7);
        assert_eq!(antennas.profiles.len(), 1);
    }

    #[test]
    fn values_from_a_file_are_repaired() {
        let mut antennas = Antennas {
            active: Some(3),
            profiles: vec![profile("a", f64::NAN), profile("b", 1e9)],
        };
        antennas.repair();
        assert_eq!(antennas.active, None);
        let offsets: Vec<_> = antennas.profiles.iter().map(|p| p.offset_db).collect();
        assert_eq!(offsets, [0.0, MAX_OFFSET]);
    }

    #[test]
    fn unknown_facts_are_named_as_such() {
        let mut adapter = Adapter {
            interface: Interface {
                index: 1,
                name: "wlan-test".into(),
                mode: InterfaceMode::Managed,
            },
            driver: None,
            bus: None,
            bands: vec![],
            channels: vec![],
            can_monitor: None,
        };
        let value = |adapter: &Adapter, reports, title| {
            let facts = facts(adapter, reports);
            facts.into_iter().find(|f| f.0 == title).unwrap().1
        };
        for title in ["Driver", "Bands", "Widest channel", "Supports monitor mode"] {
            assert_eq!(value(&adapter, None, title), "Not reported", "{title}");
        }
        assert!(value(&adapter, None, "Reports noise").contains("before the first scan"));
        let reports = Some(Reports {
            noise: false,
            survey: true,
        });
        assert_eq!(value(&adapter, reports, "Reports noise"), "Not so far");
        assert_eq!(
            value(&adapter, reports, "Reports channel statistics"),
            "Yes"
        );
        adapter.bands = vec![AdapterBand {
            band: Band::Ghz6,
            widest: Width::Mhz160,
            is_allowed: false,
        }];
        assert_eq!(
            value(&adapter, None, "Bands"),
            "6 GHz (not allowed in this region)"
        );
    }
}
