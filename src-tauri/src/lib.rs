//! Pilotlight's backend: the Tauri commands, service control and the operations behind each page.

pub mod actions;
pub mod agent;
#[cfg(test)]
mod api_check;
pub mod bindings;
pub mod commands;
pub mod compat;
pub mod config;
pub mod env;
pub mod error;
pub mod install;
pub mod logs;
pub mod monitor;
pub mod nuke;
pub mod ops;
pub mod php;
pub mod ports;
pub mod schedule;
pub mod scripts;
pub mod seed;
pub mod services;
pub mod sites;
pub mod state;
pub mod themes;
pub mod tray;
pub mod types;
pub mod updater;
pub mod util;
pub mod winsvc;

use tauri::window::Color;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::{AppPaths, Prefs};
use crate::state::AppState;

/// Applies a theme's light/dark title bar and background to a window.
pub fn apply_window_theme(window: &tauri::WebviewWindow, paths: &AppPaths, prefs: &Prefs) {
    let (light, (r, g, b)) = themes::look(&paths.themes, &prefs.theme);
    let _ = window.set_theme(Some(if light {
        tauri::Theme::Light
    } else {
        tauri::Theme::Dark
    }));
    let _ = window.set_background_color(Some(Color(r, g, b, 0xff)));
}

static QUITTING: AtomicBool = AtomicBool::new(false);

/// Quits Pilotlight (tray Quit, or the close button when `closeToTray` is off): hides the window,
/// stops everything Pilotlight started and, with `killStackOnQuit`, kills orphan stack processes too
/// (Nuke without the PATH edit). Runs off the UI thread; repeated calls are ignored.
pub fn quit_app(app: &tauri::AppHandle) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("pilotlight-quit".into())
        .spawn(move || {
            prepare_exit(&app.state::<AppState>());
            app.exit(0);
        });
}

/// What quitting does before the process ends, also run before an update's installer takes over:
/// stops schedules and shares, then stops the services the way the quit preferences say.
pub(crate) fn prepare_exit(state: &AppState) {
    agent::server::stop(&state.paths.home);
    state.scheduler.shut_down(&schedule::dir(state));
    ops::share::stop_all(state);
    let prefs = state.cfg().prefs;
    // with keepServicesOnExit the jobs no longer kill on close: services outlive Pilotlight and the
    // next Pilotlight adopts them, so there is nothing to stop here
    if !prefs.keep_services_on_exit {
        if prefs.kill_stack_on_quit {
            if let Err(e) = ops::nuke::run(state, false) {
                log::error!("kill stack on quit: {e}");
            }
        } else {
            let listeners = crate::ports::listeners();
            state
                .supervisor
                .stop_everything(&state.resolved(), &|p| listeners.get(&p).copied());
        }
    }
}

/// The first time the window hides to the tray, says so in a Windows notification. Recorded in
/// pilotlight.json only once the notification was handed to Windows, so a failure retries next time.
fn tray_hint_once(app: &tauri::AppHandle) {
    use tauri_plugin_notification::NotificationExt;
    let state = app.state::<AppState>();
    if state.cfg().prefs.tray_hint_shown {
        return;
    }
    let shown = app
        .notification()
        .builder()
        .title("Pilotlight is still running")
        .body("Pilotlight is still running in the tray. Change this in Settings.")
        .show();
    if let Err(e) = shown {
        log::warn!("cannot show the tray hint: {e}");
        return;
    }
    let mut cfg = state.cfg_mut();
    cfg.prefs.tray_hint_shown = true;
    if let Err(e) = config::save(&state.paths, &cfg) {
        log::error!("cannot save pilotlight.json: {e}");
    }
}

