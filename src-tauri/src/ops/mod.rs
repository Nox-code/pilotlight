//! Orchestration of the pure/IO layers.
pub mod artisan;
pub mod configs;
pub mod databases;
pub mod doctor;
pub mod history;
pub mod lifecycle;
pub mod mail;
pub mod monitor_loop;
pub mod mysql;
pub mod new_site;
pub mod node_wanted;
pub mod nuke;
pub mod php_pool;
pub mod postgres;
pub mod profiles;
pub mod redis;
pub mod share;
pub mod site_procs;
pub mod site_watch;
pub mod sites;
pub mod switch_php;

use std::path::Path;

use crate::env::{self, PathEditOutcome};
use crate::error::CmdError;

/// Edits the user PATH: `(backups_dir, transform)`. Production uses [`real_path_edit`]; tests
/// inject fakes so nothing ever touches the real registry.
pub type PathEditFn<'a> =
    &'a dyn Fn(&Path, &dyn Fn(&str) -> String) -> Result<PathEditOutcome, CmdError>;

/// The real HKCU Path edit.
pub fn real_path_edit(
    backups: &Path,
    f: &dyn Fn(&str) -> String,
) -> Result<PathEditOutcome, CmdError> {
    env::apply_user_path_edit(backups, f)
}

/// Windows-style spelling of a path (backslashes), as PATH entries are written.
pub fn win_path(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\")
}
