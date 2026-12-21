//! New site wizard: a blank PHP site, Laravel (`composer create-project laravel/laravel`) or a
//! Laravel starter kit (React, Vue, Livewire) with SQLite, MySQL or PostgreSQL; WordPress (the
//! latest zip from wordpress.org, SHA-1 checked, plus a MySQL database and `wp-config.php`);
//! Symfony's skeleton; or `composer create-project` of any package the user names.
//!
//! Every option is checked before it is offered ([`preflight`]): the PHP version and the
//! extensions Composer and Laravel need (with a one-click fix when the DLL is there), Composer,
//! Node for the starter kits, the database server (and its PDO driver) the site will use, and
//! whether Packagist is reachable. [`create`] runs the same checks again and refuses what would not work.
//!
//! The Laravel installer is not needed: the starter kits are Composer packages too, which is
//! what `laravel new` uses under the hood.

mod checks;
mod dotenv;
mod run;
mod wordpress;

pub use checks::*;
pub use dotenv::*;
pub use run::*;
pub use wordpress::*;

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::{mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{
    DbServerState, NewSiteCheck, NewSiteEnv, NewSiteFix, NewSiteProgress, NewSiteReport,
    NewSiteRequest,
};
use crate::util::stream;
use crate::util::win::CREATE_NO_WINDOW;
use crate::{php, sites};

/// Composer or npm on a slow connection.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Laravel 12 and the starter kits need PHP 8.2.
const MIN_PHP: [u64; 2] = [8, 2];
/// Vite 7 needs Node 20.19 (or 22.12).
const MIN_NODE: [u64; 2] = [20, 19];

/// Where a template's files come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A folder with `public\index.php`.
    Blank,
    /// `composer create-project <package>`.
    Composer(&'static str),
    /// `composer create-project` with the package the user typed.
    AnyComposer,
    /// The latest release zip from wordpress.org.
    WordPress,
}

/// (template id, label, source).
pub const TEMPLATES: &[(&str, &str, Source)] = &[
    ("blank", "Blank PHP", Source::Blank),
    ("laravel", "Laravel", Source::Composer("laravel/laravel")),
    (
        "react",
        "Laravel + React",
        Source::Composer("laravel/react-starter-kit"),
    ),
    (
        "vue",
        "Laravel + Vue",
        Source::Composer("laravel/vue-starter-kit"),
    ),
    (
        "livewire",
        "Laravel + Livewire",
        Source::Composer("laravel/livewire-starter-kit"),
    ),
    ("wordpress", "WordPress", Source::WordPress),
    ("symfony", "Symfony", Source::Composer("symfony/skeleton")),
    ("composer", "Composer package", Source::AnyComposer),
];

/// Laravel and its starter kits: these get a database, APP_URL and Mailpit in `.env`.
pub fn is_laravel(template: &str) -> bool {
    ["laravel", "react", "vue", "livewire"].contains(&template)
}

/// WordPress 6.6+ needs PHP 7.4 (`php_version` in wordpress.org's version check).
const MIN_PHP_WORDPRESS: [u64; 2] = [7, 4];

/// Extensions Composer and Laravel cannot do without (as `php -m` names them, lowercased).
const REQUIRED_EXT: &[&str] = &[
    "openssl",
    "mbstring",
    "fileinfo",
    "curl",
    "tokenizer",
    "ctype",
    "dom",
    "xml",
    "pdo",
    "filter",
];

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

/// Stops the running creation (its folder is removed when Composer had not finished).
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests;
