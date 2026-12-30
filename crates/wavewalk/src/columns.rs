// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog for columns and their layouts.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::glib;
use wavewalk_core::Field;

use crate::settings::{DEFAULT_LAYOUT, Layout, Store};

struct ColumnList {
    dialog: glib::WeakRef<adw::PreferencesDialog>,
    page: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    /// The rows of the visible columns, from first to last.
    rows: RefCell<Vec<adw::ActionRow>>,
    store: Rc<Store>,
    changed: Box<dyn Fn()>,
}

/// Opens the dialog. `changed` is called when another layout applies.
pub fn show_dialog(
    parent: &impl IsA<gtk::Widget>,
    store: &Rc<Store>,
    changed: impl Fn() + 'static,
) {
    let page = adw::PreferencesPage::new();
    let dialog = adw::PreferencesDialog::builder()
        .title("Columns")
        .content_height(640)
        .build();
    dialog.add(&page);
    let columns = Rc::new(ColumnList {
        dialog: dialog.downgrade(),
        page,
        groups: RefCell::default(),
        rows: RefCell::default(),
        store: store.clone(),
        changed: Box::new(changed),
    });
    columns.fill();
    // The dialog keeps the list alive. Everything else refers to it weakly.
    dialog.connect_closed(move |_| {
        let _ = &columns;
    });
    dialog.present(Some(parent));
}

