// SPDX-License-Identifier: GPL-3.0-or-later

//! Quick filters and saved filters.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use gtk::{gio, prelude::*};
use wavewalk_core::{Condition, Field, Filter, Operand, Operator, QuickFilters, Row, Value};

use crate::settings::SavedFilter;

/// More would push the saved filters out of sight. The filter editor finds
/// the others.
const MAX_VENDORS: usize = 8;

/// A value and how many networks have it. `None` is "not reported".
type Counts = Vec<(Option<String>, usize)>;

pub struct Sidebar {
    widget: gtk::ScrolledWindow,
    all: Item,
    own: Item,
    sections: BTreeMap<Field, Section>,
    saved: Section,
    state: RefCell<State>,
    changed: RefCell<Option<Rc<dyn Fn()>>>,
}

#[derive(Default)]
struct State {
    /// Only the user's own networks.
    own: bool,
    quick: QuickFilters,
    /// Names of the saved filters that are switched on.
    saved: BTreeSet<String>,
}

struct Section {
    widget: gtk::Box,
    list: gtk::Box,
    items: RefCell<Vec<(Option<String>, Item)>>,
}

/// A button with a name and a number.
#[derive(Clone)]
struct Item {
    /// The button, and for saved filters a menu.
    row: gtk::Box,
    button: gtk::ToggleButton,
    count: gtk::Label,
}

impl Item {
    fn new(name: &str) -> Self {
        let label = gtk::Label::builder()
            .label(name)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&label);
        content.append(&count);
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .hexpand(true)
            .css_classes(["flat", "filter-button"])
            .build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.append(&button);
        Self { row, button, count }
    }

    fn set_count(&self, name: &str, count: usize) {
        let text = count.to_string();
        if self.count.text() != text {
            self.count.set_text(&text);
            let networks = if count == 1 { "network" } else { "networks" };
            let label = format!("{name}, {count} {networks}");
            self.button
                .update_property(&[gtk::accessible::Property::Label(&label)]);
        }
    }
}

impl Section {
    fn new(title: &str, end: Option<&gtk::Button>) -> Self {
        let header = gtk::Box::builder().margin_start(10).build();
        header.append(
            &gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["caption-heading", "dim-label"])
                .build(),
        );
        if let Some(end) = end {
            header.append(end);
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 2);
        widget.append(&header);
        widget.append(&list);
        Self {
            widget,
            list,
            items: RefCell::default(),
        }
    }

    /// Shows these items and keeps the buttons that exist, so that nothing
    /// moves under the pointer without need.
    fn fill(&self, names: &[Option<String>], create: impl Fn(&Option<String>) -> Item) {
        let mut items = self.items.borrow_mut();
        if items.iter().map(|(name, _)| name).eq(names) {
            return;
        }
        items.retain(|(name, item)| {
            let stays = names.contains(name);
            if !stays {
                self.list.remove(&item.row);
            }
            stays
        });
        let mut before: Option<gtk::Box> = None;
        let mut sorted = Vec::new();
        for name in names {
            let known = items.iter().find(|(n, _)| n == name);
            let item = match known {
                Some((_, item)) => {
                    self.list.reorder_child_after(&item.row, before.as_ref());
                    item.clone()
                }
                None => {
                    let item = create(name);
                    self.list.insert_child_after(&item.row, before.as_ref());
                    item
                }
            };
            before = Some(item.row.clone());
            sorted.push((name.clone(), item));
        }
        *items = sorted;
    }
}

impl Sidebar {
    pub fn new() -> Rc<Self> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(12)
            .build();
        let all = Item::new("All Networks");
        all.button.set_active(true);
        let own = Item::new("My Network");
        let networks = gtk::Box::new(gtk::Orientation::Vertical, 0);
        networks.append(&all.row);
        networks.append(&own.row);
        content.append(&networks);
        let mut sections = BTreeMap::new();
        for field in QuickFilters::FIELDS {
            let title = match field {
                Field::SecurityClass => "Security",
                other => other.title(),
            };
            let section = Section::new(title, None);
            content.append(&section.widget);
            sections.insert(field, section);
        }
        let add = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("New Filter")
            .action_name("win.new-filter")
            .css_classes(["flat"])
            .build();
        let saved = Section::new("Saved Filters", Some(&add));
        content.append(&saved.widget);