/// Keeps the login entry pointing at this exe (a portable Pilotlight may have moved) and, when asked,
/// starts every enabled service in the background.
fn startup_tasks(app: &tauri::AppHandle) {
    let prefs = app.state::<AppState>().cfg().prefs;
    app.state::<AppState>()
        .supervisor
        .set_kill_on_close(!prefs.keep_services_on_exit);
    if prefs.launch_at_login {
        let state = app.state::<AppState>();
        if let Ok(exe) = std::env::current_exe() {
            if let Err(e) = util::autostart::set(true, &exe, &state.paths.backups) {
                log::warn!("cannot refresh the login entry: {e}");
            }
        }
    }
    if !prefs.start_on_launch {
        // take back services an earlier Pilotlight left running, so they can be stopped from here
        let handle = app.clone();
        let _ = std::thread::Builder::new()
            .name("pilotlight-adopt".into())
            .spawn(move || {
                let state = handle.state::<AppState>();
                let Ok(_op) = state.try_op() else { return };
                if !ops::lifecycle::adopt_running(&state).is_empty() {
                    tray::refresh(&handle);
                }
            });
    }
    // the CA bundle, monthly; a minute in so startup's own work comes first. Not in the e2e
    // sandbox, whose homes are fresh copies (every run would be "due").
    if !util::sandbox::active() {
        let handle = app.clone();
        let _ = std::thread::Builder::new()
            .name("pilotlight-cacert".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(60));
                match install::check_cacert(
                    &handle.state::<AppState>(),
                    install::CacertCheck::IfDue,
                ) {
                    Ok(st) if st.backup.is_some() => {
                        let _ = handle.emit("setup://cacert", st);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("CA bundle check failed: {e}"),
                }
            });
    }
    if prefs.start_on_launch {
        let handle = app.clone();
        let _ = std::thread::Builder::new()
            .name("pilotlight-autostart".into())
            .spawn(move || {
                let state = handle.state::<AppState>();
                if !config::validate_root(&state.root()) {
                    return;
                }
                let Ok(_op) = state.try_op() else { return };
                ops::lifecycle::adopt_running(&state);
                let report = ops::lifecycle::start_all(&state);
                let failed: Vec<String> = report
                    .results
                    .iter()
                    .filter(|r| !r.ok)
                    .map(|r| r.name.clone())
                    .collect();
                if !failed.is_empty() {
                    use tauri_plugin_notification::NotificationExt;
                    let _ = handle
                        .notification()
                        .builder()
                        .title("Pilotlight could not start everything")
                        .body(format!(
                            "Not started: {}. Open Pilotlight for details.",
                            failed.join(", ")
                        ))
                        .show();
                }
                tray::refresh(&handle);
            });
    }
}

/// Started with `--tray` (Windows login entry): the window stays hidden until opened from the tray.
static START_HIDDEN: AtomicBool = AtomicBool::new(false);
/// The window has been shown once (by the frontend's ready signal or the fallback timer).
static REVEALED: AtomicBool = AtomicBool::new(false);

/// Shows the main window the first time, unless Pilotlight started hidden in the tray. The window is
/// created hidden so it never paints the wrong theme before the frontend has applied it.
pub fn reveal_main(app: &tauri::AppHandle) {
    if START_HIDDEN.load(Ordering::SeqCst) || REVEALED.swap(true, Ordering::SeqCst) {
        return;
    }
    tray::show_main(app);
}

