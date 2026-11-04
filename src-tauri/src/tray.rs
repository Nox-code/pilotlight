//! Tray icon and menu: Open Kiln, Start all, Stop all, Switch PHP submenu (check items,
//! rebuilt after every switch), Quit (graceful stop of everything, then exit).

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::ops::lifecycle;
use crate::php;
use crate::state::AppState;

const TRAY_ID: &str = "main";
const PHP_PREFIX: &str = "php:";

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let selected = state.cfg().versions.get("php").cloned();
    let versions = php::discover::discover(&state.root());

    let php_menu = Submenu::with_id(app, "php-menu", "Switch PHP", true)?;
    if versions.is_empty() {
        php_menu.append(&MenuItem::with_id(app, "php-none", "No PHP versions found", false, None::<&str>)?)?;
    }
    for v in &versions {
        let checked = selected.as_deref() == Some(v.folder.as_str());
        let enabled = v.has_cgi;
        let label = if enabled { format!("PHP {}", v.version) } else { format!("PHP {} (no php-cgi.exe)", v.version) };
        php_menu.append(&CheckMenuItem::with_id(app, format!("{PHP_PREFIX}{}", v.folder), label, enabled, checked, None::<&str>)?)?;
    }

    Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "open", "Open Kiln", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "start-all", "Start all", true, None::<&str>)?,
            &MenuItem::with_id(app, "stop-all", "Stop all", true, None::<&str>)?,
            &php_menu,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
        ],
    )
}

/// Shows and focuses the main window.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Rebuilds the menu so the PHP check marks follow the current selection.
pub fn refresh(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), build_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref().to_string();
    let app = app.clone();
    match id.as_str() {
        "open" => show_main(&app),
        "start-all" => spawn(move || {
            let state = app.state::<AppState>();
            let op = state.try_op();
            if op.is_ok() {
                lifecycle::start_all(&state);
            }
        }),
        "stop-all" => spawn(move || {
            let state = app.state::<AppState>();
            let op = state.try_op();
            if op.is_ok() {
                lifecycle::stop_all(&state);
            }
        }),
        "quit" => spawn(move || {
            let state = app.state::<AppState>();
            let listeners = crate::ports::listeners();
            state.supervisor.stop_everything(&state.resolved(), &|p| listeners.get(&p).copied());
            app.exit(0);
        }),
        other => {
            if let Some(folder) = other.strip_prefix(PHP_PREFIX) {
                let folder = folder.to_string();
                spawn(move || {
                    // errors reach the UI through php://done; a failed pick must still reset the check marks
                    let _ = crate::commands::switch_php_with_events(&app, &folder);
                });
            }
        }
    }
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("kiln-tray-action".into()).spawn(f);
}

/// Creates the tray icon (uses the window icon from the bundle).
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Kiln")
        .menu(&build_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
