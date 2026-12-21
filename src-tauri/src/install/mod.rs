//! The Setup page's installer: checks what the stack has, downloads missing tools into
//! `{root}\bin\<tool>\<version>` (checksummed, unpacked atomically, then configured), and runs
//! winget for the few things that are system installs (Git, nvm, the VC++ runtime).
//!
//! One install at a time; it takes no operation lock (downloads take minutes), like the new
//! site wizard.

pub mod cabundle;
pub mod catalog;
pub mod detect;
pub mod download;
pub mod extract;
pub mod post;
pub mod remove;
pub mod updates;

mod available;
mod path;
mod pipeline;
mod upkeep;
mod winget;

pub use available::*;
pub use path::*;
pub use pipeline::*;
pub use upkeep::*;
pub use winget::*;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use catalog::{Checksum, Layout, Pkg};
use download::Expect;

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{
    AvailableVersion, CacertStatus, InstallProgress, InstallReport, Mode, SetupState, Tool,
    ToolUpdate,
};

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().trim_end_matches(".part").to_string())
        .unwrap_or_default()
}

/// Node source preference values.
pub const NODE_SOURCES: &[&str] = &["auto", "system", "pilotlight"];

/// Proposed stack folder for a machine with none: `C:\pilotlight`, or `C:\pilotlight-stack` if `C:\pilotlight`
/// is taken by something that is not a stack.
pub fn suggested_root() -> String {
    let a = Path::new("C:\\pilotlight");
    if !a.exists() || a.join("bin").is_dir() {
        return a.to_string_lossy().into_owned();
    }
    "C:\\pilotlight-stack".into()
}

pub fn setup_state(state: &AppState) -> SetupState {
    let cfg = state.cfg();
    let root = cfg.root_path();
    let root_valid = config::validate_root(&root);
    let winget = detect::winget_available();
    let ctx = detect::Ctx {
        root: &root,
        root_valid,
        versions: &cfg.versions,
        node_source: &cfg.prefs.node_source,
        winget,
        web_server: &cfg.prefs.web_server,
    };
    let tools = detect::tools(&ctx);
    let system = detect::system_node()
        .is_some_and(|p| detect::source_of(&p, &root, &detect::nvm_dirs()) != "pilotlight");
    SetupState {
        root: cfg.root.clone(),
        root_valid,
        mode: config::detect_mode(&root),
        suggested_root: suggested_root(),
        tools,
        node_source: cfg.prefs.node_source.clone(),
        node_effective: detect::node_effective(
            &root,
            cfg.versions.get("node").map(String::as_str),
            &cfg.prefs.node_source,
            system,
        )
        .map(|p| p.to_string_lossy().into_owned()),
        winget,
    }
}

/// Creates a new stack folder (`bin`, `www`, `data`, `etc`, `tmp`) and returns its path.
pub fn create_root(path: &str) -> CmdResult<PathBuf> {
    let p = PathBuf::from(path.trim().trim_matches('"'));
    if !p.is_absolute() {
        return Err(CmdError::invalid("give a full path, like C:\\pilotlight"));
    }
    if p.exists()
        && std::fs::read_dir(&p)
            .map(|mut r| r.next().is_some())
            .unwrap_or(false)
        && !p.join("bin").is_dir()
    {
        return Err(CmdError::invalid(format!(
            "{} already has files in it and is not a stack folder; pick an empty or new folder",
            p.display()
        )));
    }
    for d in ["bin", "www", "data", "etc", "tmp"] {
        std::fs::create_dir_all(p.join(d))?;
    }
    Ok(p)
}

#[cfg(test)]
mod tests;
