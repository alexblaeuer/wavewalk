// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog with the list of coloring rules.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::glib;
use wavewalk_core::Filter;

use crate::{
    filter_editor::{self, Form},
    palette,
    settings::{Rule, RuleColor, Store},
};

type Count = Rc<dyn Fn(&Filter) -> (usize, usize)>;

struct RuleList {
    dialog: glib::WeakRef<adw::PreferencesDialog>,
    list: adw::PreferencesGroup,
    rows: RefCell<Vec<gtk::Widget>>,
    store: Rc<Store>,
    count: Count,
    changed: Box<dyn Fn()>,
}

/// Opens the dialog. `changed` is called after each change.
pub fn show_dialog(
    parent: &impl IsA<gtk::Widget>,
    store: &Rc<Store>,
    count: impl Fn(&Filter) -> (usize, usize) + 'static,
    changed: impl Fn() + 'static,
) {
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("New Rule")
        .css_classes(["flat"])
        .build();
    let list = adw::PreferencesGroup::builder()
        .title("Rules")
        .description(
            "Networks that match are marked in the table with the color and the name of the rule. \
             The first rule that matches counts.",
        )
        .header_suffix(&add)
        .build();
    let page = adw::PreferencesPage::new();
    page.add(&list);
    let dialog = adw::PreferencesDialog::builder()
        .title("Coloring Rules")
        .build();
    dialog.add(&page);

    let rules = Rc::new(RuleList {
        dialog: dialog.downgrade(),
        list,
        rows: RefCell::default(),
        store: store.clone(),
        count: Rc::new(count),
        changed: Box::new(changed),
    });
    let weak = Rc::downgrade(&rules);
    add.connect_clicked(move |_| {
        if let Some(rules) = weak.upgrade() {
            rules.edit(None);
        }
    });
    rules.fill();
    // The dialog keeps the list alive. Everything else refers to it weakly.
    dialog.connect_closed(move |_| {
        let _ = &rules;
    });
    dialog.present(Some(parent));
}

impl RuleList {
    /// The whole list is replaced, because its order matters.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Vec<Rule>)) {
        let mut rules = self.store.get().rules.clone();
        change(&mut rules);
        self.store.change(|s| s.rules.clone_from(&rules));
        self.fill();
        (self.changed)();
    }

    /// Lists the rules anew.
    fn fill(self: &Rc<Self>) {
        for row in self.rows.take() {
            self.list.remove(&row);
        }
        let rules = self.store.get().rules.clone();
        if rules.is_empty() {
            let row = adw::ActionRow::builder()
                .title("No rules yet")
                .css_classes(["dim-label"])
                .build();
            self.add_row(row.upcast());
        }
        for (index, rule) in rules.iter().enumerate() {
            let row = self.rule_row(index, rule, rules.len());
            self.add_row(row.upcast());
        }
    }

    fn add_row(&self, row: gtk::Widget) {
        self.list.add(&row);
        self.rows.borrow_mut().push(row);
    }

    fn rule_row(self: &Rc<Self>, index: usize, rule: &Rule, count: usize) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        // This must come before the texts.
        row.set_use_markup(false);
        row.set_title(&rule.name);
        row.set_subtitle(&format!("{}: {}", rule.color.name(), rule.filter));
        let swatch = gtk::Box::builder()
            .width_request(20)
            .height_request(20)
            .valign(gtk::Align::Center)
            .css_classes(["swatch"])
            .build();
        palette::mark(swatch.upcast_ref(), Some(rule.color));
        row.add_prefix(&swatch);

        let button = |icon: &str, what: &str, is_possible: bool, then: fn(&Rc<Self>, usize)| {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(what)
                .valign(gtk::Align::Center)
                .sensitive(is_possible)
                .css_classes(["flat"])
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(rules) = weak.upgrade() {
                    then(&rules, index);
                }
            });
            row.add_suffix(&button);
        };
        button("go-up-symbolic", "Move Up", index > 0, |rules, index| {
            rules.move_to(index, index.saturating_sub(1));
        });
        button(
            "go-down-symbolic",
            "Move Down",
            index + 1 < count,
            |rules, index| rules.move_to(index, index + 1),
        );
        // Groups in groups can only be written by hand.
        let is_editable = rule.filter.as_list().is_some();
        button(
            "document-edit-symbolic",
            "Edit",
            is_editable,
            |rules, index| {
                rules.edit(Some(index));
            },
        );
        button("user-trash-symbolic", "Delete", true, |rules, index| {
            rules.change(|list| {
                if index < list.len() {
                    list.remove(index);
                }
            });
        });
        row
    }

    fn move_to(self: &Rc<Self>, from: usize, to: usize) {
        self.change(|list| {
            if from.max(to) < list.len() {
                list.swap(from, to);
            }
        });
        // The row was made anew. Whoever uses the keyboard goes on from it.
        if let Some(row) = self.rows.borrow().get(to) {
            row.child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn edit(self: &Rc<Self>, index: Option<usize>) {
        let Some(dialog) = self.dialog.upgrade() else {
            return;
        };
        let known = index.and_then(|i| self.store.get().rules.get(i).cloned());
        let unused = |color: &RuleColor| self.store.get().rules.iter().all(|r| r.color != *color);
        let color = match &known {
            Some(rule) => rule.color,
            None => RuleColor::ALL
                .into_iter()
                .find(unused)
                .unwrap_or(RuleColor::Yellow),
        };
        let form = Form {
            title: if known.is_some() {
                "Edit Rule"
            } else {
                "New Rule"
            },
            name: known.as_ref().map(|r| r.name.clone()).unwrap_or_default(),
            filter: known.map(|r| r.filter),
            color: Some(color),
            taken: Vec::new(),
        };
        let (count, weak) = (self.count.clone(), Rc::downgrade(self));
        filter_editor::show(
            &dialog,
            form,
            move |filter| count(filter),
            move |filled| {
                let Some(rules) = weak.upgrade() else { return };
                let rule = Rule {
                    name: filled.name,
                    color: filled.color.unwrap_or(color),
                    filter: filled.filter,
                };
                rules.change(|list| match index.and_then(|i| list.get_mut(i)) {
                    Some(known) => *known = rule,
                    None => list.push(rule),
                });
            },
        );
    }
}
