// SPDX-License-Identifier: GPL-3.0-or-later

//! The network table. Rows are changed in place, so that selection and scroll
//! position survive every scan.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
};

use gtk::{gio, glib, glib::BoxedAnyObject, pango, prelude::*};
use wavewalk_core::{AccessPoints, Bssid, Field, Filter, Group, GroupKey, Grouping, State, Totals};

use crate::{
    palette::{self, Palette},
    row::{self, Clock, Context, NOT_REPORTED, Row},
    settings::{Layout, Rule, RuleColor, own_key},
};

/// What the item of a network holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub row: Row,
    /// Number of the color.
    pub color: usize,
    /// Position of the coloring rule that matches.
    pub rule: Option<usize>,
}

/// What the item of a group holds.
#[derive(Debug, Clone, PartialEq)]
struct GroupEntry {
    title: String,
    totals: Totals,
    /// The strongest member, by which groups are sorted.
    best: Option<Row>,
    /// The items of its members.
    members: gio::ListStore,
}

/// Which networks are shown.
#[derive(Debug, Clone, Default, PartialEq)]
struct Criteria {
    /// From [`row::normalize`].
    query: String,
    /// All must match.
    filters: Vec<Filter>,
}

impl Criteria {
    fn matches(&self, row: &Row, offset_db: f64) -> bool {
        (self.query.is_empty() || row.matches(&self.query))
            && self.filters.iter().all(|f| f.matches(row, offset_db))
    }
}

/// What cells need besides their item.
struct Shared {
    context: Cell<Context>,
    rules: RefCell<Vec<Rule>>,
}

pub struct Table {
    view: gtk::ColumnView,
    scroller: gtk::ScrolledWindow,
    /// Networks, or groups of them.
    root: gio::ListStore,
    /// Finds the item of a network, shown or not.
    items: RefCell<HashMap<Bssid, BoxedAnyObject>>,
    groups: RefCell<HashMap<GroupKey, BoxedAnyObject>>,
    grouping: Cell<Grouping>,
    access_points: RefCell<AccessPoints>,
    criteria: RefCell<Criteria>,
    /// Names from the settings.
    own_networks: RefCell<HashSet<String>>,
    shown: RefCell<HashSet<Bssid>>,
    selection: gtk::MultiSelection,
    columns: Vec<Column>,
    /// The program changes the columns, not the user.
    is_arranging_columns: Rc<Cell<bool>>,
    shared: Rc<Shared>,
    palette: RefCell<Palette>,
}

struct Column {
    field: Field,
    widget: gtk::ColumnViewColumn,
    cells: Cells,
}

/// The cells of one column that show something at the moment. GTK creates only
/// a limited number. Each comes with the color of the rule that marks it.
type Cells = Rc<RefCell<HashMap<gtk::ColumnViewCell, Mark>>>;
type Mark = Option<RuleColor>;

/// So many networks come and go at once only through a filter, a search or
/// another source, hardly in a scan.
const MANY: usize = 10;

impl Table {
    pub fn new(context: Context) -> Self {
        let shared = Rc::new(Shared {
            context: Cell::new(context),
            rules: RefCell::default(),
        });
        let root = gio::ListStore::new::<BoxedAnyObject>();
        let tree = gtk::TreeListModel::new(root.clone(), false, true, |item| {
            let item = item.downcast_ref::<BoxedAnyObject>()?;
            let group = item.try_borrow::<GroupEntry>().ok()?;
            Some(group.members.clone().upcast())
        });
        let sorted = gtk::SortListModel::new(Some(tree), None::<gtk::Sorter>);
        let selection = gtk::MultiSelection::new(Some(sorted.clone()));
        let view = gtk::ColumnView::builder()
            .model(&selection)
            .show_row_separators(true)
            .reorderable(true)
            // Otherwise, Tab would stop at every single row.
            .tab_behavior(gtk::ListTabBehavior::Item)
            .css_classes(["data-table"])
            .build();
        view.update_property(&[gtk::accessible::Property::Label("Networks")]);

        let mut columns = Vec::new();
        for field in Field::ALL {
            let cells = Cells::default();
            let widget = gtk::ColumnViewColumn::builder()
                .title(row::header(field, 0.0))
                .factory(&factory(field, &cells, &shared))
                .resizable(true)
                .expand(field == Field::Name)
                .sorter(&sorter(field))
                .visible(false)
                .build();
            view.append_column(&widget);
            if field == Field::Signal {
                view.sort_by_column(Some(&widget), gtk::SortType::Descending);
            }
            columns.push(Column {
                field,
                widget,
                cells,
            });
        }
        // Groups are sorted among each other, and networks within a group.
        sorted.set_sorter(Some(&gtk::TreeListRowSorter::new(view.sorter())));

        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .build();
        let this = Self {
            view,
            scroller,
            root,
            items: RefCell::default(),
            groups: RefCell::default(),
            grouping: Cell::default(),
            access_points: RefCell::default(),
            criteria: RefCell::default(),
            own_networks: RefCell::default(),
            shown: RefCell::default(),
            selection,
            columns,
            is_arranging_columns: Rc::default(),
            shared,
            palette: RefCell::default(),
        };
        this.set_layout(&Layout::default());
        this
    }

