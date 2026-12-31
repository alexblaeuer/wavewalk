// SPDX-License-Identifier: GPL-3.0-or-later

//! The main window: puts the parts together and follows the workers.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, SystemTime},
};

use adw::prelude::*;
use gtk::{gio, glib};
use wavewalk_core::{Bssid, ChannelRule, Field, Filter, Grouping, Measured, Row, Situation};
use wavewalk_ie::Band;
use wavewalk_source::{Adapter, MockSource, Nl80211Source, SourceError};

use crate::{
    analysis_settings::{self, Heard},
    antenna::{self, Reports, adapter_label},
    channel_graph::{self, ChannelGraph, Shape},
    channel_table::{self, ChannelTable},
    columns,
    details::{self, Details},
    filter_editor::{self, Form},
    insights::Insights,
    my_network::{Empty, MyNetwork},
    palette, row,
    row::{Clock, Context},
    rules,
    settings::{SavedFilter, Store, own_key},
    sidebar::Sidebar,
    signal_graph::{self, Line, SignalGraph},
    table::Table,
    worker::{self, Event, Problem, Session, Update},
};

const INTERVALS: [i32; 4] = [5, 10, 30, 60];
const DEFAULT_INTERVAL: i32 = 10;
/// Labels and lengths of the signal graph in seconds. 0 means everything.
const SPANS: [(&str, u64); 4] = [
    ("2 Minutes", 120),
    ("10 Minutes", 600),
    ("1 Hour", 3600),
    ("Everything", 0),
];
const BANDS: [Band; 3] = [Band::Ghz2, Band::Ghz5, Band::Ghz6];
/// More lines cannot be told apart.
const MAX_LINES: usize = 8;
const TICK: Duration = Duration::from_secs(1);
const GROUPINGS: [(&str, Grouping); 4] = [
    ("None", Grouping::None),
    ("Name", Grouping::Name),
    ("Access Point", Grouping::AccessPoint),
    ("Vendor", Grouping::Vendor),
];
/// How long to wait for more while a column is dragged.
const LAYOUT_DELAY: Duration = Duration::from_millis(500);

/// Where the networks on the screen come from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    Adapter(String),
    File(PathBuf),
    Mock(u32),
}

struct Active {
    origin: Origin,
    session: Session,
    /// Receives the events. Aborted when another source takes over.
    receiver: glib::JoinHandle<()>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.receiver.abort();
    }
}

pub struct Window {
    window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    play: gtk::Button,
    picker: gtk::DropDown,
    picker_names: gtk::StringList,
    search: gtk::SearchEntry,
    sidebar: Rc<Sidebar>,
    split: adw::OverlaySplitView,
    origin_banner: adw::Banner,
    problem_banner: adw::Banner,
    antenna_label: gtk::Label,
    pages: gtk::Stack,
    status: adw::StatusPage,
    show_all: gtk::Button,
    toasts: adw::ToastOverlay,
    group_buttons: Vec<gtk::ToggleButton>,
    group_note: gtk::Label,
    /// Parts of the menu "Columns".
    layout_names: gio::Menu,
    sort_columns: gio::Menu,
    table: Table,
    signal_note: gtk::Label,
    signal_graph: SignalGraph,
    span: gtk::DropDown,
    channel_note: gtk::Label,
    channel_graph: ChannelGraph,
    /// The same choice in the two views about channels.
    band_buttons: [Vec<gtk::ToggleButton>; 2],
    quietest: gtk::Label,
    channel_table: ChannelTable,
    insights: Insights,
    insights_page: adw::ViewStackPage,
    my_network: MyNetwork,
    views: adw::ViewStack,
    details: Rc<Details>,

    active: RefCell<Option<Active>>,
    /// The adapter to go back to after a file.
    last_adapter: RefCell<Option<String>>,
    adapters: RefCell<Vec<Adapter>>,
    store: Rc<Store>,
    /// Runs shortly after the user moved or resized a column.
    layout_timer: RefCell<Option<glib::SourceId>>,
    is_running: Cell<bool>,
    interval: Cell<Duration>,
    /// Time of the latest data.
    updated_at: Cell<Option<SystemTime>>,
    reports: Cell<Option<Reports>>,
    skipped: Cell<usize>,
    measured: RefCell<BTreeMap<u32, Measured>>,
    /// At least one scan ended well.
    is_scanned: Cell<bool>,
    is_loading: Cell<bool>,
    /// The program changes the picker, not the user.
    is_filling_picker: Cell<bool>,
    band: Cell<Band>,
    /// The selection in the last call, to notice when the user changes it.
    main_selection: Cell<Option<wavewalk_core::Bssid>>,
}

impl Window {
    /// Opens a window that scans, or shows a file or invented networks.
    pub fn open(
        app: &adw::Application,
        store: &Rc<Store>,
        mock: Option<u32>,
        file: Option<PathBuf>,
    ) {
        let this = Self::build(app, store);
        this.connect();
        this.connect_organizing();
        this.connect_colors();
        match mock {
            Some(count) => {
                this.fill_picker(&[format!("Sample data ({count} networks)")], Some(0));
                this.start(Origin::Mock(count));
            }
            None => this.follow_adapters(),
        }
        if let Some(file) = file {
            this.start(Origin::File(file));
        }
        this.window.present();
        // The window keeps the rest alive. Everything else refers to it weakly.
        let window = this.window.clone();
        let this = RefCell::new(Some(this));
        window.connect_destroy(move |_| {
            this.take();
        });
    }

    fn build(app: &adw::Application, store: &Rc<Store>) -> Rc<Self> {
        let title = adw::WindowTitle::new("Wavewalk", "");
        let play = gtk::Button::builder()
            .action_name("win.toggle-scan")
            .build();
        let picker_names = gtk::StringList::new(&[]);
        let picker = gtk::DropDown::builder()
            .model(&picker_names)
            .tooltip_text("Wi-Fi Adapter")
            .build();
        picker.update_property(&[gtk::accessible::Property::Label("Wi-Fi Adapter")]);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Name, BSSID, vendor or AP name")
            .width_chars(20)
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search Networks")]);
        let toggle_sidebar = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show Sidebar")
            .active(true)
            .build();
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Main Menu")
            .menu_model(&menu())
            .primary(true)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&toggle_sidebar);
        header.pack_start(&play);
        header.pack_start(&picker);
        header.pack_end(&menu);
        header.pack_end(&search);

