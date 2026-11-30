//! Tray icon and menu: Open Pilotlight, Start all, Stop all, Switch PHP and Switch profile submenus
//! (check items, rebuilt after every switch), Quit (see [`crate::quit_app`]).

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::ops::lifecycle;
use crate::php;
use crate::state::AppState;

const TRAY_ID: &str = "main";
const PHP_PREFIX: &str = "php:";
const PROFILE_PREFIX: &str = "profile:";

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let selected = state.cfg().versions.get("php").cloned();
    let versions = php::discover::discover(&state.root());

    let php_menu = Submenu::with_id(app, "php-menu", "Switch PHP", true)?;
    if versions.is_empty() {
        php_menu.append(&MenuItem::with_id(
            app,
            "php-none",
            "No PHP versions found",
            false,
            None::<&str>,
        )?)?;
    }
    for v in &versions {
        let checked = selected.as_deref() == Some(v.folder.as_str());
        let enabled = v.has_cgi;
        let label = if enabled {
            format!("PHP {}", v.version)
        } else {
            format!("PHP {} (no php-cgi.exe)", v.version)
        };
        php_menu.append(&CheckMenuItem::with_id(
            app,
            format!("{PHP_PREFIX}{}", v.folder),
            label,
            enabled,
            checked,
            None::<&str>,
        )?)?;
    }

    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "open", "Open Pilotlight", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "start-all", "Start all", true, None::<&str>)?,
            &MenuItem::with_id(app, "stop-all", "Stop all", true, None::<&str>)?,
            &php_menu,
        ],
    )?;
    // profiles only when there are some
    let profiles = crate::ops::profiles::list(&state).profiles;
    if !profiles.is_empty() {
        let profile_menu = Submenu::with_id(app, "profile-menu", "Switch profile", true)?;
        for p in &profiles {
            let usable = p.problems.is_empty();
            let label = if usable {
                p.profile.name.clone()
            } else {
                format!("{} (needs a missing version)", p.profile.name)
            };
            profile_menu.append(&CheckMenuItem::with_id(
                app,
                format!("{PROFILE_PREFIX}{}", p.profile.id),
                label,
                usable,
                p.active,
                None::<&str>,
            )?)?;
        }
        menu.append(&profile_menu)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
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
        "quit" => crate::quit_app(&app),
        other => {
            if let Some(id) = other.strip_prefix(PROFILE_PREFIX) {
                let id = id.to_string();
                spawn(move || {
                    // the outcome reaches the UI through profiles://switched
                    let _ = crate::commands::apply_profile_with_events(&app, &id);
                });
            } else if let Some(folder) = other.strip_prefix(PHP_PREFIX) {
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
    let _ = std::thread::Builder::new()
        .name("pilotlight-tray-action".into())
        .spawn(f);
}

/// Creates the tray icon (uses the window icon from the bundle).
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Pilotlight")
        .menu(&build_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
