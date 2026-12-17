//! Tray icon and menu: Open Pilotlight, Start all / Stop all (whichever applies), Switch PHP and
//! Switch profile submenus (check items, rebuilt after every switch), Quit (see [`crate::quit_app`]).
//!
//! The icon is in colour while any service runs and greyed out when none does; the tooltip says how
//! many of the enabled services are up. Both follow `services://changed` (see [`services_changed`]).

use std::sync::Mutex;

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::ops::lifecycle;
use crate::php;
use crate::state::AppState;
use crate::types::{ServiceState, ServiceStatus};

const TRAY_ID: &str = "main";
const PHP_PREFIX: &str = "php:";
const PROFILE_PREFIX: &str = "profile:";

/// How many services are up (running or starting) against how many are enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub up: usize,
    pub enabled: usize,
}

impl Summary {
    pub fn of(enabled: usize, statuses: &[ServiceStatus]) -> Self {
        let up = statuses
            .iter()
            .filter(|s| matches!(s.state, ServiceState::Running | ServiceState::Starting))
            .count();
        Summary { up, enabled }
    }

    /// Start all is offered unless every enabled service is already up.
    pub fn offers_start(self) -> bool {
        self.up == 0 || self.up < self.enabled
    }

    /// Stop all is offered while anything is up.
    pub fn offers_stop(self) -> bool {
        self.up > 0
    }

    pub fn tooltip(self) -> String {
        match self.up {
            0 => "Pilotlight: nothing running".into(),
            up if up >= self.enabled => format!("Pilotlight: {up} running"),
            up => format!("Pilotlight: {up} of {} running", self.enabled),
        }
    }
}

fn summary(app: &AppHandle) -> Summary {
    let state = app.state::<AppState>();
    let enabled = state.entries().iter().filter(|e| e.info.enabled).count();
    Summary::of(enabled, &state.supervisor.statuses())
}

/// The last summary shown; also serialises updates so the newest state always wins.
static SHOWN: Mutex<Option<Summary>> = Mutex::new(None);

/// A greyed-out copy of an RGBA icon: desaturated, lighter and half transparent, so it reads as
/// "off" on both light and dark taskbars.
pub fn grey_rgba(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        let luma = (r * 299 + g * 587 + b * 114) / 1000;
        let v = (luma + (255 - luma) / 3) as u8;
        out.extend_from_slice(&[v, v, v, (a * 11 / 20) as u8]);
    }
    out
}

fn icon_for(app: &AppHandle, on: bool) -> Option<Image<'static>> {
    let icon = app.default_window_icon()?;
    let rgba = if on {
        icon.rgba().to_vec()
    } else {
        grey_rgba(icon.rgba())
    };
    Some(Image::new_owned(rgba, icon.width(), icon.height()))
}

/// Puts icon, tooltip and menu in step with the services; `force` rebuilds even when the summary
/// has not changed (a PHP or profile switch changes the menu's check marks).
fn sync(app: &AppHandle, force: bool) {
    // no tray yet (services changed during startup): `init` shows the state once it exists
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let now = summary(app);
    if !force && *shown == Some(now) {
        return;
    }
    if let Ok(menu) = build_menu(app, now) {
        let _ = tray.set_menu(Some(menu));
    }
    let on = now.up > 0;
    if shown.map(|s| s.up > 0) != Some(on) {
        if let Some(img) = icon_for(app, on) {
            let _ = tray.set_icon(Some(img));
        }
    }
    let _ = tray.set_tooltip(Some(now.tooltip()));
    *shown = Some(now);
}

/// Called on every `services://changed`: updates the tray off the caller's thread when the number
/// of running services changed.
pub fn services_changed(app: &AppHandle) {
    let app = app.clone();
    spawn(move || sync(&app, false));
}

fn build_menu(app: &AppHandle, sum: Summary) -> tauri::Result<Menu<tauri::Wry>> {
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
        ],
    )?;
    if sum.offers_start() {
        menu.append(&MenuItem::with_id(
            app,
            "start-all",
            "Start all",
            true,
            None::<&str>,
        )?)?;
    }
    if sum.offers_stop() {
        menu.append(&MenuItem::with_id(
            app,
            "stop-all",
            "Stop all",
            true,
            None::<&str>,
        )?)?;
    }
    menu.append(&php_menu)?;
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

/// Rebuilds the menu so the PHP check marks follow the current selection, and the icon, tooltip and
/// Start/Stop items follow the services.
pub fn refresh(app: &AppHandle) {
    sync(app, true);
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
            drop(op);
            refresh(&app);
        }),
        "stop-all" => spawn(move || {
            let state = app.state::<AppState>();
            let op = state.try_op();
            if op.is_ok() {
                lifecycle::stop_all(&state);
            }
            drop(op);
            refresh(&app);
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

/// Creates the tray icon (the window icon from the bundle, greyed out while nothing runs).
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let now = summary(app);
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(now.tooltip())
        .menu(&build_menu(app, now)?)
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
    if let Some(icon) = icon_for(app, now.up > 0) {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    *shown = Some(now);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(name: &str, state: ServiceState) -> ServiceStatus {
        ServiceStatus {
            name: name.into(),
            state,
            pid: None,
            started_at: None,
            last_error: None,
        }
    }

    #[test]
    fn nothing_running_offers_start_only() {
        let s = Summary::of(3, &[st("apache", ServiceState::Stopped)]);
        assert_eq!(s.up, 0);
        assert!(s.offers_start());
        assert!(!s.offers_stop());
        assert_eq!(s.tooltip(), "Pilotlight: nothing running");
    }

    #[test]
    fn all_running_offers_stop_only() {
        let s = Summary::of(
            2,
            &[
                st("apache", ServiceState::Running),
                st("mysql", ServiceState::Starting),
            ],
        );
        assert!(!s.offers_start());
        assert!(s.offers_stop());
        assert_eq!(s.tooltip(), "Pilotlight: 2 running");
    }

    #[test]
    fn some_running_offers_both() {
        let s = Summary::of(
            3,
            &[
                st("apache", ServiceState::Running),
                st("mysql", ServiceState::Crashed),
                st("redis", ServiceState::Stopping),
            ],
        );
        assert_eq!(s.up, 1);
        assert!(s.offers_start());
        assert!(s.offers_stop());
        assert_eq!(s.tooltip(), "Pilotlight: 1 of 3 running");
    }

    #[test]
    fn no_enabled_services_still_offers_start() {
        let s = Summary::of(0, &[]);
        assert!(s.offers_start());
        assert!(!s.offers_stop());
    }

    #[test]
    fn grey_icon_is_grey_and_fainter() {
        let out = grey_rgba(&[255, 0, 0, 255, 10, 200, 30, 0]);
        assert_eq!(out.len(), 8);
        assert_eq!(out[0], out[1]);
        assert_eq!(out[1], out[2]);
        assert!(out[3] < 255);
        assert_eq!(out[7], 0);
    }
}