impl ColumnList {
    /// Changes the layout in use.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Layout)) {
        let mut layout = self.store.get().current_layout();
        change(&mut layout);
        self.store.change(|settings| {
            settings.layout.clone_from(&layout.name);
            settings.set_layout(layout.clone());
        });
        self.apply();
    }

    fn apply(self: &Rc<Self>) {
        self.fill();
        (self.changed)();
    }

    /// Shows everything anew.
    fn fill(self: &Rc<Self>) {
        // Otherwise, the page would jump to its top.
        let scroller = self
            .page
            .first_child()
            .and_downcast::<gtk::ScrolledWindow>();
        let place = scroller.as_ref().map(|s| s.vadjustment().value());
        for group in self.groups.take() {
            self.page.remove(&group);
        }
        self.rows.take();
        let layout = self.store.get().current_layout();

        let general = adw::PreferencesGroup::builder()
            .description("Changes are saved at once in the layout that is in use.")
            .build();
        general.add(&self.layout_row(&layout));
        self.add(general);

        let shown = adw::PreferencesGroup::builder()
            .title("Shown Columns")
            .description("Columns can also be moved and resized in the table.")
            .build();
        for (index, field) in layout.columns.iter().enumerate() {
            let row = self.shown_row(*field, index, layout.columns.len());
            shown.add(&row);
            self.rows.borrow_mut().push(row);
        }
        self.add(shown);

        let hidden = adw::PreferencesGroup::builder()
            .title("Other Columns")
            .build();
        for field in Field::ALL {
            if !layout.columns.contains(&field) {
                let row = field_row(field);
                self.add_switch(&row, field, false);
                hidden.add(&row);
            }
        }
        self.add(hidden);
        if let (Some(scroller), Some(place)) = (scroller, place) {
            // The new rows need their size first.
            glib::idle_add_local_once(move || scroller.vadjustment().set_value(place));
        }
    }

    fn add(&self, group: adw::PreferencesGroup) {
        self.page.add(&group);
        self.groups.borrow_mut().push(group);
    }

    fn layout_row(self: &Rc<Self>, layout: &Layout) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        // This must come before the texts.
        row.set_use_markup(false);
        row.set_title("Layout");
        row.set_subtitle(&layout.name);
        row.add_css_class("property");
        let button = |icon: &str, what: &str, then: fn(&Rc<Self>)| {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(what)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(columns) = weak.upgrade() {
                    then(&columns);
                }
            });
            row.add_suffix(&button);
        };
        button("document-save-as-symbolic", "Save as New Layout…", |c| {
            c.ask_name("Save as New Layout", None);
        });
        if layout.name == DEFAULT_LAYOUT {
            button("edit-undo-symbolic", "Reset Layout", |c| {
                c.change(|layout| *layout = Layout::default());
            });
        } else {
            button("document-edit-symbolic", "Rename Layout…", |c| {
                let name = c.store.get().current_layout().name;
                c.ask_name("Rename Layout", Some(name));
            });
            button("user-trash-symbolic", "Delete Layout", Self::delete);
        }
        row
    }

    fn shown_row(self: &Rc<Self>, field: Field, index: usize, count: usize) -> adw::ActionRow {
        let row = field_row(field);
        for (icon, what, is_possible, to) in [
            (
                "go-up-symbolic",
                "Move Up",
                index > 0,
                index.saturating_sub(1),
            ),
            (
                "go-down-symbolic",
                "Move Down",
                index + 1 < count,
                index + 1,
            ),
        ] {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(what)
                .valign(gtk::Align::Center)
                .sensitive(is_possible)
                .css_classes(["flat"])
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(columns) = weak.upgrade() {
                    columns.move_to(field, to);
                }
            });
            row.add_suffix(&button);
        }
        self.add_switch(&row, field, true);
        row
    }

    fn add_switch(self: &Rc<Self>, row: &adw::ActionRow, field: Field, is_shown: bool) {
        let switch = gtk::Switch::builder()
            .active(is_shown)
            .valign(gtk::Align::Center)
            // It holds the groups and the marks of coloring rules.
            .sensitive(field != Field::Name)
            .build();
        if field == Field::Name {
            row.set_subtitle("Always shown");
        }
        let weak = Rc::downgrade(self);
        switch.connect_active_notify(move |switch| {
            let is_shown = switch.is_active();
            // The row goes away, so let the switch finish first.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(columns) = weak.upgrade() {
                    columns.change(|layout| {
                        layout.columns.retain(|f| *f != field);
                        layout.widths.remove(&field);
                        if is_shown {
                            layout.columns.push(field);
                        }
                    });
                }
            });
        });
        row.add_suffix(&switch);
        row.set_activatable_widget(Some(&switch));
    }

    fn move_to(self: &Rc<Self>, field: Field, to: usize) {
        self.change(|layout| {
            layout.columns.retain(|f| *f != field);
            layout.columns.insert(to.min(layout.columns.len()), field);
        });
        // The row was made anew. Whoever uses the keyboard goes on from it.
        if let Some(row) = self.rows.borrow().get(to) {
            row.child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn delete(self: &Rc<Self>) {
        self.store.change(|settings| {
            let name = std::mem::take(&mut settings.layout);
            settings.layouts.retain(|l| l.name != name);
        });
        self.apply();
    }

    /// Asks for a name, then renames the layout called `old`, or saves a copy.
    fn ask_name(self: &Rc<Self>, title: &str, old: Option<String>) {
        let Some(dialog) = self.dialog.upgrade() else {
            return;
        };
        let question = adw::AlertDialog::new(Some(title), None);
        let entry = gtk::Entry::builder()
            .text(old.as_deref().unwrap_or_default())
            .placeholder_text("Name")
            .activates_default(true)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label("Name")]);
        question.set_extra_child(Some(&entry));
        question.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        question.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        question.set_default_response(Some("save"));
        question.set_close_response("cancel");
        question.set_response_enabled("save", false);
        let taken = self.store.get().layout_names();
        entry.connect_changed(glib::clone!(
            #[weak]
            question,
            move |entry| {
                let name = entry.text().trim().to_owned();
                let is_taken = taken.contains(&name);
                question.set_response_enabled("save", !name.is_empty() && !is_taken);
                question.set_body(if is_taken {
                    "This name is already in use."
                } else {
                    ""
                });
            }
        ));
        let (weak, input) = (Rc::downgrade(self), entry.clone());
        question.connect_response(Some("save"), move |_, _| {
            let Some(columns) = weak.upgrade() else {
                return;
            };
            let mut layout = columns.store.get().current_layout();
            layout.name = input.text().trim().to_owned();
            columns.store.change(|settings| {
                if let Some(old) = &old {
                    settings.layouts.retain(|l| l.name != *old);
                }
                settings.layout.clone_from(&layout.name);
                settings.set_layout(layout.clone());
            });
            columns.apply();
        });
        question.present(Some(&dialog));
        entry.grab_focus();
    }
}

fn field_row(field: Field) -> adw::ActionRow {
    let title = match field.unit() {
        Some(unit) => format!("{} ({unit})", field.title()),
        None => field.title().to_owned(),
    };
    adw::ActionRow::builder()
        .title(glib::markup_escape_text(&title))
        .build()
}