        let this = Rc::new(Self {
            widget: gtk::ScrolledWindow::builder()
                .child(&content)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
            all,
            own,
            sections,
            saved,
            state: RefCell::default(),
            changed: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        this.all.button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.clear();
            }
        });
        let weak = Rc::downgrade(&this);
        this.own.button.connect_clicked(move |button| {
            if let Some(this) = weak.upgrade() {
                let is_on = button.is_active();
                this.change(|state| state.own = is_on);
            }
        });
        this
    }

    pub fn widget(&self) -> &gtk::ScrolledWindow {
        &self.widget
    }

    /// Calls when other filters are in use.
    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        self.changed.replace(Some(Rc::new(changed)));
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.borrow_mut());
        self.show_buttons();
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed();
        }
    }

    /// Switches all filters off.
    pub fn clear(&self) {
        self.change(|state| *state = State::default());
    }

    pub fn is_filtering(&self) -> bool {
        let state = self.state.borrow();
        state.own || !state.quick.is_empty() || !state.saved.is_empty()
    }

    /// The filters that are switched on. All must match.
    pub fn filters(&self, saved: &[SavedFilter]) -> Vec<Filter> {
        let state = self.state.borrow();
        let quick = (!state.quick.is_empty()).then(|| state.quick.to_filter());
        let saved = saved
            .iter()
            .filter(|f| state.saved.contains(&f.name))
            .map(|f| f.filter.clone());
        let own = state.own.then(|| {
            let is_own = Some(Operand::Flag(true));
            Condition::new(Field::Own, Operator::Is, is_own).map(Filter::Condition)
        });
        own.flatten()
            .into_iter()
            .chain(quick)
            .chain(saved)
            .collect()
    }

    /// Keeps a filter switched on under its new name, or switches on a new
    /// one: whoever makes a filter wants to see what it does.
    pub fn saved_as(&self, old: Option<&str>, new: &str) {
        self.change(|state| {
            if old.is_none_or(|old| state.saved.remove(old)) {
                state.saved.insert(new.to_owned());
            }
        });
    }

    pub fn deleted(&self, name: &str) {
        self.change(|state| {
            state.saved.remove(name);
        });
    }

    /// Shows how many of the networks each filter matches by itself.
    pub fn update(
        self: &Rc<Self>,
        rows: &[Row],
        saved: &[SavedFilter],
        count: impl Fn(&Filter) -> usize,
    ) {
        self.all.set_count("All Networks", rows.len());
        let own = rows.iter().filter(|row| row.is_own).count();
        self.own.set_count("My Network", own);
        // Without any, it would only be in the way.
        self.own.row.set_visible(own > 0 || self.state.borrow().own);
        for (field, section) in &self.sections {
            let counts = {
                let state = self.state.borrow();
                shown_values(*field, rows, state.quick.picked(*field))
            };
            section.widget.set_visible(!counts.is_empty());
            let names: Vec<_> = counts.iter().map(|(name, _)| name.clone()).collect();
            section.fill(&names, |value| self.quick_item(*field, value));
            for ((_, item), (value, count)) in section.items.borrow().iter().zip(&counts) {
                item.set_count(&value_name(*field, value), *count);
            }
        }

        let names: Vec<_> = saved.iter().map(|f| Some(f.name.clone())).collect();
        self.saved.fill(&names, |name| {
            self.saved_item(name.as_deref().unwrap_or_default())
        });
        for ((_, item), filter) in self.saved.items.borrow().iter().zip(saved) {
            item.set_count(&filter.name, count(&filter.filter));
            let tooltip = format!("{}: {}", filter.name, filter.filter);
            item.button.set_tooltip_text(Some(&tooltip));
        }
        self.show_buttons();
    }

    fn quick_item(self: &Rc<Self>, field: Field, value: &Option<String>) -> Item {
        let name = value_name(field, value);
        let item = Item::new(&name);
        if field == Field::Vendor {
            // These can be too long for the sidebar.
            item.button.set_tooltip_text(Some(&name));
        }
        let (weak, value) = (Rc::downgrade(self), value.clone());
        // Only the user clicks. The program may set the button, too.
        item.button.connect_clicked(move |button| {
            if let Some(this) = weak.upgrade() {
                let is_on = button.is_active();
                this.change(|state| state.quick.set(field, value.clone(), is_on));
            }
        });
        item
    }

    fn saved_item(self: &Rc<Self>, name: &str) -> Item {
        let item = Item::new(name);
        let (weak, owned) = (Rc::downgrade(self), name.to_owned());
        item.button.connect_clicked(move |button| {
            if let Some(this) = weak.upgrade() {
                let is_on = button.is_active();
                this.change(|state| {
                    if is_on {
                        state.saved.insert(owned.clone());
                    } else {
                        state.saved.remove(&owned);
                    }
                });
            }
        });
        let menu = gio::Menu::new();
        for (label, action) in [
            ("_Edit…", "win.edit-filter"),
            ("_Delete", "win.delete-filter"),
        ] {
            let entry = gio::MenuItem::new(Some(label), None);
            entry.set_action_and_target_value(Some(action), Some(&name.to_variant()));
            menu.append_item(&entry);
        }
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .tooltip_text("Filter Menu")
            .css_classes(["flat"])
            .build();
        item.row.append(&more);
        item
    }

    /// Makes the buttons show what is switched on.
    fn show_buttons(&self) {
        self.all.button.set_active(!self.is_filtering());
        let state = self.state.borrow();
        self.own.button.set_active(state.own);
        for (field, section) in &self.sections {
            for (value, item) in section.items.borrow().iter() {
                item.button.set_active(state.quick.contains(*field, value));
            }
        }
        for (name, item) in self.saved.items.borrow().iter() {
            let is_on = name.as_ref().is_some_and(|n| state.saved.contains(n));
            item.button.set_active(is_on);
        }
    }
}