        let origin_banner = adw::Banner::builder().use_markup(false).build();
        let problem_banner = adw::Banner::builder().use_markup(false).build();
        let antenna_label = gtk::Label::builder()
            .visible(false)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["accent", "caption-heading"])
            .build();

        let table = Table::new(Context {
            clock: Clock::Live(SystemTime::now()),
            offset_db: 0.0,
        });
        let show_all = gtk::Button::builder()
            .label("Show All Networks")
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .build();
        let status = adw::StatusPage::builder()
            .child(&show_all)
            .css_classes(["compact"])
            .build();

        let group_box = gtk::Box::builder()
            .css_classes(["linked"])
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        group_box.update_property(&[gtk::accessible::Property::Label("Group by")]);
        let mut group_buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (title, _) in GROUPINGS {
            let button = gtk::ToggleButton::with_label(title);
            button.set_group(group_buttons.first());
            group_box.append(&button);
            group_buttons.push(button);
        }
        let group_note = note();
        let (layout_names, sort_columns) = (gio::Menu::new(), gio::Menu::new());
        let columns_button = gtk::MenuButton::builder()
            .label("Columns")
            .menu_model(&columns_menu(&layout_names, &sort_columns))
            .css_classes(["flat"])
            .build();
        let organize = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        organize.append(&gtk::Label::new(Some("Group by")));
        organize.append(&group_box);
        organize.append(&group_note);
        organize.append(&columns_button);
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&loading_page(), Some("loading"));
        pages.add_named(&status, Some("status"));
        pages.add_named(table.widget(), Some("table"));

        let signal_graph = SignalGraph::new();
        let signal_note = note();
        let span = gtk::DropDown::from_strings(&SPANS.map(|s| s.0));
        span.set_tooltip_text(Some("Period"));
        span.update_property(&[gtk::accessible::Property::Label("Period")]);
        let signal_page = view_page(
            "Signal over Time",
            &[],
            &signal_note,
            Some(span.upcast_ref()),
            signal_graph.widget(),
        );

        let channel_graph = ChannelGraph::new();
        let channel_note = note();
        let (buttons, graph_buttons) = band_picker();
        let (table_bands, table_buttons) = band_picker();
        let channel_table = ChannelTable::new(&table_bands);
        let quietest = gtk::Label::builder().css_classes(["heading"]).build();
        let channel_page = view_page(
            "Channels",
            &[buttons.upcast_ref()],
            &channel_note,
            Some(quietest.upcast_ref()),
            channel_graph.widget(),
        );

        let views = adw::ViewStack::builder().vexpand(true).build();
        views.add_titled_with_icon(
            &signal_page,
            Some("signal"),
            "Signal",
            "network-cellular-signal-good-symbolic",
        );
        views.add_titled_with_icon(
            &channel_page,
            Some("channels"),
            "Channels",
            "network-wireless-symbolic",
        );
        views.add_titled_with_icon(
            channel_table.widget(),
            Some("channel-use"),
            "Channel Use",
            "view-list-bullet-symbolic",
        );
        let insights = Insights::new();
        let insights_page = views.add_titled_with_icon(
            insights.widget(),
            Some("insights"),
            "Insights",
            "dialog-information-symbolic",
        );
        let my_network = MyNetwork::new();
        views.add_titled_with_icon(
            my_network.widget(),
            Some("my-network"),
            "My Network",
            "user-home-symbolic",
        );
        let details = Details::new();
        views.add_titled_with_icon(
            details.widget(),
            Some("details"),
            "Details",
            "view-list-symbolic",
        );
        let switcher = adw::ViewSwitcher::builder()
            .stack(&views)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .halign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let lower = gtk::Box::new(gtk::Orientation::Vertical, 0);
        lower.append(&switcher);
        lower.append(&views);

        let upper = gtk::Box::new(gtk::Orientation::Vertical, 0);
        upper.append(&organize);
        upper.append(&pages);
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&upper)
            .end_child(&lower)
            .resize_start_child(true)
            .resize_end_child(true)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .position(360)
            .build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&origin_banner);
        content.append(&problem_banner);
        content.append(&antenna_label);
        content.append(&paned);

        let sidebar = Sidebar::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar(sidebar.widget())
            .content(&content)
            .min_sidebar_width(180.0)
            .max_sidebar_width(220.0)
            .build();
        toggle_sidebar
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        let toolbar = adw::ToolbarView::builder().content(&split).build();
        toolbar.add_top_bar(&header);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Wavewalk")
            .default_width(1440)
            .default_height(820)
            .width_request(680)
            .height_request(480)
            .content(&toasts)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            900.0,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&search, "width-chars", Some(&8i32.to_value()));
        let policy = adw::ViewSwitcherPolicy::Narrow;
        narrow.add_setter(&switcher, "policy", Some(&policy.to_value()));
        window.add_breakpoint(narrow);
        window.set_help_overlay(shortcuts().as_ref());

        Rc::new(Self {
            window,
            title,
            play,
            picker,
            picker_names,
            search,
            sidebar,
            split,
            origin_banner,
            problem_banner,
            antenna_label,
            pages,
            status,
            show_all,
            toasts,
            group_buttons,
            group_note,
            layout_names,
            sort_columns,
            table,
            signal_note,
            signal_graph,
            span,
            channel_note,
            channel_graph,
            band_buttons: [graph_buttons, table_buttons],
            quietest,
            channel_table,
            insights,
            insights_page,
            my_network,
            views,
            details,
            active: RefCell::default(),
            last_adapter: RefCell::default(),
            adapters: RefCell::default(),
            store: store.clone(),
            layout_timer: RefCell::default(),
            is_running: Cell::new(true),
            interval: Cell::new(seconds(stored_interval(store))),
            updated_at: Cell::new(None),
            reports: Cell::new(None),
            skipped: Cell::new(0),
            measured: RefCell::default(),
            is_scanned: Cell::new(false),
            is_loading: Cell::new(true),
            is_filling_picker: Cell::new(false),
            band: Cell::new(Band::Ghz2),
            main_selection: Cell::new(None),
        })
    }

    /// Runs `then` with the window, as long as it exists.
    fn weakly(self: &Rc<Self>, then: impl Fn(&Rc<Self>) + 'static) -> impl Fn() + 'static {
        let weak = Rc::downgrade(self);
        move || {
            if let Some(this) = weak.upgrade() {
                then(&this);
            }
        }
    }

    fn connect(self: &Rc<Self>) {
        // After a dialog that was opened from a menu, the focus returns to the
        // closed menu. Keyboard shortcuts would not work there.
        self.window.connect_visible_dialog_notify({
            let weak = Rc::downgrade(self);
            move |window| {
                let focus = gtk::prelude::GtkWindowExt::focus(window);
                if window.visible_dialog().is_none()
                    && focus.is_some_and(|widget| !widget.is_mapped())
                    && let Some(this) = weak.upgrade()
                    && !(this.table.widget().is_mapped() && this.table.grab_focus())
                {
                    gtk::prelude::GtkWindowExt::set_focus(window, None::<&gtk::Widget>);
                }
            }
        });
        let entry = |name: &str, then: Box<dyn Fn()>| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| then());
            self.window.add_action(&action);
        };
        entry("toggle-scan", Box::new(self.weakly(|w| w.toggle_scan())));
        entry("open", Box::new(self.weakly(|w| w.choose_file())));
        entry("live", Box::new(self.weakly(|w| w.go_live())));
        entry("adapter", Box::new(self.weakly(|w| w.show_adapter())));
        entry("about", Box::new(self.weakly(|w| w.show_about())));
        entry(
            "search",
            Box::new(self.weakly(|w| {
                w.search.grab_focus();
            })),
        );
        entry(
            "toggle-sidebar",
            Box::new(self.weakly(|w| w.split.set_show_sidebar(!w.split.shows_sidebar()))),
        );
        let interval = gio::SimpleAction::new_stateful(
            "interval",
            Some(glib::VariantTy::INT32),
            &stored_interval(&self.store).to_variant(),
        );
        let weak = Rc::downgrade(self);
        interval.connect_activate(move |action, value| {
            let chosen = value.and_then(|v| v.get::<i32>());
            if let (Some(this), Some(chosen)) = (weak.upgrade(), chosen) {
                action.set_state(&chosen.to_variant());
                this.interval.set(seconds(chosen));
                this.store.change(|s| s.scan_interval = Some(chosen));
                if let Some(active) = &*this.active.borrow() {
                    active.session.set_interval(seconds(chosen));
                }
            }
        });
        self.window.add_action(&interval);

        let search = self.weakly(|w| {
            w.table.search(&w.search.text());
            w.shown_changed();
        });
        self.search.connect_search_changed(move |_| search());
        self.search.set_key_capture_widget(None::<&gtk::Widget>);
        let leave = self.weakly(|w| {
            w.search.set_text("");
            w.table.widget().child_focus(gtk::DirectionType::TabForward);
        });
        self.search.connect_stop_search(move |_| leave());

        let choose = self.weakly(|w| w.adapter_chosen());
        self.picker.connect_selected_notify(move |_| choose());
        let live = self.weakly(|w| w.go_live());
        self.origin_banner.connect_button_clicked(move |_| live());

        let selected = self.weakly(|w| w.selection_changed());
        self.table
            .selection()
            .connect_selection_changed(move |_, _, _| selected());
        let span = self.weakly(|w| w.draw_signal());
        self.span.connect_selected_notify(move |_| span());
        for (button, band) in self
            .band_buttons
            .iter()
            .flat_map(|buttons| buttons.iter().zip(BANDS))
        {
            let choose = self.weakly(move |w| {
                if w.band.replace(band) != band {
                    w.show_band();
                    w.draw_channels();
                    w.draw_analysis();
                }
            });
            button.connect_toggled(move |button| {
                if button.is_active() {
                    choose();
                }
            });
        }

        let view = self.weakly(|w| w.draw_analysis());
        self.views.connect_visible_child_notify(move |_| view());

        let tick = self.weakly(|w| w.tick());
        let source = glib::timeout_add_local(TICK, move || {
            tick();
            glib::ControlFlow::Continue
        });
        let source = Cell::new(Some(source));
        self.window.connect_destroy(move |_| {
            if let Some(source) = source.take() {
                source.remove();
            }
        });
    }

    /// Filters, groups, rules, columns and export.
    fn connect_organizing(self: &Rc<Self>) {
        let named = |name: &str, then: fn(&Rc<Self>, &str)| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, value| {
                if let (Some(this), Some(value)) = (weak.upgrade(), value.and_then(|v| v.str())) {
                    then(&this, value);
                }
            });
            self.window.add_action(&action);
        };
        named("edit-filter", |w, name| w.edit_filter(Some(name)));
        named("delete-filter", Self::delete_filter);
        named("export-table", |w, which| w.export_table(which == "all"));
        let simple = |name: &str, then: fn(&Rc<Self>)| {
            let action = gio::SimpleAction::new(name, None);
            let run = self.weakly(then);
            action.connect_activate(move |_, _| run());
            self.window.add_action(&action);
        };
        simple("new-filter", |w| w.edit_filter(None));
        simple("rules", |w| w.show_rules());
        simple("analysis", |w| w.show_analysis_settings(false));
        simple("own-networks", |w| w.show_analysis_settings(true));
        simple("mark-connected", |w| w.mark_connected());
        simple("columns", |w| w.show_columns());
        simple("export-history", |w| w.export_history());

        let filter = self.weakly(|w| w.apply_filters());
        self.sidebar.connect_changed(filter);
        let show_all = self.weakly(|w| {
            w.search.set_text("");
            w.sidebar.clear();
        });
        self.show_all.connect_clicked(move |_| show_all());

        let grouping = self.store.get().grouping;
        for (button, (_, by)) in self.group_buttons.iter().zip(GROUPINGS) {
            button.set_active(by == grouping);
            let choose = self.weakly(move |w| {
                w.store.change(|s| s.grouping = by);
                w.apply_grouping(by);
            });
            button.connect_toggled(move |button| {
                if button.is_active() {
                    choose();
                }
            });
        }
        self.apply_grouping(grouping);

        let layout = self.store.get().current_layout().name;
        let action = gio::SimpleAction::new_stateful(
            "layout",
            Some(glib::VariantTy::STRING),
            &layout.to_variant(),
        );
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, value| {
            if let (Some(this), Some(name)) = (weak.upgrade(), value.and_then(|v| v.str())) {
                this.save_layout();
                this.store.change(|s| name.clone_into(&mut s.layout));
                this.apply_layout();
            }
        });
        self.window.add_action(&action);
        self.connect_sorting();
        self.apply_layout();
        let changed = self.weakly(|w| w.layout_touched());
        self.table.connect_layout_changed(changed);
        // The last change may still be waiting.
        let save = self.weakly(|w| w.save_layout());
        self.window.connect_close_request(move |_| {
            save();
            glib::Propagation::Proceed
        });

        self.table.set_rules(self.store.get().rules.clone());
        self.table.set_own_networks(&self.store.get().own_networks);
        let weak = Rc::downgrade(self);
        self.store.listen(move |problem| {
            if let Some(this) = weak.upgrade() {
                let dialog = adw::AlertDialog::new(Some("Problem with the Settings"), None);
                dialog.set_body(problem);
                dialog.add_response("close", "Close");
                dialog.present(Some(&this.window));
            }
        });
    }

    /// The column headers cannot be reached with the keyboard. This menu can.
    fn connect_sorting(self: &Rc<Self>) {
        let add = |name: &str, then: fn(&Table, &str)| {
            let kind = Some(glib::VariantTy::STRING);
            let action = gio::SimpleAction::new_stateful(name, kind, &"".to_variant());
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, value| {
                if let (Some(this), Some(value)) = (weak.upgrade(), value.and_then(|v| v.str())) {
                    then(&this.table, value);
                }
            });
            self.window.add_action(&action);
        };
        add("sort", |table, title| {
            let order = table.sorting().map_or(gtk::SortType::Ascending, |s| s.1);
            if let Some(field) = Field::ALL.into_iter().find(|f| f.title() == title) {
                table.sort_by(field, order);
            }
        });
        add("sort-order", |table, order| {
            if let Some((field, _)) = table.sorting() {
                table.sort_by(field, sort_order(order));
            }
        });
        self.show_sorting();
        let changed = self.weakly(|w| w.show_sorting());
        self.table.connect_sorting_changed(changed);
    }

    /// Marks the current choice in the menu, also after a click on a header.
    fn show_sorting(&self) {
        let (field, order) = match self.table.sorting() {
            Some((field, gtk::SortType::Descending)) => (field.title(), DESCENDING),
            Some((field, _)) => (field.title(), ASCENDING),
            None => ("", ""),
        };
        self.window.change_action_state("sort", &field.to_variant());
        self.window
            .change_action_state("sort-order", &order.to_variant());
    }

    /// Network colors as CSS, and again whenever the style changes.
    fn connect_colors(self: &Rc<Self>) {
        let provider = gtk::CssProvider::new();
        let display = gtk::prelude::WidgetExt::display(&self.window);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let load = move |style: &adw::StyleManager| {
            let css = palette::css(style.is_dark());
            provider.load_from_string(&format!("{css}\n{CSS}"));
        };
        let style = adw::StyleManager::for_display(&display);
        load(&style);
        let handler = style.connect_dark_notify(load);
        let handler = Cell::new(Some(handler));
        self.window.connect_destroy(move |_| {
            if let Some(handler) = handler.take() {
                style.disconnect(handler);
            }
        });
    }

    // Sources

    fn follow_adapters(self: &Rc<Self>) {
        let adapters = match worker::watch_adapters() {
            Ok(adapters) => adapters,
            Err(error) => {
                self.show_problem(Some(&format!("Could not look for adapters: {error}")));
                return;
            }
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(found) = adapters.recv().await {
                match weak.upgrade() {
                    Some(this) => this.adapters_changed(found),
                    // Drops the receiver, which ends the thread.
                    None => return,
                }
            }
        });
    }

    fn adapters_changed(self: &Rc<Self>, found: worker::Adapters) {
        let (adapters, error) = match found {
            Ok(adapters) => (adapters, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let current = match self.origin() {
            Some(Origin::Adapter(name)) => Some(name),
            _ => self.last_adapter.borrow().clone(),
        };
        let position = |name: &String| adapters.iter().position(|a| a.interface.name == *name);
        let is_there = current.as_ref().and_then(position);
        let labels: Vec<_> = adapters.iter().map(adapter_label).collect();
        let rules = |adapters: &[Adapter]| {
            let used = is_there.and_then(|i| adapters.get(i));
            used.map(|a| a.channels.clone())
        };
        let has_new_rules = rules(&self.adapters.borrow()) != rules(&adapters);
        let is_live = !matches!(self.origin(), Some(Origin::File(_)));
        self.fill_picker(&labels, is_there.filter(|_| is_live));
        self.adapters.replace(adapters);

        if !is_live {
            return;
        }
        if has_new_rules {
            self.draw_channels();
            self.draw_analysis();
        }
        let has_session = self.active.borrow().is_some();
        match (current, is_there, error) {
            // It came back, or never left.
            (Some(name), Some(_), _) => {
                if !has_session {
                    self.start(Origin::Adapter(name));
                }
            }
            // Keep what it found, but stop.
            (Some(name), None, _) => {
                self.active.replace(None);
                self.is_loading.set(false);
                self.show_problem(Some(&format!(
                    "The adapter “{name}” is gone. Plug it in again or choose another one."
                )));
                self.show_state();
                self.draw_signal();
            }
            (None, _, Some(error)) => {
                self.is_loading.set(false);
                self.show_problem(Some(&error.to_string()));
                self.show_state();
            }
            (None, _, None) => {
                // Scanning works best in the normal mode.
                let adapters = self.adapters.borrow();
                let is_managed =
                    |a: &&Adapter| a.interface.mode == wavewalk_source::InterfaceMode::Managed;
                let best = adapters.iter().find(is_managed).or(adapters.first());
                let name = best.map(|a| a.interface.name.clone());
                drop(adapters);
                if let Some(name) = name {
                    self.start(Origin::Adapter(name));
                }
            }
        }
    }

    /// Replaces only what differs, so that an open list does not jump.
    fn fill_picker(&self, labels: &[String], selected: Option<usize>) {
        self.is_filling_picker.set(true);
        let known: Vec<_> = (0..self.picker_names.n_items())
            .filter_map(|i| self.picker_names.string(i))
            .collect();
        if known != labels {
            let labels: Vec<_> = labels.iter().map(String::as_str).collect();
            self.picker_names
                .splice(0, self.picker_names.n_items(), &labels);
        }
        self.picker.set_visible(!labels.is_empty());
        self.show_in_picker(selected);
    }

    fn show_in_picker(&self, position: Option<usize>) {
        self.is_filling_picker.set(true);
        let position = position.and_then(|p| u32::try_from(p).ok());
        self.picker
            .set_selected(position.unwrap_or(gtk::INVALID_LIST_POSITION));
        self.is_filling_picker.set(false);
    }

    fn adapter_position(&self, name: &str) -> Option<usize> {
        let adapters = self.adapters.borrow();
        adapters.iter().position(|a| a.interface.name == name)
    }

    fn adapter_chosen(self: &Rc<Self>) {
        if self.is_filling_picker.get() {
            return;
        }
        let chosen = usize::try_from(self.picker.selected()).ok();
        let name = chosen.and_then(|i| {
            self.adapters
                .borrow()
                .get(i)
                .map(|a| a.interface.name.clone())
        });
        if let Some(name) = name {
            self.start(Origin::Adapter(name));
        }
    }

    fn origin(&self) -> Option<Origin> {
        self.active.borrow().as_ref().map(|a| a.origin.clone())
    }

    /// Shows another source. Data from different sources is never mixed.
    fn start(self: &Rc<Self>, origin: Origin) {
        self.active.replace(None);
        self.table.clear();
        self.updated_at.set(None);
        self.reports.set(None);
        self.skipped.set(0);
        self.measured.take();
        self.is_scanned.set(false);
        self.main_selection.set(None);
        self.is_loading.set(true);
        self.is_running.set(true);
        self.show_problem(None);

        let interval = self.interval.get();
        let started = match &origin {
            Origin::Adapter(name) => {
                self.last_adapter.replace(Some(name.clone()));
                let name = name.clone();
                Session::live(move || Nl80211Source::open(&name), interval)
            }
            Origin::Mock(count) => {
                let count = *count;
                Session::live(move || Ok(MockSource::new(count, 7)), interval)
            }
            Origin::File(path) => Session::file(path.clone()),
        };
        let (session, events) = match started {
            Ok(started) => started,
            Err(error) => {
                self.is_loading.set(false);
                self.show_problem(Some(&format!("Could not start: {error}")));
                self.show_state();
                return;
            }
        };
        let weak = Rc::downgrade(self);
        let receiver = glib::spawn_future_local(async move {
            while let Ok(event) = events.recv().await {
                let Some(this) = weak.upgrade() else { return };
                let is_last = matches!(event, Event::FileDone { .. } | Event::FileFailed(_));
                // This may replace the session that belongs to this loop.
                this.handle(event);
                if is_last {
                    return;
                }
            }
            if let Some(this) = weak.upgrade() {
                this.is_loading.set(false);
                this.show_problem(Some("Scanning stopped unexpectedly. Restart Wavewalk."));
                this.show_state();
            }
        });

        let banner = match &origin {
            Origin::File(path) => Some((file_name(path), "Back to Live")),
            Origin::Mock(_) => Some(("Sample data. These networks are invented.".into(), "")),
            Origin::Adapter(_) => None,
        };
        if let Some((text, button)) = &banner {
            self.origin_banner.set_title(&match origin {
                Origin::File(_) => format!("From a file, not live: {text}"),
                _ => text.clone(),
            });
            self.origin_banner
                .set_button_label(Some(*button).filter(|b| !b.is_empty()));
        }
        self.origin_banner.set_revealed(banner.is_some());
        let is_file = matches!(origin, Origin::File(_));
        self.show_in_picker(match &origin {
            Origin::Adapter(name) => self.adapter_position(name),
            Origin::Mock(_) => Some(0),
            // No adapter is in use now, so that any can be chosen.
            Origin::File(_) => None,
        });
        let everything = u32::try_from(SPANS.len() - 1).unwrap_or(0);
        self.span.set_selected(if is_file { everything } else { 0 });
        self.active.replace(Some(Active {
            origin,
            session,
            receiver,
        }));
        self.show_band();
        self.apply_antenna();
        self.table.set_clock(self.clock());
        self.show_state();
        self.draw_signal();
        self.draw_channels();
        self.draw_analysis();
    }

    fn go_live(self: &Rc<Self>) {
        let last = self.last_adapter.borrow().clone();
        let known = last.filter(|name| self.adapter_position(name).is_some());
        let first = || Some(self.adapters.borrow().first()?.interface.name.clone());
        match known.or_else(first) {
            Some(name) => self.start(Origin::Adapter(name)),
            None => {
                self.active.replace(None);
                self.table.clear();
                self.is_loading.set(false);
                self.origin_banner.set_revealed(false);
                self.show_problem(Some(&SourceError::NoAdapter.to_string()));
                self.show_state();
            }
        }
    }

    fn handle(self: &Rc<Self>, event: Event) {
        match event {
            Event::Update(update) => self.update(update),
            Event::Scanned(problem) => {
                self.is_loading.set(false);
                let text = problem.as_ref().map(Problem::to_string);
                self.show_problem(text.as_deref());
                self.show_state();
            }
            Event::FileDone { is_incomplete } => {
                self.is_loading.set(false);
                let mut problems = Vec::new();
                if is_incomplete {
                    problems.push(
                        "The file is damaged or cut off. This is what could be read.".to_owned(),
                    );
                }
                match self.skipped.get() {
                    0 => {}
                    1 => problems.push("1 damaged packet was skipped.".to_owned()),
                    n => problems.push(format!("{n} damaged packets were skipped.")),
                }
                self.show_problem(
                    Some(problems.join(" "))
                        .as_deref()
                        .filter(|p| !p.is_empty()),
                );
                self.show_state();
            }
            Event::FileFailed(error) => {
                let name = match self.origin() {
                    Some(Origin::File(path)) => file_name(&path),
                    _ => String::new(),
                };
                let dialog =
                    adw::AlertDialog::new(Some("Could Not Open File"), Some(&error.to_string()));
                dialog.set_heading_use_markup(false);
                dialog.set_body(&format!("{name}: {error}"));
                dialog.add_response("close", "Close");
                dialog.present(Some(&self.window));
                self.go_live();
            }
        }
    }

    fn update(&self, update: Update) {
        let is_first = self.updated_at.replace(Some(update.at)).is_none();
        self.skipped.set(update.skipped);
        self.reports.set(Some(Reports {
            noise: update.reports_noise,
            survey: update.reports_survey,
        }));
        self.measured.replace(update.measured);
        if update.was_scanned {
            self.is_scanned.set(true);
        }
        self.table.update(update.rows, update.removed);
        if is_first || self.main_selection.get().is_none() {
            self.table.select_first();
        }
        self.table.set_clock(self.clock());
        self.show_state();
        self.draw_signal();
        self.draw_channels();
        self.draw_analysis();
    }

    // Organizing

    fn apply_filters(&self) {
        let filters = self.sidebar.filters(&self.store.get().filters);
        self.table.set_filters(filters);
        self.shown_changed();
    }

    /// Other networks are shown now. GTK does not tell when a selected row
    /// goes away.
    fn shown_changed(&self) {
        self.table.select_first();
        self.selection_changed();
        self.show_state();
    }

    fn apply_grouping(&self, grouping: Grouping) {
        self.group_note.set_text(match grouping {
            Grouping::AccessPoint => {
                "A guess, based on similar addresses and on what the networks advertise."
            }
            _ => "",
        });
        self.table.set_grouping(grouping);
        self.shown_changed();
    }

    /// Networks that a filter matches, and all.
    fn counter(self: &Rc<Self>) -> impl Fn(&Filter) -> (usize, usize) + 'static {
        let weak = Rc::downgrade(self);
        move |filter| {
            let this = weak.upgrade();
            this.map_or((0, 0), |w| (w.table.count(filter), w.table.len()))
        }
    }

    fn edit_filter(self: &Rc<Self>, name: Option<&str>) {
        let settings = self.store.get();
        let known = settings
            .filters
            .iter()
            .find(|f| Some(f.name.as_str()) == name)
            .cloned();
        if known.as_ref().is_some_and(|f| f.filter.as_list().is_none()) {
            self.toast("This filter has groups of conditions. Edit it in the settings file.");
            return;
        }
        let form = Form {
            title: if known.is_some() {
                "Edit Filter"
            } else {
                "New Filter"
            },
            name: known.as_ref().map(|f| f.name.clone()).unwrap_or_default(),
            taken: settings
                .filters
                .iter()
                .map(|f| f.name.clone())
                .filter(|n| known.as_ref().is_none_or(|k| k.name != *n))
                .collect(),
            filter: known.as_ref().map(|f| f.filter.clone()),
            color: None,
        };
        drop(settings);
        let old = known.map(|f| f.name);
        let weak = Rc::downgrade(self);
        filter_editor::show(&self.window, form, self.counter(), move |filled| {
            let Some(this) = weak.upgrade() else { return };
            let filter = SavedFilter {
                name: filled.name,
                filter: filled.filter,
            };
            this.store
                .change(|s| s.set_filter(old.as_deref(), filter.clone()));
            this.sidebar.saved_as(old.as_deref(), &filter.name);
        });
    }

    fn delete_filter(self: &Rc<Self>, name: &str) {
        let filters = self.store.get().filters.clone();
        let Some(filter) = filters.into_iter().find(|f| f.name == name) else {
            return;
        };
        self.store.change(|s| s.filters.retain(|f| f.name != name));
        self.sidebar.deleted(name);
        let toast = adw::Toast::builder()
            .use_markup(false)
            .title(format!("“{name}” deleted"))
            .button_label("Undo")
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.store.change(|s| s.set_filter(None, filter.clone()));
                this.show_state();
            }
        });
        self.toasts.add_toast(toast);
    }

    fn show_rules(self: &Rc<Self>) {
        let changed = self.weakly(|w| w.table.set_rules(w.store.get().rules.clone()));
        rules::show_dialog(&self.window, &self.store, self.counter(), changed);
    }

    fn show_columns(self: &Rc<Self>) {
        self.save_layout();
        let changed = self.weakly(|w| w.apply_layout());
        columns::show_dialog(&self.window, &self.store, changed);
    }

    /// Shows the layout from the settings, and all layouts in the menu.
    fn apply_layout(&self) {
        let (layout, names) = {
            let settings = self.store.get();
            (settings.current_layout(), settings.layout_names())
        };
        self.table.set_layout(&layout);
        self.window
            .change_action_state("layout", &layout.name.to_variant());
        self.layout_names.remove_all();
        for name in names {
            // Underscores would mark a key.
            let item = gio::MenuItem::new(Some(&name.replace('_', "__")), None);
            item.set_action_and_target_value(Some("win.layout"), Some(&name.to_variant()));
            self.layout_names.append_item(&item);
        }
        self.sort_columns.remove_all();
        for field in &layout.columns {
            let item = gio::MenuItem::new(Some(field.title()), None);
            let title = field.title().to_variant();
            item.set_action_and_target_value(Some("win.sort"), Some(&title));
            self.sort_columns.append_item(&item);
        }
    }

    /// The user moved or resized a column. More of it may follow.
    fn layout_touched(self: &Rc<Self>) {
        let save = self.weakly(|w| {
            // This one has just run, so it cannot be removed any more.
            w.layout_timer.take();
            w.store_layout();
        });
        let timer = glib::timeout_add_local_once(LAYOUT_DELAY, save);
        if let Some(old) = self.layout_timer.replace(Some(timer)) {
            old.remove();
        }
    }

    /// Saves now what waits to be saved.
    fn save_layout(&self) {
        if let Some(timer) = self.layout_timer.take() {
            timer.remove();
            self.store_layout();
        }
    }

    fn store_layout(&self) {
        let mut layout = self.table.layout();
        layout.name = self.store.get().current_layout().name;
        self.store.change(|settings| {
            settings.layout.clone_from(&layout.name);
            settings.set_layout(layout.clone());
        });
    }

    // Export

    fn export_table(self: &Rc<Self>, all_columns: bool) {
        if self.table.shown() == 0 {
            self.toast("There are no networks to export.");
            return;
        }
        let create = self.weakly_with(move |w| {
            let rows = w.table.shown_rows();
            let fields = if all_columns {
                Field::ALL.to_vec()
            } else {
                w.table.layout().columns
            };
            let (offset_db, count) = (w.offset_db(), rows.len());
            let networks = if count == 1 { "network" } else { "networks" };
            Export {
                what: format!("{count} {networks}"),
                create: Box::new(move || wavewalk_core::table_csv(&rows, &fields, offset_db)),
            }
        });
        self.export("networks", create);
    }

    fn export_history(self: &Rc<Self>) {
        let selected: BTreeSet<Bssid> = self.table.selected().iter().map(|e| e.row.bssid).collect();
        let list = self
            .active
            .borrow()
            .as_ref()
            .map(|a| a.session.list.clone());
        let (Some(list), false) = (list, selected.is_empty()) else {
            self.toast("Select the networks whose signal history you want to export.");
            return;
        };
        let create = self.weakly_with(move |w| {
            let (list, selected) = (list.clone(), selected.clone());
            let offset_db = w.offset_db();
            let networks = if selected.len() == 1 {
                "network"
            } else {
                "networks"
            };
            Export {
                what: format!("Signal history of {} {networks}", selected.len()),
                create: Box::new(move || {
                    // Copied, because writing them takes longer.
                    let networks: Vec<_> = {
                        let list = list.lock();
                        selected
                            .iter()
                            .filter_map(|b| list.get(*b))
                            .cloned()
                            .collect()
                    };
                    wavewalk_core::history_csv(&networks, offset_db)
                }),
            }
        });
        self.export("signal", create);
    }

    /// Like [`Self::weakly`], with a result.
    fn weakly_with<T: 'static>(
        self: &Rc<Self>,
        then: impl Fn(&Rc<Self>) -> T + 'static,
    ) -> impl Fn() -> Option<T> + 'static {
        let weak = Rc::downgrade(self);
        move || weak.upgrade().map(|this| then(&this))
    }

    /// Asks for a file and writes it on another thread.
    fn export(self: &Rc<Self>, name: &str, prepare: impl Fn() -> Option<Export> + 'static) {
        let now = glib::DateTime::now_local().and_then(|t| t.format("%Y-%m-%d-%H%M"));
        let suffix = now.map(|n| format!("-{n}")).unwrap_or_default();
        let csv = gtk::FileFilter::new();
        csv.set_name(Some("CSV Files"));
        csv.add_suffix("csv");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&csv);
        let dialog = gtk::FileDialog::builder()
            .title("Export as CSV")
            .initial_name(format!("wavewalk-{name}{suffix}.csv"))
            .filters(&filters)
            .build();
        let (weak, window) = (Rc::downgrade(self), self.window.clone());
        glib::spawn_future_local(async move {
            let file = match dialog.save_future(Some(&window)).await {
                Ok(file) => file,
                Err(error) => {
                    if let Some(this) = weak.upgrade() {
                        this.report_dialog_error(&error);
                    }
                    return;
                }
            };
            let Some(Export { what, create }) = prepare() else {
                return;
            };
            let target = file.clone();
            let written = gio::spawn_blocking(move || {
                let content = create().map_err(|e| e.to_string())?;
                target
                    .replace_contents(
                        &content,
                        None,
                        false,
                        gio::FileCreateFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .map_err(|e| e.message().to_owned())
            });
            let result = written.await;
            let Some(this) = weak.upgrade() else { return };
            let name = file.basename().unwrap_or_default();
            match result {
                Ok(Ok(_)) => this.toast(&format!("{what} saved in {}", name.display())),
                Ok(Err(error)) => this.toast(&format!("Could not save the file: {error}")),
                Err(_) => this.toast("Could not save the file."),
            }
        });
    }

    /// Closing a file dialog counts as an error, too, but needs no message.
    fn report_dialog_error(&self, error: &glib::Error) {
        let is_closed = error.matches(gtk::DialogError::Dismissed)
            || error.matches(gtk::DialogError::Cancelled);
        if !is_closed {
            self.toast(&format!("Could not choose a file: {}", error.message()));
        }
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::builder().use_markup(false).title(text).build();
        self.toasts.add_toast(toast);
    }

    fn toggle_scan(&self) {
        if matches!(self.origin(), Some(Origin::File(_)) | None) {
            return;
        }
        let running = !self.is_running.get();
        self.is_running.set(running);
        if let Some(active) = &*self.active.borrow() {
            active.session.set_running(running);
        }
        self.show_state();
        self.draw_signal();
    }

    // Display

    /// Title, button, pages and counts, all from the current state.
    fn show_state(&self) {
        let origin = self.origin();
        let count = self.table.len();
        let shown = self.table.shown();
        let networks = match count {
            1 => "1 network".to_owned(),
            n if shown == n => format!("{n} networks"),
            n => format!("{shown} of {n} networks"),
        };
        let is_running = self.is_running.get();
        let state = match (&origin, is_running) {
            (Some(Origin::File(_)), _) if self.is_loading.get() => "Reading file",
            (Some(Origin::File(_)), _) => "File",
            (None, _) => "Not scanning",
            (_, false) => "Paused",
            (Some(Origin::Mock(_)), true) => "Sample data",
            (Some(Origin::Adapter(_)), true) => "Live",
        };
        self.title.set_subtitle(&format!("{state} · {networks}"));

        let can_scan = matches!(origin, Some(Origin::Adapter(_) | Origin::Mock(_)));
        self.play.set_sensitive(can_scan);
        let (icon, text) = if can_scan && is_running {
            ("media-playback-pause-symbolic", "Pause Scanning")
        } else {
            ("media-playback-start-symbolic", "Start Scanning")
        };
        self.play.set_icon_name(icon);
        self.play.set_tooltip_text(Some(text));

        self.show_all.set_visible(count > 0);
        let page = if count == 0 && self.is_loading.get() {
            "loading"
        } else if shown == 0 {
            let (icon, title, description) = if count > 0 {
                (
                    "edit-find-symbolic",
                    "No Results",
                    "No network matches the search and the filters.",
                )
            } else if origin.is_none() {
                (
                    "network-wireless-disabled-symbolic",
                    "No Wi-Fi Adapter",
                    "Plug in an adapter, or open a capture file from the menu.",
                )
            } else if matches!(origin, Some(Origin::File(_))) {
                (
                    "network-wireless-symbolic",
                    "No Networks",
                    "The file holds no beacons or probe responses.",
                )
            } else {
                (
                    "network-wireless-symbolic",
                    "No Networks Found",
                    "None are in range, or scanning does not work at the moment.",
                )
            };
            self.status.set_icon_name(Some(icon));
            self.status.set_title(title);
            self.status.set_description(Some(description));
            "status"
        } else {
            "table"
        };
        self.pages.set_visible_child_name(page);
        let rows: Vec<_> = self.table.entries().into_iter().map(|e| e.row).collect();
        let saved = self.store.get().filters.clone();
        self.sidebar
            .update(&rows, &saved, |filter| self.table.count(filter));
    }

    fn show_problem(&self, text: Option<&str>) {
        if let Some(text) = text {
            self.problem_banner.set_title(text);
        }
        self.problem_banner.set_revealed(text.is_some());
    }

    /// The offset belongs to an adapter, so files and invented data have none.
    fn offset_db(&self) -> f64 {
        match self.origin() {
            Some(Origin::Adapter(name)) => self
                .store
                .get()
                .antennas
                .get(&name)
                .map_or(0.0, |a| a.offset_db()),
            _ => 0.0,
        }
    }

    /// For the graphs, because their axes include it.
    fn offset_note(&self) -> String {
        match self.offset_db() {
            0.0 => String::new(),
            db => format!(" Antenna offset {} included.", row::offset(db)),
        }
    }

    fn apply_antenna(&self) {
        let offset_db = self.offset_db();
        self.table.set_offset(offset_db);
        let settings = self.store.get();
        let profile = match self.origin() {
            Some(Origin::Adapter(name)) => settings.antennas.get(&name).and_then(|a| a.active()),
            _ => None,
        };
        if let Some(profile) = profile.filter(|p| p.offset_db != 0.0) {
            self.antenna_label.set_text(&format!(
                "Antenna: {}, {} added to all signal values",
                profile.name,
                row::offset(offset_db)
            ));
        }
        self.antenna_label.set_visible(offset_db != 0.0);
    }

    /// What ages are relative to.
    fn clock(&self) -> Clock {
        match self.origin() {
            Some(Origin::File(_)) => Clock::File,
            _ => Clock::Live(SystemTime::now()),
        }
    }

    fn tick(&self) {
        if matches!(self.origin(), Some(Origin::File(_))) {
            return;
        }
        self.table.set_clock(self.clock());
        if self.is_running.get() && self.active.borrow().is_some() {
            self.signal_graph.set_end(SystemTime::now());
        }
    }

    fn selection_changed(&self) {
        let selected = self.table.selected();
        let first = selected.first();
        let main = first.map(|e| e.row.bssid);
        if self.main_selection.replace(main) != main
            && let Some(band) = first.and_then(|e| e.row.band())
            && let Some(position) = BANDS.iter().position(|b| *b == band)
            && let Some(button) = self.band_buttons.iter().find_map(|b| b.get(position))
        {
            // Draws the channels if this is another band.
            button.set_active(true);
        }
        self.draw_signal();
        self.draw_channels();
        self.draw_analysis();
    }

    fn draw_signal(&self) {
        let selected = self.table.selected();
        let mut lines: Vec<_> = selected.iter().map(|e| (e.clone(), true)).collect();
        let mut note = match selected.as_slice() {
            [] => "Select a network in the table to see its signal.".to_owned(),
            [only] => format!("{}.", only.row.name()),
            several => format!("{} networks selected.", several.len()),
        };
        // One radio alone says little about a network that has several.
        if let [only] = selected.as_slice()
            && only.row.has_name()
        {
            let mut others: Vec<_> = self
                .table
                .entries()
                .into_iter()
                .filter(|e| e.row.ssid == only.row.ssid && e.row.bssid != only.row.bssid)
                .map(|e| (e, false))
                .collect();
            if !others.is_empty() {
                others.sort_by(|a, b| Field::Signal.compare(&b.0.row, &a.0.row));
                note = format!(
                    "All radios of {}. The selected one is bold.",
                    only.row.name()
                );
                lines.extend(others);
            }
        }
        if lines.len() > MAX_LINES {
            note = format!("{note} {MAX_LINES} of {} are shown.", lines.len());
            lines.truncate(MAX_LINES);
        }
        self.signal_note
            .set_text(&format!("{note}{}", self.offset_note()));

        let has_one_name = lines
            .windows(2)
            .all(|w| matches!(w, [a, b] if a.0.row.ssid == b.0.row.ssid));
        let active = self.active.borrow();
        let list = active.as_ref().map(|a| a.session.list.lock());
        let lines = lines
            .iter()
            .map(|(entry, is_bold)| Line {
                label: if has_one_name {
                    entry.row.place()
                } else {
                    format!("{}, {}", entry.row.name(), entry.row.place())
                },
                color: entry.color,
                is_bold: *is_bold && lines.len() > 1 && selected.len() == 1,
                samples: list
                    .as_ref()
                    .and_then(|l| l.get(entry.row.bssid))
                    .map(|n| {
                        n.history
                            .iter()
                            .map(|s| (s.at, s.signal.and_then(|s| s.dbm())))
                    })
                    .map(Iterator::collect)
                    .unwrap_or_default(),
            })
            .collect();
        drop(list);

        let is_file = matches!(active.as_ref().map(|a| &a.origin), Some(Origin::File(_)));
        let is_live = !is_file && active.is_some() && self.is_running.get();
        let latest = self.updated_at.get();
        let (end, end_label) = match latest {
            _ if is_live => (SystemTime::now(), "Now".to_owned()),
            Some(at) => (at, row::clock_time(at)),
            None => (SystemTime::now(), String::new()),
        };
        drop(active);
        let span = usize::try_from(self.span.selected())
            .ok()
            .and_then(|i| SPANS.get(i))
            .map_or(0, |s| s.1);
        self.signal_graph.set(signal_graph::Data {
            lines,
            end,
            end_label,
            is_live,
            span: (span > 0).then(|| Duration::from_secs(span)),
            gap: Duration::from_secs(30).max(self.interval.get() * 3),
            offset_db: self.offset_db(),
        });
    }

    fn draw_channels(&self) {
        let band = self.band.get();
        let selected: Vec<_> = self.table.selected().iter().map(|e| e.row.bssid).collect();
        let entries = self.table.entries();
        let in_band: Vec<_> = entries
            .iter()
            .filter(|e| e.row.band() == Some(band))
            .collect();
        let shapes: Vec<_> = in_band
            .iter()
            .filter_map(|e| Shape::new(e, selected.contains(&e.row.bssid)))
            .collect();
        let mut note = match in_band.len() {
            0 => format!("No networks in {band}."),
            1 => "1 network.".to_owned(),
            n => format!("{n} networks."),
        };
        let missing = in_band.len() - shapes.len();
        if missing > 0 {
            note = format!("{note} {missing} without a signal in dBm cannot be shown.");
        }
        if shapes.iter().any(|s| s.is_stale) {
            note = format!("{note} Dashed: not heard lately.");
        }
        if shapes.iter().any(|s| s.is_width_unknown) {
            note = format!("{note} Dashed: width not reported.");
        }
        if self.table.shown() < self.table.len() {
            note = format!("{note} Filters do not apply here.");
        }
        self.channel_note
            .set_text(&format!("{note}{}", self.offset_note()));
        let rows: Vec<Row> = entries.iter().map(|e| e.row.clone()).collect();
        let quietest = self.analyze(&rows, |situation| situation.quietest(band));
        self.quietest
            .set_text(&channel_table::summary(band, &quietest));
        self.channel_graph.set(channel_graph::Data {
            band,
            shapes,
            offset_db: self.offset_db(),
        });
    }

    /// The other views. Only the one that is visible takes much time.
    fn draw_analysis(&self) {
        let rows: Vec<Row> = self.table.entries().into_iter().map(|e| e.row).collect();
        let insights = self.analyze(&rows, |s| s.insights());
        let title = match insights.len() {
            0 => "Insights".to_owned(),
            n => format!("Insights ({n})"),
        };
        if self.insights_page.title().is_none_or(|t| t != title) {
            self.insights_page.set_title(Some(&title));
        }
        match self.views.visible_child_name().as_deref() {
            Some("channel-use") => {
                let band = self.band.get();
                self.analyze(&rows, |situation| {
                    let table = situation.channel_table(band);
                    let quietest = situation.quietest(band);
                    self.channel_table
                        .show(band, &table, &quietest, situation.offset_db);
                });
            }
            Some("insights") => {
                let is_filtered = self.table.shown() < rows.len();
                self.insights.show(insights, rows.len(), is_filtered);
            }
            Some("my-network") => self.draw_my_network(&rows),
            Some("details") => self.draw_details(),
            _ => {}
        }
    }

    fn draw_my_network(&self, rows: &[Row]) {
        let names = self.store.get().own_networks.clone();
        let here: Vec<_> = names
            .iter()
            .filter(|name| rows.iter().any(|r| own_key(r).as_ref() == Some(name)))
            .cloned()
            .collect();
        if names.is_empty() {
            let connected = connected_name(rows);
            self.my_network.show_empty(&Empty::NotMarked { connected });
        } else if here.is_empty() {
            self.my_network.show_empty(&Empty::NotFound);
        } else {
            let report = self.analyze(rows, |s| s.check_own());
            self.my_network.show(&here, &report);
        }
    }

    /// Runs a part of the analysis on what is known now.
    fn analyze<T>(&self, rows: &[Row], run: impl FnOnce(&Situation) -> T) -> T {
        let rules = self.channel_rules();
        // Copied, because `run` may draw, and nothing must stay borrowed then.
        let thresholds = self.store.get().thresholds.clone();
        let measured = self.measured.borrow().clone();
        run(&Situation {
            rows,
            measured: &measured,
            rules: rules.as_deref(),
            is_scanned: self.is_scanned.get(),
            thresholds: &thresholds,
            offset_db: self.offset_db(),
        })
    }

    /// `None` if they are not known: a file does not tell where it is from.
    fn channel_rules(&self) -> Option<Vec<ChannelRule>> {
        match self.origin()? {
            Origin::Adapter(name) => {
                let adapters = self.adapters.borrow();
                let adapter = adapters.iter().find(|a| a.interface.name == name)?;
                Some(adapter.channels.clone()).filter(|rules| !rules.is_empty())
            }
            Origin::Mock(_) => Some(MockSource::channel_rules()),
            Origin::File(_) => None,
        }
    }

    /// Both views about channels show the same band.
    fn show_band(&self) {
        let position = BANDS.iter().position(|b| *b == self.band.get());
        for buttons in &self.band_buttons {
            if let Some(button) = position.and_then(|p| buttons.get(p)) {
                button.set_active(true);
            }
        }
    }

    // Own networks and limits

    fn show_analysis_settings(self: &Rc<Self>, start_with_networks: bool) {
        let mut rows: Vec<Row> = self.table.entries().into_iter().map(|e| e.row).collect();
        rows.sort_by(|a, b| Field::Signal.compare(b, a));
        let connected = connected_name(&rows);
        let mut heard: Vec<Heard> = Vec::new();
        for name in rows.iter().filter_map(own_key) {
            if heard.iter().all(|h| h.name != name) {
                let is_connected = connected.as_ref() == Some(&name);
                heard.push(Heard { name, is_connected });
            }
        }
        let changed = self.weakly(|w| w.analysis_changed());
        analysis_settings::show_dialog(
            &self.window,
            &self.store,
            heard,
            start_with_networks,
            changed,
        );
    }

    fn mark_connected(&self) {
        let rows: Vec<Row> = self.table.entries().into_iter().map(|e| e.row).collect();
        let Some(name) = connected_name(&rows) else {
            return;
        };
        self.store.change(|s| {
            if !s.own_networks.contains(&name) {
                s.own_networks.push(name.clone());
            }
        });
        self.analysis_changed();
    }

    /// Other limits, or other own networks.
    fn analysis_changed(&self) {
        self.table.set_own_networks(&self.store.get().own_networks);
        self.show_state();
        self.draw_channels();
        self.draw_analysis();
    }

    fn draw_details(&self) {
        let selected = self.table.selected().into_iter().next();
        let network = selected.and_then(|entry| {
            let active = self.active.borrow();
            let list = active.as_ref()?.session.list.lock();
            let network = list.get(entry.row.bssid)?;
            Some((entry.row, network.elements.clone()))
        });
        self.details
            .show(network.as_ref().map(|(row, elements)| details::Content {
                name: row.name(),
                place: format!("{} · {}", row.bssid, row.place()),
                sender: row.bssid,
                elements,
            }));
    }

    // Dialogs

    fn choose_file(self: &Rc<Self>) {
        let captures = gtk::FileFilter::new();
        captures.set_name(Some("Capture Files"));
        for suffix in ["pcap", "pcapng", "cap"] {
            captures.add_suffix(suffix);
        }
        let all = gtk::FileFilter::new();
        all.set_name(Some("All Files"));
        all.add_pattern("*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.extend_from_slice(&[captures, all]);
        let dialog = gtk::FileDialog::builder()
            .title("Open Capture File")
            .filters(&filters)
            .build();
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Some(this) = weak.upgrade() else { return };
            match result.map(|file| file.path()) {
                Ok(Some(path)) => this.start(Origin::File(path)),
                Ok(None) => this.toast("Only files on this computer can be opened."),
                Err(error) => this.report_dialog_error(&error),
            }
        });
    }

    fn show_adapter(self: &Rc<Self>) {
        let name = match self.origin() {
            Some(Origin::Adapter(name)) => Some(name),
            _ => self.last_adapter.borrow().clone(),
        };
        let adapters = self.adapters.borrow();
        let adapter = adapters
            .iter()
            .find(|a| Some(&a.interface.name) == name.as_ref())
            .or(adapters.first());
        let Some(adapter) = adapter else {
            let dialog = adw::AlertDialog::new(
                Some("No Wi-Fi Adapter"),
                Some("There is no adapter to show at the moment."),
            );
            dialog.add_response("close", "Close");
            dialog.present(Some(&self.window));
            return;
        };
        let is_scanning = matches!(self.origin(), Some(Origin::Adapter(_)));
        let changed = self.weakly(|w| {
            w.apply_antenna();
            w.draw_signal();
            w.draw_channels();
            w.draw_analysis();
        });
        antenna::show_dialog(
            &self.window,
            adapter,
            self.reports.get().filter(|_| is_scanning),
            &self.store,
            changed,
        );
    }

    fn show_about(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Wavewalk")
            .application_icon(crate::APP_ID)
            .developer_name("Alex Bläuer")
            .copyright("© 2026 Alex Bläuer")
            .version(env!("CARGO_PKG_VERSION"))
            .comments("See the Wi-Fi around you")
            .website(env!("CARGO_PKG_REPOSITORY"))
            .issue_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"))
            .license_type(gtk::License::Gpl30)
            .build();
        about.add_legal_section(
            "Vendor Names",
            None,
            gtk::License::Custom,
            Some(
                "From the public list of the IEEE Registration Authority. \
                 IEEE claims no copyright in it and does not restrict its distribution.",
            ),
        );
        about.add_legal_section(
            "Rust Libraries",
            None,
            gtk::License::Custom,
            Some(
                "Wavewalk contains libraries under the MIT, Apache 2.0 and similar licenses. \
                 The package lists them with their licenses in \
                 /usr/share/doc/wavewalk/third-party.txt.gz.",
            ),
        );
        about.present(Some(&self.window));
    }
}