    pub fn widget(&self) -> &gtk::ScrolledWindow {
        &self.scroller
    }

    pub fn grab_focus(&self) -> bool {
        self.view.grab_focus()
    }

    pub fn selection(&self) -> &gtk::MultiSelection {
        &self.selection
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    /// Networks that match search and filters.
    pub fn shown(&self) -> usize {
        self.shown.borrow().len()
    }

    // Content

    pub fn update(&self, rows: Vec<Row>, removed: impl IntoIterator<Item = Bssid>) {
        let mut changed = HashSet::new();
        {
            let mut items = self.items.borrow_mut();
            let mut palette = self.palette.borrow_mut();
            for bssid in removed {
                items.remove(&bssid);
            }
            for mut row in rows {
                row.is_own = self.is_own(&row);
                let new = Entry {
                    color: palette.assign(&row),
                    rule: self.rule_for(&row),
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
                        items.insert(new.row.bssid, BoxedAnyObject::new(new));
                    }
                }
            }
            let entries: Vec<_> = items.values().map(|i| i.borrow::<Entry>()).collect();
            palette.limit(entries.iter().map(|e| &e.row));
        }
        // The list follows its first visible row. At the top, that would
        // scroll away from the new strongest network.
        let was_at_top = self.scroller.vadjustment().value() <= 0.0;
        self.arrange();
        if !changed.is_empty() {
            // Groups are sorted already.
            if self.grouping.get() == Grouping::None {
                self.sort();
            }
            self.render(|entry| changed.contains(&entry.row.bssid), |_| true);
        }
        if was_at_top && self.selection.n_items() > 0 {
            self.view
                .scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn clear(&self) {
        self.items.borrow_mut().clear();
        self.arrange();
    }

    pub fn search(&self, text: &str) {
        let mut criteria = self.criteria.borrow().clone();
        criteria.query = row::normalize(text);
        self.set_criteria(criteria);
    }

    /// Shows only networks that match all of them.
    pub fn set_filters(&self, filters: Vec<Filter>) {
        let mut criteria = self.criteria.borrow().clone();
        criteria.filters = filters;
        self.set_criteria(criteria);
    }

    fn set_criteria(&self, criteria: Criteria) {
        if *self.criteria.borrow() != criteria {
            self.criteria.replace(criteria);
            self.arrange();
        }
    }

    pub fn set_grouping(&self, grouping: Grouping) {
        if self.grouping.replace(grouping) != grouping {
            self.arrange();
        }
    }

    /// Marks the networks with these names as the user's own.
    pub fn set_own_networks(&self, names: &[String]) {
        self.own_networks.replace(names.iter().cloned().collect());
        for item in self.items.borrow().values() {
            let mut entry = item.borrow_mut::<Entry>();
            entry.row.is_own = self.is_own(&entry.row);
        }
        // Filters and rules can ask for it.
        self.apply_rules();
        self.arrange();
        self.render(|_| true, |_| true);
    }

    fn is_own(&self, row: &Row) -> bool {
        own_key(row).is_some_and(|name| self.own_networks.borrow().contains(&name))
    }

    pub fn set_rules(&self, rules: Vec<Rule>) {
        self.shared.rules.replace(rules);
        self.apply_rules();
        self.render(|_| true, |_| true);
    }

    fn rule_for(&self, row: &Row) -> Option<usize> {
        let offset_db = self.shared.context.get().offset_db;
        let rules = self.shared.rules.borrow();
        rules.iter().position(|r| r.filter.matches(row, offset_db))
    }

    fn apply_rules(&self) {
        for item in self.items.borrow().values() {
            let mut entry = item.borrow_mut::<Entry>();
            entry.rule = self.rule_for(&entry.row);
        }
    }

    /// Puts the items that match into the lists, or into groups. Items that
    /// stay are not touched.
    fn arrange(&self) {
        let selected = self.selected_bssids();
        let shown: HashMap<Bssid, BoxedAnyObject> = {
            let criteria = self.criteria.borrow();
            let offset_db = self.shared.context.get().offset_db;
            let items = self.items.borrow();
            let matching = items
                .iter()
                .filter(|(_, item)| criteria.matches(&item.borrow::<Entry>().row, offset_db));
            matching.map(|(b, item)| (*b, item.clone())).collect()
        };
        let before = self.shown.replace(shown.keys().copied().collect());
        // The view follows each change on its own and builds rows in between.
        // For many changes it is much faster to build them once at the end.
        let is_detached = before.symmetric_difference(&self.shown.borrow()).count() > MANY;
        if is_detached {
            self.view.set_model(None::<&gtk::MultiSelection>);
        }

        let found = {
            let entries: Vec<_> = shown.values().map(|i| i.borrow::<Entry>()).collect();
            let rows = entries.iter().map(|e| &e.row);
            let access_points = &mut *self.access_points.borrow_mut();
            self.grouping.get().groups(rows, access_points)
        };
        if self.grouping.get() == Grouping::None {
            sync(&self.root, shown.values().cloned().collect());
            self.groups.borrow_mut().clear();
        } else {
            let groups: HashMap<_, _> = found
                .into_iter()
                .map(|group| (group.key.clone(), self.fill_group(group, &shown)))
                .collect();
            sync(&self.root, groups.values().cloned().collect());
            self.groups.replace(groups);
            self.sort();
            self.render_groups();
        }

        // A network that changed its group has a new row.
        let missing: BTreeSet<_> = selected
            .difference(&self.selected_bssids())
            .filter(|bssid| shown.contains_key(bssid))
            .copied()
            .collect();
        for position in 0..self.selection.n_items() {
            if missing.is_empty() {
                break;
            }
            let bssid = self.item(position).and_then(|i| entry(&i));
            if bssid.is_some_and(|e| missing.contains(&e.row.bssid)) {
                self.selection.select_item(position, false);
            }
        }
        if is_detached {
            self.view.set_model(Some(&self.selection));
        }
    }

    /// The item of a group, the known one if there is one.
    fn fill_group(&self, group: Group, items: &HashMap<Bssid, BoxedAnyObject>) -> BoxedAnyObject {
        let members: Vec<_> = group
            .members
            .iter()
            .filter_map(|bssid| items.get(bssid).cloned())
            .collect();
        let rows: Vec<Row> = members
            .iter()
            .map(|item| item.borrow::<Entry>().row.clone())
            .collect();
        let known = self.groups.borrow().get(&group.key).cloned();
        let store = known
            .as_ref()
            .map_or_else(gio::ListStore::new::<BoxedAnyObject>, |item| {
                item.borrow::<GroupEntry>().members.clone()
            });
        sync(&store, members);
        let new = GroupEntry {
            title: group.title,
            totals: Totals::new(&rows),
            best: rows.into_iter().max_by(|a, b| Field::Signal.compare(a, b)),
            members: store,
        };
        match known {
            Some(item) => {
                item.replace(new);
                item
            }
            None => BoxedAnyObject::new(new),
        }
    }

    fn column_sorter(&self) -> Option<gtk::ColumnViewSorter> {
        self.view.sorter().and_downcast()
    }

    /// The column that sorts the table, and the direction.
    pub fn sorting(&self) -> Option<(Field, gtk::SortType)> {
        let sorter = self.column_sorter()?;
        let widget = sorter.primary_sort_column()?;
        let column = self.columns.iter().find(|c| c.widget == widget)?;
        Some((column.field, sorter.primary_sort_order()))
    }

    pub fn sort_by(&self, field: Field, order: gtk::SortType) {
        if let Some(column) = self.columns.iter().find(|c| c.field == field) {
            self.view.sort_by_column(Some(&column.widget), order);
        }
    }

    pub fn connect_sorting_changed(&self, changed: impl Fn() + 'static) {
        if let Some(sorter) = self.column_sorter() {
            let changed = Rc::new(changed);
            sorter.connect_primary_sort_column_notify({
                let changed = changed.clone();
                move |_| changed()
            });
            sorter.connect_primary_sort_order_notify(move |_| changed());
        }
    }

    fn sort(&self) {
        if let Some(sorter) = self.view.sorter() {
            sorter.changed(gtk::SorterChange::Different);
        }
    }

    pub fn set_offset(&self, offset_db: f64) {
        self.shared.context.set(Context {
            offset_db,
            ..self.shared.context.get()
        });
        if let Some(column) = self.columns.iter().find(|c| c.field == Field::Signal) {
            column
                .widget
                .set_title(Some(&row::header(Field::Signal, offset_db)));
        }
        // Filters and rules look at the signal that is shown.
        self.apply_rules();
        self.arrange();
        self.render(|_| true, |_| true);
        self.render_groups();
    }

    pub fn set_clock(&self, clock: Clock) {
        self.shared.context.set(Context {
            clock,
            ..self.shared.context.get()
        });
        self.render(
            |_| true,
            |field| matches!(field, Field::LastSeen | Field::FirstSeen),
        );
    }

    // Selection

    fn item(&self, position: u32) -> Option<glib::Object> {
        let row = self.selection.item(position)?;
        row.downcast_ref::<gtk::TreeListRow>()?.item()
    }

    /// Selects the first row, but only if nothing is selected.
    pub fn select_first(&self) {
        if self.selection.n_items() > 0 && self.selection.selection().is_empty() {
            self.selection.select_item(0, true);
        }
    }

    /// From top to bottom. A group stands for its members.
    pub fn selected(&self) -> Vec<Entry> {
        let selected = self.selection.selection();
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for nth in 0..u32::try_from(selected.size()).unwrap_or(u32::MAX) {
            let Some(item) = self.item(selected.nth(nth)) else {
                continue;
            };
            let mut entries: Vec<_> = match (entry(&item), group(&item)) {
                (Some(entry), _) => vec![entry],
                (_, Some(group)) => group
                    .members
                    .iter::<glib::Object>()
                    .flatten()
                    .filter_map(|member| entry(&member))
                    .collect(),
                _ => Vec::new(),
            };
            entries.sort_by(|a, b| Field::Signal.compare(&b.row, &a.row));
            result.extend(entries.into_iter().filter(|e| seen.insert(e.row.bssid)));
        }
        result
    }

    /// Only rows of networks, not of groups.
    fn selected_bssids(&self) -> BTreeSet<Bssid> {
        let selected = self.selection.selection();
        (0..u32::try_from(selected.size()).unwrap_or(u32::MAX))
            .filter_map(|nth| Some(entry(&self.item(selected.nth(nth))?)?.row.bssid))
            .collect()
    }

    /// All networks, whether they are shown or not. No order.
    pub fn entries(&self) -> Vec<Entry> {
        let items = self.items.borrow();
        items
            .values()
            .map(|i| i.borrow::<Entry>().clone())
            .collect()
    }

    /// How many networks a filter matches, whether they are shown or not.
    pub fn count(&self, filter: &Filter) -> usize {
        let offset_db = self.shared.context.get().offset_db;
        let items = self.items.borrow();
        items
            .values()
            .filter(|item| filter.matches(&item.borrow::<Entry>().row, offset_db))
            .count()
    }

    /// The networks that are shown, also those in closed groups, in the order
    /// of the sorted column.
    pub fn shown_rows(&self) -> Vec<Row> {
        let offset_db = self.shared.context.get().offset_db;
        let criteria = self.criteria.borrow();
        let mut items: Vec<_> = self.items.borrow().values().cloned().collect();
        items.retain(|item| criteria.matches(&item.borrow::<Entry>().row, offset_db));
        // Equal ones always come in the same order.
        items.sort_by_key(|item| item.borrow::<Entry>().row.bssid);
        if let Some(sorter) = self.view.sorter() {
            items.sort_by(|a, b| sorter.compare(a, b).into());
        }
        items
            .iter()
            .map(|item| item.borrow::<Entry>().row.clone())
            .collect()
    }

    // Columns

    /// The columns as they are now, without a name.
    pub fn layout(&self) -> Layout {
        let mut layout = Layout {
            columns: Vec::new(),
            ..Layout::default()
        };
        let widgets = self.view.columns();
        for widget in widgets.iter::<glib::Object>().flatten() {
            let column = self.columns.iter().find(|c| widget == c.widget);
            if let Some(Column { field, widget, .. }) = column
                && widget.is_visible()
            {
                layout.columns.push(*field);
                if widget.fixed_width() > 0 {
                    layout.widths.insert(*field, widget.fixed_width());
                }
            }
        }
        layout
    }

    pub fn set_layout(&self, layout: &Layout) {
        self.is_arranging_columns.set(true);
        for column in &self.columns {
            column
                .widget
                .set_visible(layout.columns.contains(&column.field));
            let width = layout.widths.get(&column.field);
            column.widget.set_fixed_width(width.copied().unwrap_or(-1));
        }
        for (field, position) in layout.columns.iter().zip(0..) {
            if let Some(column) = self.columns.iter().find(|c| c.field == *field) {
                let there = self.view.columns().item(position);
                if there.is_none_or(|there| there != column.widget) {
                    self.view.insert_column(position, &column.widget);
                }
            }
        }
        self.is_arranging_columns.set(false);
    }

    /// Calls when the user moves or resizes a column.
    pub fn connect_layout_changed(&self, changed: impl Fn() + 'static) {
        let is_arranging = self.is_arranging_columns.clone();
        let changed = Rc::new(move || {
            if !is_arranging.get() {
                changed();
            }
        });
        self.view.columns().connect_items_changed({
            let changed = changed.clone();
            move |_, _, _, _| changed()
        });
        for column in &self.columns {
            let changed = changed.clone();
            column.widget.connect_fixed_width_notify(move |_| changed());
        }
    }

    // Cells

    fn render(&self, which: impl Fn(&Entry) -> bool, fields: impl Fn(Field) -> bool) {
        for column in self.columns.iter().filter(|c| fields(c.field)) {
            for (cell, mark) in column.cells.borrow_mut().iter_mut() {
                let Some(item) = cell_item(cell) else {
                    continue;
                };
                if let Ok(entry) = item.try_borrow::<Entry>()
                    && which(&entry)
                {
                    render(column.field, cell, mark, &entry, &self.shared);
                }
            }
        }
    }

    fn render_groups(&self) {
        for column in &self.columns {
            for (cell, mark) in column.cells.borrow_mut().iter_mut() {
                let Some(item) = cell_item(cell) else {
                    continue;
                };
                if let Ok(group) = item.try_borrow::<GroupEntry>() {
                    render_group(column.field, cell, mark, &group, &self.shared);
                }
            }
        }
    }
}

/// Makes a list hold these items. Those that stay keep their place.
fn sync(store: &gio::ListStore, items: Vec<BoxedAnyObject>) {
    let wanted: HashSet<_> = items.iter().cloned().collect();
    let is_wanted = |item: glib::Object| {
        item.downcast_ref::<BoxedAnyObject>()
            .is_some_and(|item| wanted.contains(item))
    };
    if !store.iter::<glib::Object>().flatten().any(is_wanted) {
        // Much faster than one by one.
        store.splice(0, store.n_items(), &items);
        return;
    }
    let mut present = HashSet::new();
    let mut position = store.n_items();
    while position > 0 {
        position -= 1;
        match store.item(position).and_downcast::<BoxedAnyObject>() {
            Some(item) if wanted.contains(&item) => {
                present.insert(item);
            }
            _ => store.remove(position),
        }
    }
    let new: Vec<_> = items
        .into_iter()
        .filter(|item| !present.contains(item))
        .collect();
    if !new.is_empty() {
        store.extend_from_slice(&new);
    }
}

fn entry(item: &glib::Object) -> Option<Entry> {
    let item = item.downcast_ref::<BoxedAnyObject>()?;
    item.try_borrow::<Entry>().ok().map(|e| e.clone())
}

fn group(item: &glib::Object) -> Option<GroupEntry> {
    let item = item.downcast_ref::<BoxedAnyObject>()?;
    item.try_borrow::<GroupEntry>().ok().map(|g| g.clone())
}

/// The item itself. Copying its content for each cell would take too long.
fn cell_item(cell: &gtk::ColumnViewCell) -> Option<BoxedAnyObject> {
    let row = cell.item().and_downcast::<gtk::TreeListRow>()?;
    row.item().and_downcast()
}

fn sorter(field: Field) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| {
        let item = |o: &glib::Object| o.downcast_ref::<BoxedAnyObject>().cloned();
        let (Some(a), Some(b)) = (item(a), item(b)) else {
            return gtk::Ordering::Equal;
        };
        if let (Ok(a), Ok(b)) = (a.try_borrow::<Entry>(), b.try_borrow::<Entry>()) {
            return field.compare(&a.row, &b.row).into();
        }
        let (Ok(a), Ok(b)) = (a.try_borrow::<GroupEntry>(), b.try_borrow::<GroupEntry>()) else {
            return gtk::Ordering::Equal;
        };
        let by_title = || row::normalize(&a.title).cmp(&row::normalize(&b.title));
        match (field, &a.best, &b.best) {
            (Field::Name, ..) => by_title().into(),
            (_, Some(best_a), Some(best_b)) => {
                field.compare(best_a, best_b).then_with(by_title).into()
            }
            _ => gtk::Ordering::Equal,
        }
    })
}

