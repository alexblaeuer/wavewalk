// SPDX-License-Identifier: GPL-3.0-or-later

//! The network table. Rows are changed in place, so that selection and scroll
//! position survive every scan.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gtk::{gio, glib, glib::BoxedAnyObject, pango, prelude::*};
use wavewalk_core::{Bssid, State};

use crate::{
    palette::{self, Palette},
    row::{self, Clock, Column, Context, NOT_REPORTED, Row},
};

/// What one item of the list model holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub row: Row,
    /// Number of the color.
    pub color: usize,
}

pub struct Table {
    view: gtk::ColumnView,
    scroller: gtk::ScrolledWindow,
    store: gio::ListStore,
    /// Finds the item of a network.
    items: RefCell<HashMap<Bssid, BoxedAnyObject>>,
    filter: gtk::CustomFilter,
    query: Rc<RefCell<String>>,
    selection: gtk::MultiSelection,
    columns: Vec<(Column, gtk::ColumnViewColumn, Cells)>,
    context: Rc<Cell<Context>>,
    palette: RefCell<Palette>,
}

/// The cells of one column that show a network at the moment. GTK creates only
/// about as many as fit on the screen.
type Cells = Rc<RefCell<HashSet<gtk::ColumnViewCell>>>;

impl Table {
    pub fn new(context: Context) -> Self {
        let context = Rc::new(Cell::new(context));
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let query = Rc::new(RefCell::new(String::new()));
        let filter = gtk::CustomFilter::new({
            let query = query.clone();
            move |item| {
                let query = query.borrow();
                query.is_empty() || entry(item).is_some_and(|e| e.row.matches(&query))
            }
        });
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let sorted = gtk::SortListModel::new(Some(filtered), None::<gtk::Sorter>);
        let selection = gtk::MultiSelection::new(Some(sorted.clone()));
        let view = gtk::ColumnView::builder()
            .model(&selection)
            .show_row_separators(true)
            .reorderable(false)
            .css_classes(["data-table"])
            .build();
        view.update_property(&[gtk::accessible::Property::Label("Networks")]);

        let mut columns = Vec::new();
        for column in Column::ALL {
            let cells = Cells::default();
            let factory = factory(column, &cells, &context);
            let widget = gtk::ColumnViewColumn::builder()
                .title(column.title(0.0))
                .factory(&factory)
                .resizable(true)
                .expand(column == Column::Name)
                .sorter(&sorter(column))
                .build();
            view.append_column(&widget);
            if column == Column::Signal {
                view.sort_by_column(Some(&widget), gtk::SortType::Descending);
            }
            columns.push((column, widget, cells));
        }
        sorted.set_sorter(view.sorter().as_ref());

        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .build();
        Self {
            view,
            scroller,
            store,
            items: RefCell::default(),
            filter,
            query,
            selection,
            columns,
            context,
            palette: RefCell::default(),
        }
    }

    pub fn widget(&self) -> &gtk::ScrolledWindow {
        &self.scroller
    }