pub fn run() {
    let mut builder = tauri::Builder::default();
    // must be first: a second pilotlight.exe hands over to this one (which shows its window) and exits.
    // A sandboxed Pilotlight (the e2e harness) runs next to the user's own copy instead.
    if !util::sandbox::active() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            REVEALED.store(true, Ordering::SeqCst);
            tray::show_main(app);
        }));
    }
    builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let paths = AppPaths::resolve();
            util::applog::init(&paths.home);
            log::info!(
                "Pilotlight {} started{}",
                app.package_info().version,
                if util::sandbox::active() {
                    " (sandbox)"
                } else {
                    ""
                }
            );
            // a sandboxed first run must not pick up the machine's real Laragon
            let first_run = if util::sandbox::active() {
                paths.home.join("no-stack")
            } else {
                PathBuf::from(config::FIRST_RUN_ROOT)
            };
            let cfg = config::load_or_quarantine(&paths.config_file, &first_run);
            if let Err(e) = seed::seed_defaults(&paths) {
                log::error!("cannot seed defaults: {e}");
            }
            let webview_dir = paths.webview.clone();
            let (light, (r, g, b)) = themes::look(&paths.themes, &cfg.prefs.theme);
            let state = AppState::new(paths, cfg);
            let handle = app.handle().clone();
            state.supervisor.set_on_change(move |statuses| {
                let _ = handle.emit("services://changed", statuses);
                tray::services_changed(&handle);
            });
            app.manage(state);

            // started by the Windows login entry: stay in the tray until the user opens the window
            START_HIDDEN.store(
                std::env::args().any(|a| a == util::autostart::TRAY_ARG),
                Ordering::SeqCst,
            );
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title(if util::sandbox::active() {
                    "Pilotlight (sandbox)"
                } else {
                    "Pilotlight"
                })
                .visible(false)
                .inner_size(1240.0, 800.0)
                .min_inner_size(960.0, 600.0)
                .theme(Some(if light {
                    tauri::Theme::Light
                } else {
                    tauri::Theme::Dark
                }))
                .background_color(Color(r, g, b, 0xff))
                .center()
                .data_directory(webview_dir)
                .build()?;
            // the close button hides to the tray, or quits when `closeToTray` is off
            let w = window.clone();
            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if handle.state::<AppState>().cfg().prefs.close_to_tray {
                        let _ = w.hide();
                        tray_hint_once(&handle);
                    } else {
                        quit_app(&handle);
                    }
                }
            });

            tray::init(app.handle())?;
            ops::monitor_loop::spawn(app.handle().clone());
            ops::site_watch::spawn(app.handle().clone());
            schedule::runner::spawn(app.handle().clone());
            startup_tasks(app.handle());
            if let Err(e) = agent::server::sync(app.handle()) {
                log::error!("cannot start agent access: {e}");
            }
            // fallback if the frontend never says it is ready (a script error must not leave Pilotlight invisible)
            let handle = app.handle().clone();
            let _ = std::thread::Builder::new()
                .name("pilotlight-reveal".into())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                    reveal_main(&handle);
                });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::frontend_ready,
            commands::set_root,
            commands::setup_state,
            commands::create_root,
            commands::list_available,
            commands::check_updates,
            commands::update_tool,
            commands::check_cacert,
            commands::delete_tool_version,
            commands::certificates_state,
            commands::add_certificate_text,
            commands::add_certificate_file,
            commands::remove_certificate,
            commands::add_site_ca_to_bundle,
            commands::install_tool,
            commands::cancel_install,
            commands::pick_zip,
            commands::install_from_zip,
            commands::add_tool_to_path,
            commands::set_node_version,
            commands::set_prefs,
            commands::reset_mysql_root_password,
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
            commands::apache_use_fcgid,
            commands::php_ini_info,
            commands::create_php_ini,
            commands::set_php_extension,
            commands::apache_include_status,
            commands::ensure_apache_include,
            commands::preview_nuke,
            commands::nuke,
            commands::read_log,
            commands::app_log_sources,
            commands::list_scripts,
            commands::run_script,
            commands::open_path,
            commands::open_project_page,
            commands::open_doc_link,
            updater::check_update,
            updater::install_update,
            commands::stop_os_service,
            commands::list_sites,
            commands::apply_sites,
            commands::open_site,
            commands::set_site_php,
            commands::set_sites_https,
            commands::set_web_server,
            commands::php_pool_state,
            commands::set_php_pool,
            commands::list_configs,
            commands::read_config,
            commands::save_config,
            commands::apache_modules,
            commands::set_apache_module,
            commands::list_backups,
            commands::diff_backup,
            commands::restore_backup,
            commands::untrust_pilotlight_ca,
            commands::run_doctor,
            commands::mail_state,
            commands::mail_unread,
            commands::fix_php_mail,
            commands::fix_site_mail,
            commands::list_databases,
            commands::create_database,
            commands::create_site_database,
            commands::drop_database,
            commands::backup_database,
            commands::restore_database_backup,
            commands::delete_database_backup,
            commands::enable_database_backups,
            commands::list_shares,
            commands::share_checks,
            commands::enable_service,
            commands::list_themes,
            commands::import_theme,
            commands::copy_theme,
            commands::site_redis,
            commands::fix_site_redis,
            commands::list_profiles,
            commands::save_profile,
            commands::rename_profile,
            commands::delete_profile,
            commands::apply_profile,
            commands::start_share,
            commands::stop_share,
            commands::fix_share_trust_proxies,
            commands::qr_svg,
            commands::start_database_server,
            commands::open_heidisql,
            commands::open_adminer,
            commands::open_dbeaver,
            commands::new_site_preflight,
            commands::check_site_name,
            commands::create_site,
            commands::cancel_new_site,
            commands::list_actions,
            commands::action_offers,
            commands::site_action_offers,
            commands::save_action,
            commands::delete_action,
            commands::set_action_hidden,
            commands::action_to_toml,
            commands::action_from_toml,
            commands::validate_action,
            commands::run_action,
            commands::cancel_action,
            commands::run_artisan,
            commands::fix_app_url,
            commands::add_site_proc,
            commands::remove_site_proc,
            commands::set_site_proc_start_all,
            commands::set_site_proc_restart_on,
            commands::open_terminal,
            commands::list_schedules,
            commands::preview_schedule_when,
            commands::save_schedule,
            commands::delete_schedule,
            commands::set_schedule_paused,
            commands::run_schedule_now,
            commands::cancel_schedule_run,
            commands::schedule_history,
            commands::schedule_presets,
            commands::import_cronical,
            commands::stop_cronical,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Pilotlight");
}