fn factory(field: Field, cells: &Cells, shared: &Rc<Shared>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup({
        let shared = shared.clone();
        move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>() {
                let child = cell_widget(field);
                explain(field, &child, cell, &shared);
                cell.set_child(Some(&child));
            }
        }
    });
    factory.connect_bind({
        let (cells, shared) = (cells.clone(), shared.clone());
        move |_, cell| {
            let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>() else {
                return;
            };
            if let Some(expander) = cell.child().and_downcast::<gtk::TreeExpander>() {
                expander.set_list_row(cell.item().and_downcast::<gtk::TreeListRow>().as_ref());
            }
            let Some(item) = cell_item(cell) else { return };
            if let Some(expander) = cell.child().and_downcast::<gtk::TreeExpander>() {
                // A network has nothing to expand, so the keyboard skips it.
                expander.set_focusable(item.try_borrow::<GroupEntry>().is_ok());
            }
            let mut mark = None;
            if let Ok(entry) = item.try_borrow::<Entry>() {
                render(field, cell, &mut mark, &entry, &shared);
            } else if let Ok(group) = item.try_borrow::<GroupEntry>() {
                render_group(field, cell, &mut mark, &group, &shared);
            }
            cells.borrow_mut().insert(cell.clone(), mark);
        }
    });
    factory.connect_unbind({
        let cells = cells.clone();
        move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ColumnViewCell>() {
                let mark = cells.borrow_mut().remove(cell);
                // The next item starts without one.
                if let (Some(mut mark), Some(child)) = (mark, cell.child()) {
                    mark_cell(&child, &mut mark, None);
                }
                if let Some(expander) = cell.child().and_downcast::<gtk::TreeExpander>() {
                    expander.set_list_row(None);
                }
            }
        }
    });
    factory
}