/// The name of the network that this computer uses.
fn connected_name(rows: &[Row]) -> Option<String> {
    rows.iter().filter(|r| r.associated).find_map(own_key)
}

const ASCENDING: &str = "ascending";
const DESCENDING: &str = "descending";

fn sort_order(name: &str) -> gtk::SortType {
    if name == DESCENDING {
        gtk::SortType::Descending
    } else {
        gtk::SortType::Ascending
    }
}

/// One button per band.
fn band_picker() -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let widget = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes(["linked"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    widget.update_property(&[gtk::accessible::Property::Label("Band")]);
    let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
    for band in BANDS {
        let button = gtk::ToggleButton::with_label(&band.to_string());
        button.set_group(buttons.first());
        widget.append(&button);
        buttons.push(button);
    }
    (widget, buttons)
}

/// A file that is ready to be written.
struct Export {
    /// For the message.
    what: String,
    create: Box<dyn FnOnce() -> csv::Result<Vec<u8>> + Send>,
}

const CSS: &str = "
.swatch { border-radius: 3px; }
.rule-tag { border-radius: 6px; padding: 1px 6px; }
.own-network { font-weight: bold; }
.insight { padding: 12px; }
.cards { background: none; }
.cards > child { padding: 6px; background: none; }
.filter-button { font-weight: normal; padding: 4px 10px; }
";

/// The interval from the settings, if it is one that can be chosen.
fn stored_interval(store: &Store) -> i32 {
    let stored = store.get().scan_interval;
    stored
        .filter(|s| INTERVALS.contains(s))
        .unwrap_or(DEFAULT_INTERVAL)
}

fn seconds(value: i32) -> Duration {
    Duration::from_secs(u64::try_from(value).unwrap_or(1).max(1))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let file = gio::Menu::new();
    file.append(Some("_Open Capture File…"), Some("win.open"));
    let export = gio::Menu::new();
    for (label, columns) in [
        ("Table, _Visible Columns…", "shown"),
        ("Table, _All Columns…", "all"),
    ] {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some("win.export-table"), Some(&columns.to_variant()));
        export.append_item(&item);
    }
    export.append(
        Some("_Signal History of Selected Networks…"),
        Some("win.export-history"),
    );
    file.append_submenu(Some("_Export as CSV"), &export);
    menu.append_section(None, &file);
    let scan = gio::Menu::new();
    let intervals = gio::Menu::new();
    for seconds in INTERVALS {
        let item = gio::MenuItem::new(Some(&format!("Every {seconds} Seconds")), None);
        item.set_action_and_target_value(Some("win.interval"), Some(&seconds.to_variant()));
        intervals.append_item(&item);
    }
    scan.append_submenu(Some("Scan _Interval"), &intervals);
    scan.append(Some("_Adapter and Antenna"), Some("win.adapter"));
    scan.append(Some("_Coloring Rules"), Some("win.rules"));
    scan.append(Some("Anal_ysis Settings"), Some("win.analysis"));
    menu.append_section(None, &scan);
    let help = gio::Menu::new();
    help.append(Some("_Keyboard Shortcuts"), Some("win.show-help-overlay"));
    help.append(Some("A_bout Wavewalk"), Some("win.about"));
    menu.append_section(None, &help);
    menu
}

