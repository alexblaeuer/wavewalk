// SPDX-License-Identifier: GPL-3.0-or-later

//! The main window: puts the parts together and follows the workers.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, SystemTime},
};

use adw::prelude::*;
use gtk::{gio, glib};
use wavewalk_ie::Band;
use wavewalk_source::{Adapter, MockSource, Nl80211Source, SourceError};

use crate::{
    antenna::{self, AntennaStore, Reports, adapter_label},
    channel_graph::{self, ChannelGraph, Shape},
    palette, row,
    row::{Clock, Column, Context},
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
    sidebar: gtk::ListBox,
    split: adw::OverlaySplitView,
    origin_banner: adw::Banner,
    problem_banner: adw::Banner,
    antenna_label: gtk::Label,
    pages: gtk::Stack,
    status: adw::StatusPage,
    table: Table,
    signal_note: gtk::Label,
    signal_graph: SignalGraph,
    span: gtk::DropDown,
    channel_note: gtk::Label,
    channel_graph: ChannelGraph,
    band_buttons: Vec<gtk::ToggleButton>,

    active: RefCell<Option<Active>>,
    /// The adapter to go back to after a file.
    last_adapter: RefCell<Option<String>>,
    adapters: RefCell<Vec<Adapter>>,
    antennas: AntennaStore,
    is_running: Cell<bool>,
    interval: Cell<Duration>,
    /// Time of the latest data.
    updated_at: Cell<Option<SystemTime>>,
    reports: Cell<Option<Reports>>,
    skipped: Cell<usize>,
    is_loading: Cell<bool>,
    /// The program changes the picker, not the user.
    is_filling_picker: Cell<bool>,
    band: Cell<Band>,
    /// The selection in the last call, to notice when the user changes it.
    main_selection: Cell<Option<wavewalk_core::Bssid>>,
}