/// Adds tooltips. They are made when the pointer rests on the cell, because
/// GTK takes long to change one.
fn explain(field: Field, child: &gtk::Widget, cell: &gtk::ColumnViewCell, shared: &Rc<Shared>) {
    child.set_has_tooltip(true);
    child.connect_query_tooltip({
        let (cell, shared) = (cell.downgrade(), shared.clone());
        move |child, _, _, _, tooltip| {
            let Some(item) = cell.upgrade().and_then(|cell| cell_item(&cell)) else {
                return false;
            };
            let text = if let Ok(group) = item.try_borrow::<GroupEntry>() {
                let context = shared.context.get();
                Some(row::group_summary(&group.title, &group.totals, &context))
            } else {
                // The full text, but only if it is cut off.
                let label = match field {
                    Field::Name => NameCell::new(child).map(|parts| parts.label),
                    _ => child.clone().downcast().ok(),
                };
                label
                    .filter(|label: &gtk::Label| label.layout().is_ellipsized())
                    .map(|label| label.text().into())
            };
            tooltip.set_text(text.as_deref());
            text.is_some()
        }
    });
    let Some(NameCell { tag, .. }) = NameCell::new(child) else {
        return;
    };
    tag.set_has_tooltip(true);
    let (cell, shared) = (cell.downgrade(), shared.clone());
    tag.connect_query_tooltip(move |_, _, _, _, tooltip| {
        let item = cell.upgrade().and_then(|cell| cell_item(&cell));
        let position = item.and_then(|item| item.try_borrow::<Entry>().ok()?.rule);
        let rules = shared.rules.borrow();
        let Some(rule) = position.and_then(|position| rules.get(position)) else {
            return false;
        };
        let text = format!("Coloring rule “{}”: {}", rule.name, rule.filter);
        tooltip.set_text(Some(&text));
        true
    });
}