fn value_name(field: Field, value: &Option<String>) -> String {
    match (value, field) {
        (Some(value), _) => value.clone(),
        (None, Field::Vendor) => "Unknown vendor".into(),
        (None, Field::Band) => "Unknown band".into(),
        (None, _) => "Unknown".into(),
    }
}

/// The values to offer: those that occur, those that are switched on, and all
/// bands. "Not reported" comes last.
fn shown_values<'a>(
    field: Field,
    rows: &[Row],
    picked: impl Iterator<Item = &'a Option<String>>,
) -> Counts {
    let mut counts: BTreeMap<Option<String>, usize> = BTreeMap::new();
    for row in rows {
        let value = match field.value(row, 0.0) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        };
        *counts.entry(value).or_default() += 1;
    }
    if field == Field::Vendor {
        let mut frequent: Vec<_> = counts.into_iter().collect();
        // Equally frequent ones stay in alphabetical order.
        frequent.sort_by_key(|(value, count)| (value.is_none(), std::cmp::Reverse(*count)));
        let unknown = frequent.pop_if(|(value, _)| value.is_none());
        let rest = frequent.split_off(frequent.len().min(MAX_VENDORS));
        counts = frequent.into_iter().chain(unknown).collect();
        for value in picked {
            let count = rest.iter().find(|(v, _)| v == value).map_or(0, |(_, n)| *n);
            counts.entry(value.clone()).or_insert(count);
        }
    } else {
        for value in picked {
            counts.entry(value.clone()).or_default();
        }
    }
    let choices = field.choices();
    if field == Field::Band {
        for band in &choices {
            counts.entry(Some(band.clone())).or_default();
        }
    }
    let mut sorted: Counts = counts.into_iter().collect();
    sorted.sort_by_key(|(value, _)| {
        let place = value
            .as_ref()
            .and_then(|v| choices.iter().position(|c| c == v));
        (
            value.is_none(),
            place,
            value.as_deref().map(str::to_lowercase),
        )
    });
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;

    fn values(field: Field, rows: &[Row], picked: &[Option<String>]) -> Vec<(String, usize)> {
        shown_values(field, rows, picked.iter())
            .into_iter()
            .map(|(value, count)| (value_name(field, &value), count))
            .collect()
    }

    #[test]
    fn bands_are_always_there() {
        let mut lost = row(2, "b", -50);
        lost.primary_mhz = None;
        assert_eq!(
            values(Field::Band, &[row(1, "a", -50), lost], &[]),
            [
                ("2.4 GHz".into(), 0),
                ("5 GHz".into(), 1),
                ("6 GHz".into(), 0),
                ("Unknown band".into(), 1)
            ]
        );
    }

    #[test]
    fn what_is_switched_on_stays() {
        let old = Some("Wi-Fi 4".to_owned());
        assert_eq!(
            values(Field::Generation, &[row(1, "a", -50)], &[old]),
            [("Wi-Fi 5".into(), 1), ("Wi-Fi 4".into(), 0)]
        );
        assert_eq!(values(Field::Generation, &[], &[]), []);
    }

    #[test]
    fn frequent_vendors_come_through() {
        let names = ["J", "I", "H", "G", "F", "E", "D", "C", "B", "a"];
        let mut rows = Vec::new();
        for (name, count) in names.into_iter().zip(1..) {
            for _ in 0..count {
                let mut row = row(0, "x", -50);
                row.vendor = Some(name);
                rows.push(row);
            }
        }
        let mut unknown = row(0, "x", -50);
        unknown.vendor = None;
        rows.push(unknown);
        let shown = |picked: &[Option<String>]| -> Vec<String> {
            let values = values(Field::Vendor, &rows, picked);
            values.into_iter().map(|(name, _)| name).collect()
        };
        let expected = ["a", "B", "C", "D", "E", "F", "G", "H", "Unknown vendor"];
        assert_eq!(shown(&[]), expected);
        assert!(shown(&[Some("J".into())]).contains(&"J".to_owned()));
    }
}