impl Window {
    /// Opens a window that scans, or shows a file or invented networks.
    pub fn open(app: &adw::Application, mock: Option<u32>, file: Option<PathBuf>) {
        let this = Self::build(app);
        this.connect();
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

    fn build(app: &adw::Application) -> Rc<Self> {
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
            .placeholder_text("Name, BSSID or vendor")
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
        let status = adw::StatusPage::new();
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
        let buttons = gtk::Box::builder().css_classes(["linked"]).build();
        let mut band_buttons: Vec<gtk::ToggleButton> = Vec::new();
        for band in BANDS {
            let button = gtk::ToggleButton::with_label(&band.to_string());
            button.set_group(band_buttons.first());
            buttons.append(&button);
            band_buttons.push(button);
        }
        let channel_page = view_page(
            "Channels",
            &[buttons.upcast_ref()],
            &channel_note,
            None,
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

        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&pages)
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

        let sidebar = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["navigation-sidebar"])
            .build();
        let split = adw::OverlaySplitView::builder()
            .sidebar(&gtk::ScrolledWindow::builder().child(&sidebar).build())
            .content(&content)
            .min_sidebar_width(160.0)
            .max_sidebar_width(180.0)
            .build();
        toggle_sidebar
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        let toolbar = adw::ToolbarView::builder().content(&split).build();
        toolbar.add_top_bar(&header);
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Wavewalk")
            .default_width(1440)
            .default_height(820)
            .width_request(680)
            .height_request(480)
            .content(&toolbar)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            900.0,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&search, "width-chars", Some(&8i32.to_value()));
        window.add_breakpoint(narrow);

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
            table,
            signal_note,
            signal_graph,
            span,
            channel_note,
            channel_graph,
            band_buttons,
            active: RefCell::default(),
            last_adapter: RefCell::default(),
            adapters: RefCell::default(),
            antennas: AntennaStore::default(),
            is_running: Cell::new(true),
            interval: Cell::new(seconds(DEFAULT_INTERVAL)),
            updated_at: Cell::new(None),
            reports: Cell::new(None),
            skipped: Cell::new(0),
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
            &DEFAULT_INTERVAL.to_variant(),
        );
        let weak = Rc::downgrade(self);
        interval.connect_activate(move |action, value| {
            let chosen = value.and_then(|v| v.get::<i32>());
            if let (Some(this), Some(chosen)) = (weak.upgrade(), chosen) {
                action.set_state(&chosen.to_variant());
                this.interval.set(seconds(chosen));
                if let Some(active) = &*this.active.borrow() {
                    active.session.set_interval(seconds(chosen));
                }
            }
        });
        self.window.add_action(&interval);

        let search = self.weakly(|w| {
            w.table.search(&w.search.text());
            w.show_state();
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
        for (button, band) in self.band_buttons.iter().zip(BANDS) {
            let choose = self.weakly(move |w| {
                w.band.set(band);
                w.draw_channels();
            });
            button.connect_toggled(move |button| {
                if button.is_active() {
                    choose();
                }
            });
        }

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
            provider.load_from_string(&format!("{css}\n.swatch {{ border-radius: 3px; }}"));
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
        let is_live = !matches!(self.origin(), Some(Origin::File(_)));
        self.fill_picker(&labels, is_there.filter(|_| is_live));
        self.adapters.replace(adapters);

        if !is_live {
            return;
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
        self.apply_antenna();
        self.table.set_clock(self.clock());
        self.show_state();
        self.draw_signal();
        self.draw_channels();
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
        self.table.update(update.rows, update.removed);
        if is_first || self.main_selection.get().is_none() {
            self.table.select_first();
        }
        self.table.set_clock(self.clock());
        self.show_state();
        self.draw_signal();
        self.draw_channels();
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
        let shown = usize::try_from(self.table.visible()).unwrap_or(0);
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

        let page = if count == 0 && self.is_loading.get() {
            "loading"
        } else if shown == 0 {
            let (icon, title, description) = if count > 0 {
                (
                    "edit-find-symbolic",
                    "No Results",
                    "No network matches the search.",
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
        self.fill_sidebar();
    }

    /// An overview. The quick filters of milestone 5 will take its place.
    fn fill_sidebar(&self) {
        let entries = self.table.entries();
        let in_band = |band| entries.iter().filter(|e| e.row.band() == band).count();
        let mut lines = vec![("All Networks".to_owned(), entries.len())];
        lines.extend(BANDS.map(|band| (band.to_string(), in_band(Some(band)))));
        let unknown = in_band(None);
        if unknown > 0 {
            lines.push(("Unknown band".into(), unknown));
        }
        let known = self.sidebar.observe_children().n_items();
        if usize::try_from(known).is_ok_and(|n| n > lines.len()) {
            self.sidebar.remove_all();
        }
        for (index, (name, count)) in lines.iter().enumerate() {
            let row = i32::try_from(index)
                .ok()
                .and_then(|i| self.sidebar.row_at_index(i));
            let content = match row.and_then(|r| r.child()) {
                Some(content) => content,
                None => {
                    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    let name = gtk::Label::builder().xalign(0.0).hexpand(true).build();
                    let count = gtk::Label::builder()
                        .css_classes(["dim-label", "numeric"])
                        .build();
                    content.append(&name);
                    content.append(&count);
                    let row = gtk::ListBoxRow::builder()
                        .child(&content)
                        .activatable(false)
                        .build();
                    self.sidebar.append(&row);
                    content.upcast()
                }
            };
            for (label, text) in [
                (content.first_child(), name.clone()),
                (content.last_child(), count.to_string()),
            ] {
                if let Some(label) = label.and_downcast::<gtk::Label>() {
                    label.set_text(&text);
                }
            }
        }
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
                .antennas
                .borrow()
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
        let antennas = self.antennas.borrow();
        let profile = match self.origin() {
            Some(Origin::Adapter(name)) => antennas.get(&name).and_then(|a| a.active()),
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
            && let Some(button) = self.band_buttons.get(position)
        {
            // Draws the channels if this is another band.
            button.set_active(true);
        }
        self.draw_signal();
        self.draw_channels();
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
                others.sort_by(|a, b| Column::Signal.compare(&b.0.row, &a.0.row));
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
        self.channel_note
            .set_text(&format!("{note}{}", self.offset_note()));
        self.channel_graph.set(channel_graph::Data {
            band,
            shapes,
            offset_db: self.offset_db(),
        });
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
            // An error means that nothing was chosen.
            if let (Some(this), Some(path)) = (weak.upgrade(), result.ok().and_then(|f| f.path())) {
                this.start(Origin::File(path));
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
        });
        antenna::show_dialog(
            &self.window,
            adapter,
            self.reports.get().filter(|_| is_scanning),
            &self.antennas,
            changed,
        );
    }

    fn show_about(&self) {
        adw::AboutDialog::builder()
            .application_name("Wavewalk")
            .version(env!("CARGO_PKG_VERSION"))
            .comments("See the Wi-Fi around you")
            .license_type(gtk::License::Gpl30)
            .build()
            .present(Some(&self.window));
    }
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
    menu.append_section(None, &scan);
    let help = gio::Menu::new();
    help.append(Some("A_bout Wavewalk"), Some("win.about"));
    menu.append_section(None, &help);
    menu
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