fn cell_widget(field: Field) -> gtk::Widget {
    let is_numeric = row::is_numeric(field);
    let label = gtk::Label::builder()
        .xalign(if is_numeric { 1.0 } else { 0.0 })
        .single_line_mode(true)
        .build();
    if is_numeric || matches!(field, Field::LastSeen | Field::FirstSeen) {
        label.add_css_class("numeric");
    }
    match field {
        Field::Name => {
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
            let tag = gtk::Label::builder()
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(16)
                .valign(gtk::Align::Center)
                .css_classes(["rule-tag", "caption"])
                .build();
            let connected = gtk::Image::builder()
                .icon_name("emblem-ok-symbolic")
                .tooltip_text("This computer is connected to it")
                .build();
            connected.update_property(&[gtk::accessible::Property::Label("Connected")]);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&swatch);
            content.append(&label);
            content.append(&tag);
            content.append(&connected);
            gtk::TreeExpander::builder()
                .child(&content)
                .indent_for_icon(false)
                .build()
                .upcast()
        }
        Field::Signal => {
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
        Field::Bssid | Field::MultiLinkDevice => {
            label.add_css_class("monospace");
            label.upcast()
        }
        _ => {
            // Texts of any length, some of them from strangers.
            let chars = match field {
                Field::Vendor => Some((10, 12)),
                Field::ApName
                | Field::KeyManagement
                | Field::Ciphers
                | Field::DeviceName
                | Field::Rates => Some((8, 20)),
                // Groups list several.
                Field::Channel => Some((3, 12)),
                _ => None,
            };
            if let Some((least, most)) = chars {
                label.set_ellipsize(pango::EllipsizeMode::End);
                label.set_width_chars(least);
                label.set_max_width_chars(most);
            }
            label.upcast()
        }
    }
}

