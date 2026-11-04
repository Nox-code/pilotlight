//! Kiln backend (see docs/plan.md).

pub mod commands;
pub mod compat;
pub mod config;
pub mod env;
pub mod error;
pub mod logs;
pub mod monitor;
pub mod nuke;
pub mod ops;
pub mod php;
pub mod ports;
pub mod scripts;
pub mod seed;
pub mod services;
pub mod state;
pub mod tray;
pub mod types;
pub mod util;
pub mod winsvc;

use tauri::window::Color;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use std::path::Path;

use crate::config::AppPaths;
use crate::state::AppState;

/// Background colour token `soot` (#131110), matches src/app.css and index.html.
const BG: Color = Color(0x13, 0x11, 0x10, 0xff);

pub fn run() {
    // a second instance would fight the first over ports, jobs and kiln.json: leave quietly
    let Ok(_single_instance) = util::win::SingleInstance::acquire("Local\\dev.kiln.manager") else {
        return;
    };
    tauri::Builder::default()
        .setup(|app| {
            let paths = AppPaths::resolve();
            let cfg = config::load_or_quarantine(&paths.config_file, Path::new(config::FIRST_RUN_ROOT));
            if let Err(e) = seed::seed_defaults(&paths) {
                eprintln!("kiln: cannot seed defaults: {e}");
            }
            let webview_dir = paths.webview.clone();
            let state = AppState::new(paths, cfg);
            let handle = app.handle().clone();
            state.supervisor.set_on_change(move |statuses| {
                let _ = handle.emit("services://changed", statuses);
            });
            app.manage(state);

            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Kiln")
                .inner_size(1240.0, 800.0)
                .min_inner_size(960.0, 600.0)
                .theme(Some(tauri::Theme::Dark))
                .background_color(BG)
                .center()
                .data_directory(webview_dir)
                .build()?;
            // the close button hides to the tray; Quit lives in the tray menu
            let w = window.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = w.hide();
                }
            });

            tray::init(app.handle())?;
            ops::monitor_loop::spawn(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::set_root,
            commands::list_services,
            commands::get_statuses,
            commands::start_service,
            commands::stop_service,
            commands::restart_service,
            commands::start_all,
            commands::stop_all,
            commands::restart_all,
            commands::set_service_version,
            commands::list_php_versions,
            commands::switch_php,
            commands::apache_include_status,
            commands::ensure_apache_include,
            commands::preview_nuke,
            commands::nuke,
            commands::read_log,
            commands::list_scripts,
            commands::run_script,
            commands::open_path,
            commands::stop_os_service,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Kiln");
}
