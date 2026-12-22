//! All #[tauri::command] handlers (every one returns Result<T, CmdError>), one file per page or
//! feature. Long-running work is `async` and runs the blocking op on the blocking pool. Everything is
//! re-exported here, so a command is `commands::name` wherever it is defined.

use tauri::{AppHandle, Manager};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

mod actions;
mod certificates;
mod config;
mod databases;
mod doctor;
mod logs_scripts;
mod mail;
mod new_site;
mod open;
mod php;
mod profiles;
mod redis;
mod schedules;
mod server_config;
mod services;
mod setup;
mod share;
mod sites;
mod themes;

pub use actions::*;
pub use certificates::*;
pub use config::*;
pub use databases::*;
pub use doctor::*;
pub use logs_scripts::*;
pub use mail::*;
pub use new_site::*;
pub use open::*;
pub use php::*;
pub use profiles::*;
pub use redis::*;
pub use schedules::*;
pub use server_config::*;
pub use services::*;
pub use setup::*;
pub use share::*;
pub use sites::*;
pub use themes::*;

/// Runs `f` on the blocking pool with the managed [`AppState`].
async fn blocking<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&state)
    })
    .await
    .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}