/// The parts of a cell with a name.
struct NameCell {
    swatch: gtk::Widget,
    label: gtk::Label,
    tag: gtk::Label,
    connected: gtk::Widget,
}

impl NameCell {
    fn new(child: &gtk::Widget) -> Option<Self> {
        let content = child.downcast_ref::<gtk::TreeExpander>()?.child()?;
        let swatch = content.first_child()?;
        let label = swatch.next_sibling()?.downcast::<gtk::Label>().ok()?;
        let tag = label.next_sibling()?.downcast::<gtk::Label>().ok()?;
        Some(Self {
            connected: tag.next_sibling()?,
            swatch,
            label,
            tag,
        })
    }
}

/// Sets only what differs, because GTK redraws what is set.
fn render(
    field: Field,
    cell: &gtk::ColumnViewCell,
    mark: &mut Mark,
    entry: &Entry,
    shared: &Shared,
) {
    let Some(child) = cell.child() else {
        return;
    };
    let row = &entry.row;
    let context = shared.context.get();
    let rules = shared.rules.borrow();
    let rule = entry.rule.and_then(|position| rules.get(position));
    let tint = rule
        .filter(|rule| rule.filter.fields().contains(&field))
        .map(|rule| rule.color);
    mark_cell(&child, mark, tint);

    let label = match field {
        Field::Name => {
            let Some(parts) = NameCell::new(&child) else {
                return;
            };
            parts.swatch.set_visible(true);
            let class = palette::css_class(entry.color);
            if !parts.swatch.has_css_class(class) {
                parts.swatch.set_css_classes(&["swatch", class]);
            }
            // Color alone would not tell everyone.
            parts.tag.set_visible(rule.is_some());
            if let Some(rule) = rule {
                palette::mark(parts.tag.upcast_ref(), Some(rule.color));
                if parts.tag.text() != rule.name {
                    parts.tag.set_text(&rule.name);
                    // Without this, a narrow column shows nothing but "…".
                    let length = rule.name.chars().count().min(8);
                    parts
                        .tag
                        .set_width_chars(i32::try_from(length).unwrap_or(8));
                }
            }
            parts.connected.set_visible(row.associated);
            parts.label.remove_css_class("heading");
            if row.is_own {
                parts.label.add_css_class("own-network");
            } else {
                parts.label.remove_css_class("own-network");
            }
            Some(parts.label)
        }
        Field::Signal => {
            set_bar(&child, row.dbm().map(|dbm| dbm + context.offset_db));
            child.last_child().and_downcast()
        }
        _ => child.downcast().ok(),
    };
    let Some(label) = label else {
        return;
    };
    let text = row::text(field, row, &context);
    let is_dim = text.is_none()
        || row.state == State::Stale
        || field == Field::Name && !row.has_name()
        || field == Field::Vendor && row.vendor.is_none();
    let text = text.as_deref().unwrap_or(NOT_REPORTED);
    set_text(&label, text, is_dim);
}