    pub fn selection(&self) -> &gtk::MultiSelection {
        &self.selection
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    /// Networks that match the search.
    pub fn visible(&self) -> u32 {
        self.selection.n_items()
    }

    pub fn update(&self, rows: Vec<Row>, removed: impl IntoIterator<Item = Bssid>) {
        let mut changed = HashSet::new();
        let mut added = Vec::new();
        {
            let mut items = self.items.borrow_mut();
            let mut palette = self.palette.borrow_mut();
            for bssid in removed {
                if let Some(item) = items.remove(&bssid)
                    && let Some(position) = self.store.find(&item)
                {
                    self.store.remove(position);
                }
            }
            for row in rows {
                let new = Entry {
                    color: palette.assign(&row),
                    row,
                };
                match items.get(&new.row.bssid) {
                    Some(item) => {
                        let mut known = item.borrow_mut::<Entry>();
                        if *known != new {
                            changed.insert(new.row.bssid);
                            *known = new;
                        }
                    }
                    None => {
                        let bssid = new.row.bssid;
                        let item = BoxedAnyObject::new(new);
                        items.insert(bssid, item.clone());
                        added.push(item);
                    }
                }
            }
            let entries: Vec<_> = items.values().map(|i| i.borrow::<Entry>()).collect();
            palette.limit(entries.iter().map(|e| &e.row));
        }
        // The list follows its first visible row. At the top, that would
        // scroll away from the new strongest network.
        let was_at_top = self.scroller.vadjustment().value() <= 0.0;
        self.store.extend_from_slice(&added);
        if !changed.is_empty() {
            if !self.query.borrow().is_empty() {
                self.filter.changed(gtk::FilterChange::Different);
            }
            if let Some(sorter) = self.view.sorter() {
                sorter.changed(gtk::SorterChange::Different);
            }
            self.render(|entry| changed.contains(&entry.row.bssid), |_| true);
        }
        if was_at_top && self.visible() > 0 {
            self.view
                .scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn clear(&self) {
        self.items.borrow_mut().clear();
        self.store.remove_all();
    }

    pub fn search(&self, text: &str) {
        let text = row::normalize(text);
        if *self.query.borrow() == text {
            return;
        }
        self.query.replace(text);
        self.filter.changed(gtk::FilterChange::Different);
    }

    pub fn set_offset(&self, offset_db: f64) {
        self.context.set(Context {
            offset_db,
            ..self.context.get()
        });
        for (column, widget, _) in &self.columns {
            if *column == Column::Signal {
                widget.set_title(Some(&column.title(offset_db)));
            }
        }
        self.render(|_| true, |column| column == Column::Signal);
    }

    pub fn set_clock(&self, clock: Clock) {
        self.context.set(Context {
            clock,
            ..self.context.get()
        });
        self.render(|_| true, |column| column == Column::LastSeen);
    }

    /// Selects the first row, but only if nothing is selected.
    pub fn select_first(&self) {
        if self.visible() > 0 && self.selection.selection().is_empty() {
            self.selection.select_item(0, true);
        }
    }

    /// From top to bottom.
    pub fn selected(&self) -> Vec<Entry> {
        let selected = self.selection.selection();
        (0..u32::try_from(selected.size()).unwrap_or(u32::MAX))
            .filter_map(|nth| entry(&self.selection.item(selected.nth(nth))?))
            .collect()
    }

    /// All networks, whether they match the search or not. No order.
    pub fn entries(&self) -> Vec<Entry> {
        let items = self.items.borrow();
        items
            .values()
            .map(|i| i.borrow::<Entry>().clone())
            .collect()
    }

    fn render(&self, which: impl Fn(&Entry) -> bool, columns: impl Fn(Column) -> bool) {
        for (column, _, cells) in &self.columns {
            if !columns(*column) {
                continue;
            }
            for cell in cells.borrow().iter() {
                if let Some(item) = cell.item().and_downcast::<BoxedAnyObject>() {
                    let entry = item.borrow::<Entry>();
                    if which(&entry) {
                        render(*column, cell, &entry, &self.context.get());
                    }
                }
            }
        }
    }
}

fn entry(item: &glib::Object) -> Option<Entry> {
    let item = item.downcast_ref::<BoxedAnyObject>()?;
    item.try_borrow::<Entry>().ok().map(|e| e.clone())
}

fn sorter(column: Column) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| {
        let item = |o: &glib::Object| o.downcast_ref::<BoxedAnyObject>().cloned();
        let (Some(a), Some(b)) = (item(a), item(b)) else {
            return gtk::Ordering::Equal;
        };
        let (a, b) = (a.borrow::<Entry>(), b.borrow::<Entry>());
        column.compare(&a.row, &b.row).into()
    })
}

fn factory(
    column: Column,
    cells: &Cells,
    context: &Rc<Cell<Context>>,
) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, cell| {
        if let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>() {
            cell.set_child(Some(&cell_widget(column)));
        }
    });
    factory.connect_bind({
        let (cells, context) = (cells.clone(), context.clone());
        move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>()
                && let Some(entry) = cell.item().as_ref().and_then(entry)
            {
                render(column, cell, &entry, &context.get());
                cells.borrow_mut().insert(cell.clone());
            }
        }
    });
    factory.connect_unbind({
        let cells = cells.clone();
        move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>() {
                cells.borrow_mut().remove(cell);
            }
        }
    });
    factory
}