/// The menu stays and only its lists change: GTK keeps the pages of submenus
/// that are removed.
fn columns_menu(layouts: &gio::Menu, sort_columns: &gio::Menu) -> gio::Menu {
    let orders = gio::Menu::new();
    for (label, order) in [("_Ascending", ASCENDING), ("_Descending", DESCENDING)] {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some("win.sort-order"), Some(&order.to_variant()));
        orders.append_item(&item);
    }
    let sort = gio::Menu::new();
    sort.append_section(None, sort_columns);
    sort.append_section(None, &orders);
    let edit = gio::Menu::new();
    edit.append_submenu(Some("_Sort by"), &sort);
    edit.append(Some("_Edit Columns…"), Some("win.columns"));
    let menu = gio::Menu::new();
    menu.append_section(Some("Layout"), layouts);
    menu.append_section(None, &edit);
    menu
}

/// Opens with Ctrl+?, which GTK sets up.
fn shortcuts() -> Option<gtk::ShortcutsWindow> {
    gtk::Builder::from_string(include_str!("shortcuts.ui")).object("shortcuts")
}

fn loading_page() -> gtk::Box {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    page.append(
        &gtk::Spinner::builder()
            .spinning(true)
            .width_request(32)
            .height_request(32)
            .build(),
    );
    page.append(&gtk::Label::new(Some("Looking for networks…")));
    page
}

fn note() -> gtk::Label {
    gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["dim-label"])
        .build()
}

/// A view of the lower part: a line with title and controls, and the graph.
fn view_page(
    title: &str,
    controls: &[&gtk::Widget],
    note: &gtk::Label,
    end: Option<&gtk::Widget>,
    graph: &gtk::DrawingArea,
) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(
        &gtk::Label::builder()
            .label(title)
            .css_classes(["heading"])
            .build(),
    );
    for control in controls {
        line.append(*control);
    }
    line.append(note);
    if let Some(end) = end {
        line.append(end);
    }
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    page.append(&line);
    page.append(graph);
    page
}
