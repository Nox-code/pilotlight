//! The Mail page.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

/// The Mail page: Mailpit, each PHP's mail() route, each site's MAIL_* settings.
#[tauri::command]
pub async fn mail_state(app: AppHandle) -> CmdResult<MailState> {
    blocking(app, |s| Ok(crate::ops::mail::status(s))).await
}

/// Unread mail in Mailpit for the sidebar badge (`None` when it isn't running).
#[tauri::command]
pub async fn mail_unread(app: AppHandle) -> CmdResult<Option<u32>> {
    blocking(app, |s| Ok(crate::ops::mail::unread(s))).await
}

/// Points php.ini of these PHP folders (all when empty) at Mailpit.
#[tauri::command]
pub async fn fix_php_mail(app: AppHandle, folders: Vec<String>) -> CmdResult<MailFixReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::mail::fix_php(s, &folders)
    })
    .await
}

/// Points a site's .env at Mailpit.
#[tauri::command]
pub async fn fix_site_mail(app: AppHandle, site: String) -> CmdResult<MailFixReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::mail::fix_site(s, &site)
    })
    .await
}