fn cell_widget(column: Column) -> gtk::Widget {
    let label = gtk::Label::builder()
        .xalign(if column.is_numeric() { 1.0 } else { 0.0 })
        .single_line_mode(true)
        .build();
    if column.is_numeric() || column == Column::LastSeen {
        label.add_css_class("numeric");
    }
    match column {
        Column::Name => {
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_width_chars(16);
            label.set_hexpand(true);
            let swatch = gtk::Box::builder()
                .width_request(10)
                .height_request(10)
                .valign(gtk::Align::Center)
                .css_classes(["swatch"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            let connected = gtk::Image::builder()
                .icon_name("emblem-ok-symbolic")
                .tooltip_text("This computer is connected to it")
                .build();
            connected.update_property(&[gtk::accessible::Property::Label("Connected")]);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&swatch);
            content.append(&label);
            content.append(&connected);
            content.upcast()
        }
        Column::Signal => {
            let bar = gtk::LevelBar::builder()
                .min_value(0.0)
                .max_value(60.0)
                .width_request(48)
                .valign(gtk::Align::Center)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            // Without these, it changes color at levels that mean nothing here.
            for offset in ["low", "high", "full"] {
                bar.remove_offset_value(Some(offset));
            }
            label.set_hexpand(true);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&bar);
            content.append(&label);
            content.upcast()
        }
        Column::Vendor => {
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_width_chars(10);
            label.set_max_width_chars(12);
            label.upcast()
        }
        Column::Bssid => {
            label.add_css_class("monospace");
            label.upcast()
        }
        _ => label.upcast(),
    }
}

/// Sets only what differs, because GTK redraws what is set.
fn render(column: Column, cell: &gtk::ColumnViewCell, entry: &Entry, context: &Context) {
    let Some(child) = cell.child() else {
        return;
    };
    let row = &entry.row;
    let label = match column {
        Column::Name => {
            let Some(swatch) = child.first_child() else {
                return;
            };
            let class = palette::css_class(entry.color);
            if !swatch.has_css_class(&class) {
                for old in palette::css_classes() {
                    swatch.remove_css_class(&old);
                }
                swatch.add_css_class(&class);
            }
            if let Some(connected) = child.last_child() {
                connected.set_visible(row.associated);
            }
            swatch.next_sibling()
        }
        Column::Signal => {
            let bar = child.first_child().and_downcast::<gtk::LevelBar>();
            if let Some(bar) = bar {
                // Not visible instead of empty: an empty bar looks like 0.
                bar.set_opacity(if row.dbm().is_some() { 1.0 } else { 0.0 });
                let level = row.dbm().map_or(0.0, |v| v + context.offset_db + 95.0);
                bar.set_value(level.clamp(0.0, 60.0));
            }
            child.last_child()
        }
        _ => Some(child),
    };
    let Some(label) = label.and_downcast::<gtk::Label>() else {
        return;
    };
    let text = column.text(row, context);
    let is_dim = text.is_none()
        || row.state == State::Stale
        || column == Column::Name && !row.has_name()
        || column == Column::Vendor && row.vendor.is_none();
    if is_dim {
        label.add_css_class("dim-label");
    } else {
        label.remove_css_class("dim-label");
    }
    let text = text.as_deref().unwrap_or(NOT_REPORTED);
    if label.text() != text {
        // Never `set_markup`: names are chosen by strangers.
        label.set_text(text);
        if matches!(column, Column::Name | Column::Vendor) {
            // The full text, for when it is cut off.
            label.set_tooltip_text(Some(text));
        }
    }
}
