//! Sites: vhosts, per-site PHP and processes, Artisan, HTTPS, the web server choice and the terminal.

use tauri::AppHandle;

use crate::error::{CmdError, CmdResult};
use crate::types::*;

use super::blocking;

#[tauri::command]
pub async fn list_sites(app: AppHandle) -> CmdResult<SitesState> {
    blocking(app, |s| Ok(crate::ops::sites::status(s))).await
}

/// Writes vhosts and the hosts block (one UAC prompt when hosts changes) and restarts Apache.
#[tauri::command]
pub async fn apply_sites(app: AppHandle) -> CmdResult<SitesApplyReport> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        crate::ops::sites::apply(s)
    })
    .await
}

#[tauri::command]
pub async fn set_site_php(
    app: AppHandle,
    name: String,
    folder: Option<String>,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::sites::set_php(s, &name, folder.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn add_site_proc(
    app: AppHandle,
    site: String,
    label: String,
    command: String,
    with_start_all: bool,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        crate::ops::site_procs::add(s, &site, &label, &command, with_start_all)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

#[tauri::command]
pub async fn remove_site_proc(app: AppHandle, site: String, id: String) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::site_procs::remove(s, &site, &id)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

#[tauri::command]
pub async fn set_site_proc_restart_on(
    app: AppHandle,
    site: String,
    id: String,
    patterns: Vec<String>,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        crate::ops::site_procs::set_restart_on(s, &site, &id, &patterns)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

#[tauri::command]
pub async fn set_site_proc_start_all(
    app: AppHandle,
    site: String,
    id: String,
    on: bool,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        crate::ops::site_procs::set_with_start_all(s, &site, &id, on)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

/// Runs `php artisan <line>` in a Laravel site (captured output). Takes no op lock: artisan
/// does not touch the stack, and migrations can take a while.
#[tauri::command]
pub async fn run_artisan(app: AppHandle, site: String, line: String) -> CmdResult<ArtisanResult> {
    blocking(app, move |s| {
        crate::ops::artisan::run(s, &site, &crate::ops::artisan::split_args(&line))
    })
    .await
}

/// Points the site's APP_URL at its Pilotlight domain (.env backed up first).
#[tauri::command]
pub async fn fix_app_url(app: AppHandle, site: String) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let domain = crate::ops::sites::found(s)
            .into_iter()
            .find(|f| f.name == site)
            .map(|f| f.domain)
            .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
        crate::ops::artisan::fix_app_url(
            s,
            &site,
            &format!("{}://{domain}", crate::ops::sites::scheme(s)),
        )?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

/// Serves the sites with `apache` or `nginx` (stops the old side, writes the new side's site
/// files, starts it when the old one was running).
#[tauri::command]
pub async fn set_web_server(app: AppHandle, server: String) -> CmdResult<WebServerReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        let (state, warnings) = crate::ops::sites::set_web_server(s, &server)?;
        Ok(WebServerReport { state, warnings })
    })
    .await
}

/// HTTPS for sites on/off. Turning it on may show Windows' "install this certificate?" prompt.
#[tauri::command]
pub async fn set_sites_https(app: AppHandle, on: bool) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::sites::set_https(s, on)
    })
    .await
}

#[tauri::command]
pub async fn untrust_pilotlight_ca(app: AppHandle) -> CmdResult<SitesState> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        crate::ops::sites::untrust_ca(s)
    })
    .await
}

#[tauri::command]
pub async fn open_site(app: AppHandle, name: String) -> CmdResult<()> {
    blocking(app, move |s| crate::ops::sites::open(s, &name)).await
}

#[tauri::command]
pub async fn open_terminal(app: AppHandle, cwd: Option<String>) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::sites::open_terminal(s, cwd.as_deref())
    })
    .await
}
