// SPDX-License-Identifier: GPL-3.0-or-later

//! Wavewalk, a Wi-Fi scanner for GNOME.

mod analysis_settings;
mod antenna;
mod cards;
mod channel_graph;
mod channel_table;
mod columns;
mod details;
mod draw;
mod filter_editor;
mod insights;
mod my_network;
mod palette;
mod plot;
mod row;
mod rules;
mod settings;
mod sidebar;
mod signal_graph;
mod table;
mod window;
mod worker;

use std::{cell::Cell, ops::ControlFlow, rc::Rc};

use adw::prelude::*;
use gtk::{gio, glib};

/// Below the configuration folder of the user.
const SETTINGS_FILE: &str = "wavewalk/settings.toml";
/// Not final. The owner decides in milestone 7.
const APP_ID: &str = "io.github.OWNER.Wavewalk";
const MOCK_OPTION: &str = "mock";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.set_option_context_parameter_string(Some("[CAPTURE FILE]"));
    app.add_main_option(
        MOCK_OPTION,
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::Int,
        "Show this many invented networks instead of scanning",
        Some("COUNT"),
    );
    let mock = Rc::new(Cell::new(None));
    app.connect_handle_local_options({
        let mock = mock.clone();
        move |_, options| {
            if let Ok(Some(count)) = options.lookup::<i32>(MOCK_OPTION) {
                mock.set(u32::try_from(count).ok());
            }
            ControlFlow::Continue(())
        }
    });
    app.connect_startup(|app| {
        app.set_accels_for_action("window.close", &["<Control>w"]);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        app.set_accels_for_action("win.open", &["<Control>o"]);
        app.set_accels_for_action("win.search", &["<Control>f"]);
        app.set_accels_for_action("win.toggle-scan", &["<Control>space"]);
        app.set_accels_for_action("win.toggle-sidebar", &["F9"]);
        app.set_accels_for_action("win.new-filter", &["<Control>n"]);
        app.set_accels_for_action("win.export-table::shown", &["<Control>e"]);
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &adw::Application, _, _| app.quit())
            .build();
        app.add_action_entries([quit]);
    });
    // The windows share one.
    let path = glib::user_config_dir().join(SETTINGS_FILE);
    let store = Rc::new(settings::Store::open(path));
    app.connect_activate({
        let (mock, store) = (mock.clone(), store.clone());
        move |app| window::Window::open(app, &store, mock.get(), None)
    });
    app.connect_open(move |app, files, _| {
        // One window shows one file.
        for file in files {
            window::Window::open(app, &store, mock.get(), file.path());
        }
    });
    app.run()
}