fn render_group(
    field: Field,
    cell: &gtk::ColumnViewCell,
    mark: &mut Mark,
    group: &GroupEntry,
    shared: &Shared,
) {
    let Some(child) = cell.child() else {
        return;
    };
    let context = shared.context.get();
    mark_cell(&child, mark, None);
    let label = match field {
        Field::Name => {
            let Some(parts) = NameCell::new(&child) else {
                return;
            };
            parts.swatch.set_visible(false);
            parts.tag.set_visible(false);
            parts.connected.set_visible(false);
            parts.label.remove_css_class("own-network");
            parts.label.add_css_class("heading");
            Some(parts.label)
        }
        Field::Signal => {
            let strongest = group.totals.strongest_dbm;
            set_bar(&child, strongest.map(|dbm| dbm + context.offset_db));
            child.last_child().and_downcast()
        }
        _ => child.downcast().ok(),
    };
    let Some(label) = label else {
        return;
    };
    let text = row::group_text(field, &group.title, &group.totals, &context);
    let is_dim = field == Field::Signal && group.totals.strongest_dbm.is_none();
    set_text(&label, &text, is_dim);
}

fn set_text(label: &gtk::Label, text: &str, is_dim: bool) {
    if is_dim {
        label.add_css_class("dim-label");
    } else {
        label.remove_css_class("dim-label");
    }
    if label.text() != text {
        // Never `set_markup`: names are chosen by strangers.
        label.set_text(text);
    }
}

/// `dbm` includes the antenna offset.
fn set_bar(child: &gtk::Widget, dbm: Option<f64>) {
    if let Some(bar) = child.first_child().and_downcast::<gtk::LevelBar>() {
        // Not visible instead of empty: an empty bar looks like 0.
        bar.set_opacity(if dbm.is_some() { 1.0 } else { 0.0 });
        bar.set_value(dbm.map_or(0.0, |dbm| (dbm + 95.0).clamp(0.0, 60.0)));
    }
}

