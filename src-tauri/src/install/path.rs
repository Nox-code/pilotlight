//! The user PATH and Node: Add to PATH, following a version switch, and the Node version.

use super::*;

/// The folder to put on the user PATH for `tool`, and the folder whose other entries it replaces.
pub fn path_entry(state: &AppState, tool: Tool) -> CmdResult<(PathBuf, PathBuf)> {
    let root = state.root();
    let cfg = state.cfg();
    let bin = root.join("bin");
    let pick = |key: &str, exe: &str| -> CmdResult<String> {
        let folders = detect::version_folders(&bin.join(key), exe);
        cfg.versions
            .get(key)
            .filter(|f| folders.contains(f))
            .cloned()
            .or_else(|| folders.first().cloned())
            .ok_or_else(|| CmdError::not_found(format!("nothing installed in bin\\{key}")))
    };
    Ok(match tool {
        Tool::Php => {
            let f = cfg
                .versions
                .get("php")
                .cloned()
                .ok_or_else(|| CmdError::invalid("switch to a PHP version first"))?;
            (bin.join("php").join(f), bin.join("php"))
        }
        Tool::Node => {
            let folders = detect::version_folders(&bin.join("nodejs"), "node.exe");
            let f = cfg
                .versions
                .get("node")
                .filter(|f| folders.contains(f))
                .cloned()
                .or_else(|| folders.first().cloned())
                .ok_or_else(|| CmdError::not_found("no Node in bin\nodejs"))?;
            (bin.join("nodejs").join(f), bin.join("nodejs"))
        }
        Tool::Mysql | Tool::Mariadb => (
            bin.join("mysql")
                .join(pick("mysql", "bin\\mysqld.exe")?)
                .join("bin"),
            bin.join("mysql"),
        ),
        Tool::Postgresql => (
            bin.join("postgresql")
                .join(pick("postgresql", "bin\\postgres.exe")?)
                .join("bin"),
            bin.join("postgresql"),
        ),
        Tool::Composer => (bin.join("composer"), bin.join("composer")),
        _ => {
            return Err(CmdError::invalid(
                "this tool is not put on PATH by Pilotlight",
            ))
        }
    })
}

/// Puts the tool's folder on the user PATH (backup first), replacing other entries for it.
pub fn add_to_path(state: &AppState, tool: Tool) -> CmdResult<()> {
    let (dir, family) = path_entry(state, tool)?;
    if !dir.is_dir() {
        return Err(CmdError::not_found(format!(
            "{} does not exist",
            dir.display()
        )));
    }
    let dir_s = crate::ops::win_path(&dir);
    let fam_s = crate::ops::win_path(&family);
    crate::ops::real_path_edit(&state.paths.backups, &|p| {
        crate::env::path_edit::set_php_entry(p, &fam_s, &dir_s).value
    })?;
    Ok(())
}

/// The Node folder site processes and terminals should put first, if any.
pub fn node_dir(state: &AppState) -> Option<PathBuf> {
    let cfg = state.cfg();
    let root = cfg.root_path();
    let system = detect::system_node()
        .is_some_and(|p| detect::source_of(&p, &root, &detect::nvm_dirs()) != "pilotlight");
    detect::node_effective(
        &root,
        cfg.versions.get("node").map(String::as_str),
        &cfg.prefs.node_source,
        system,
    )
}

/// Selects a Pilotlight-managed Node version. Returns a note when the user PATH was re-pointed.
pub fn set_node_version(
    state: &AppState,
    folder: &str,
    edit_path: crate::ops::PathEditFn,
) -> CmdResult<Option<String>> {
    let root = state.root();
    if !detect::version_folders(&root.join("bin").join("nodejs"), "node.exe")
        .iter()
        .any(|f| f == folder)
    {
        return Err(CmdError::not_found(format!(
            "{folder} is not installed in bin\\nodejs"
        )));
    }
    let mut cfg = state.cfg_mut();
    cfg.versions.insert("node".into(), folder.into());
    config::save(&state.paths, &cfg)
        .map_err(|e| CmdError::Io(format!("cannot save pilotlight.json: {e}")))?;
    drop(cfg);
    // keep a Pilotlight Node PATH entry in step with the selection
    Ok(follow_path(state, Tool::Node, edit_path))
}

/// After a version switch: when the user PATH has an entry for `tool` (they chose Add to
/// PATH), points it at the selected version (backup first). Returns what to tell the user:
/// `None` when PATH was left alone (no entry, or already right). A failed edit is reported in
/// the text, not as an error: the switch itself is done.
pub fn follow_path(
    state: &AppState,
    tool: Tool,
    edit_path: crate::ops::PathEditFn,
) -> Option<String> {
    let (dir, family) = path_entry(state, tool).ok()?;
    if !dir.is_dir() {
        return None;
    }
    let (dir_s, fam_s) = (crate::ops::win_path(&dir), crate::ops::win_path(&family));
    match edit_path(&state.paths.backups, &|p| {
        crate::env::path_edit::follow_entry(p, &fam_s, &dir_s)
            .map_or_else(|| p.to_string(), |e| e.value)
    }) {
        Ok(o) if o.changed => Some(match o.backup {
            Some(b) => format!("PATH now has {dir_s} (backup: {})", b.display()),
            None => format!("PATH now has {dir_s}"),
        }),
        Ok(_) => None,
        Err(e) => Some(format!("could not update PATH to {dir_s}: {e}")),
    }
}