/// Colors the whole cell, not only its content.
fn mark_cell(child: &gtk::Widget, mark: &mut Mark, color: Option<RuleColor>) {
    if *mark != color
        && let Some(cell) = child.parent()
    {
        palette::mark(&cell, color);
        *mark = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;
    use std::time::SystemTime;
    use wavewalk_core::{Condition, Operand, Operator};

    fn names(table: &Table) -> Vec<String> {
        table.shown_rows().iter().map(Row::name).collect()
    }

    fn condition(field: Field, operator: Operator, operand: Operand) -> Filter {
        Filter::Condition(Condition::new(field, operator, Some(operand)).unwrap())
    }

    /// One test, because GTK works on one thread only. It needs a display, but
    /// opens no window.
    #[test]
    fn organizes_networks() {
        if gtk::init().is_err() {
            // GitHub Actions sets CI. A skipped test would look like a passed one there.
            assert!(std::env::var_os("CI").is_none(), "no display");
            eprintln!("skipped: no display");
            return;
        }
        let table = Table::new(Context {
            clock: Clock::Live(SystemTime::UNIX_EPOCH),
            offset_db: 0.0,
        });
        let mut other = row(4, "Other", -80);
        other.primary_mhz = Some(2412);
        let rows = vec![
            row(1, "Home", -50),
            row(2, "Home", -70),
            row(3, "", -60),
            other,
        ];
        table.update(rows.clone(), []);
        assert_eq!(names(&table), ["Home", "Hidden network", "Home", "Other"]);
        assert_eq!((table.len(), table.shown()), (4, 4));

        // The menu sorts like a click on a header.
        assert_eq!(
            table.sorting(),
            Some((Field::Signal, gtk::SortType::Descending))
        );
        let calls = Rc::new(Cell::new(0));
        table.connect_sorting_changed({
            let calls = calls.clone();
            move || calls.set(calls.get() + 1)
        });
        table.sort_by(Field::Name, gtk::SortType::Descending);
        assert_eq!(
            table.sorting(),
            Some((Field::Name, gtk::SortType::Descending))
        );
        assert_eq!(names(&table), ["Hidden network", "Other", "Home", "Home"]);
        assert!(calls.get() > 0);
        table.sort_by(Field::Signal, gtk::SortType::Descending);
        assert_eq!(names(&table), ["Home", "Hidden network", "Home", "Other"]);

        // Selection stays with a network when the order changes.
        table.select_first();
        table.update(vec![row(1, "Home", -90)], []);
        let selected = table.selected();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].row.bssid, rows[0].bssid);
        table.update(vec![row(1, "Home", -50)], []);

        // Search and filters together.
        table.search("home");
        assert_eq!(table.shown(), 2);
        let strong = condition(Field::Signal, Operator::Above, Operand::Number(-60.0));
        table.set_filters(vec![strong.clone()]);
        assert_eq!(names(&table), ["Home"]);
        assert_eq!(table.count(&strong), 1);
        table.set_offset(15.0);
        assert_eq!(table.shown(), 2, "filters see the offset");
        table.set_offset(0.0);
        table.set_filters(Vec::new());
        table.search("");
        assert_eq!(table.shown(), 4);

        // Three groups and four networks, and the selection is kept.
        table.set_grouping(Grouping::Name);
        assert_eq!(table.selection.n_items(), 7);
        assert_eq!(table.selected()[0].row.bssid, rows[0].bssid);
        let first = table.item(0).and_then(|item| group(&item)).unwrap();
        assert_eq!((first.title.as_str(), first.totals.count), ("Home", 2));
        // A selected group stands for its members.
        table.selection.select_item(0, true);
        assert_eq!(table.selected().len(), 2);
        // A closed group stays closed, and is still exported.
        let closed = table.selection.item(0).and_downcast::<gtk::TreeListRow>();
        closed.unwrap().set_expanded(false);
        table.update(vec![row(2, "Home", -55)], []);
        assert_eq!(table.selection.n_items(), 5);
        assert_eq!(table.shown_rows().len(), 4);
        // A network that is gone takes its empty group along.
        table.update(Vec::new(), [rows[3].bssid]);
        assert_eq!(table.selection.n_items(), 3);
        table.set_grouping(Grouping::None);
        assert_eq!(table.selection.n_items(), 3);

        // The first rule that matches counts.
        let rule = |color, filter| Rule {
            name: "x".into(),
            color,
            filter,
        };
        let home = condition(Field::Name, Operator::Is, Operand::Text("home".into()));
        table.set_rules(vec![
            rule(RuleColor::Red, strong),
            rule(RuleColor::Blue, home),
        ]);
        let mut rules: Vec<_> = table.entries().iter().map(|e| e.rule).collect();
        rules.sort();
        assert_eq!(rules, [None, Some(0), Some(0)]);

        // Layouts come back as they were set.
        assert_eq!(table.layout(), Layout::default());
        let layout = Layout {
            columns: vec![Field::Rates, Field::Name, Field::Signal],
            widths: [(Field::Name, 200)].into(),
            ..Layout::default()
        };
        table.set_layout(&layout);
        assert_eq!(table.layout(), layout);
        table.set_layout(&Layout::default());
        assert_eq!(table.layout(), Layout::default());

        table.clear();
        assert_eq!((table.len(), table.shown()), (0, 0));
    }
}
