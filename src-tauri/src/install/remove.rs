//! Setup's "Delete" for a version folder (`{root}\bin\<tool>\<version>`): the guards that keep the
//! stack working, then the folder goes to the Recycle Bin so a mistake can be undone.

use std::path::{Path, PathBuf};

use crate::config::Profile;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::Tool;
use crate::util::paths::{is_under, is_under_or_same};

/// Where a versioned tool keeps its version folders: the folder under `bin`, the exe that marks a
/// version folder, and the key in `pilotlight.json` `versions` (and profiles). `None` for the
/// single-copy and winget tools, which have no versions to delete.
pub fn layout(tool: Tool) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match tool {
        Tool::Php => ("php", "php.exe", "php"),
        Tool::Apache => ("apache", "bin\\httpd.exe", "apache"),
        Tool::Nginx => ("nginx", "nginx.exe", "nginx"),
        Tool::Mysql | Tool::Mariadb => ("mysql", "bin\\mysqld.exe", "mysql"),
        Tool::Postgresql => ("postgresql", "bin\\postgres.exe", "postgresql"),
        Tool::Redis => ("redis", "redis-server.exe", "redis"),
        Tool::Memcached => ("memcached", "memcached.exe", "memcached"),
        Tool::Node => ("nodejs", "node.exe", "node"),
        _ => return None,
    })
}

/// The folder the stack uses for a tool: the selected one, else the newest (what a service
/// resolves to when nothing is selected). `installed` is newest first.
pub fn in_use<'a>(selected: Option<&'a str>, installed: &'a [String]) -> Option<&'a str> {
    selected
        .filter(|s| installed.iter().any(|i| i.eq_ignore_ascii_case(s)))
        .or_else(|| installed.first().map(String::as_str))
}

/// Folders Setup offers to delete: everything installed but the one in use.
pub fn removable(selected: Option<&str>, installed: &[String]) -> Vec<String> {
    let keep = in_use(selected, installed);
    installed
        .iter()
        .filter(|f| Some(f.as_str()) != keep)
        .cloned()
        .collect()
}

/// What the guards need to know about the machine.
pub struct Check<'a> {
    pub bin: &'a Path,
    pub selected: Option<&'a str>,
    pub installed: &'a [String],
    pub profiles: &'a [Profile],
    /// Sites pinned to a PHP version: (site, PHP folder). Only checked for PHP.
    pub site_pins: &'a [(String, String)],
    /// Exe paths of the processes running now.
    pub running_exes: &'a [String],
    /// The PHP folder Laragon's Apache loads through mod_php.conf, which no PHP switch changes.
    pub mod_php: Option<&'a str>,
}

/// Every reason `folder` of `tool` cannot be deleted, or its full path when it can.
pub fn check(tool: Tool, folder: &str, c: &Check) -> CmdResult<PathBuf> {
    let (dir, _, key) =
        layout(tool).ok_or_else(|| CmdError::invalid("this tool has no versions to delete"))?;
    if folder.is_empty()
        || folder.starts_with('.')
        || folder.contains(['\\', '/', ':'])
        || folder.trim() != folder
    {
        return Err(CmdError::invalid(format!("not a version folder: {folder}")));
    }
    let parent = c.bin.join(dir);
    let path = parent.join(folder);
    if !is_under(&path.to_string_lossy(), &parent.to_string_lossy()) {
        return Err(CmdError::invalid(format!("not a version folder: {folder}")));
    }
    if !c.installed.iter().any(|i| i == folder) {
        return Err(CmdError::NotFound(format!(
            "{folder} is not installed in {}",
            parent.display()
        )));
    }
    if in_use(c.selected, c.installed) == Some(folder) {
        return Err(CmdError::invalid(format!(
            "{folder} is the version in use. Switch to another version first."
        )));
    }
    let users: Vec<&str> = c
        .profiles
        .iter()
        .filter(|p| {
            p.versions
                .get(key)
                .is_some_and(|v| v.eq_ignore_ascii_case(folder))
        })
        .map(|p| p.name.as_str())
        .collect();
    if !users.is_empty() {
        return Err(CmdError::invalid(format!(
            "{folder} is used by the profile{} {}. Change or delete {} first.",
            if users.len() == 1 { "" } else { "s" },
            users.join(", "),
            if users.len() == 1 { "it" } else { "them" },
        )));
    }
    if key == "php" {
        let sites: Vec<&str> = c
            .site_pins
            .iter()
            .filter(|(_, v)| v.eq_ignore_ascii_case(folder))
            .map(|(site, _)| site.as_str())
            .collect();
        if c.mod_php.is_some_and(|m| m.eq_ignore_ascii_case(folder)) {
            return Err(CmdError::invalid(format!(
                "Apache loads {folder} through mod_php.conf, so it would not start without it. Use mod_fcgid on the PHP page first."
            )));
        }
        if !sites.is_empty() {
            return Err(CmdError::invalid(format!(
                "{folder} is pinned by {} {}. Move {} to another PHP on the Sites page first.",
                if sites.len() == 1 {
                    "the site"
                } else {
                    "the sites"
                },
                sites.join(", "),
                if sites.len() == 1 { "it" } else { "them" },
            )));
        }
    }
    let dir_s = path.to_string_lossy();
    if let Some(exe) = c.running_exes.iter().find(|e| is_under_or_same(e, &dir_s)) {
        return Err(CmdError::invalid(format!(
            "{folder} is running ({exe}). Stop it first."
        )));
    }
    Ok(path)
}

/// Deletes a version folder after [`check`], to the Recycle Bin. Takes the op lock, so it never
/// races a start or a version switch.
pub fn delete_version(state: &AppState, tool: Tool, folder: &str) -> CmdResult<String> {
    let _op = state.try_op()?;
    let (dir, exe, key) =
        layout(tool).ok_or_else(|| CmdError::invalid("this tool has no versions to delete"))?;
    let bin = state.root().join("bin");
    let installed = super::detect::version_folders(&bin.join(dir), exe);
    let (selected, profiles, site_pins) = {
        let cfg = state.cfg();
        let pins: Vec<(String, String)> = cfg
            .sites_php
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        (cfg.versions.get(key).cloned(), cfg.profiles.clone(), pins)
    };
    let running_exes: Vec<String> = crate::nuke::list_processes(&Default::default())?
        .into_iter()
        .filter_map(|p| p.exe)
        .collect();
    let mod_php = (key == "php" && state.mode() == crate::types::Mode::Laragon)
        .then(|| {
            state
                .resolved()
                .into_iter()
                .find(|s| s.name == "apache")
                .and_then(|s| s.main_config)
        })
        .flatten()
        .and_then(|main| crate::php::apache_mode::detect(&state.root(), &main))
        .and_then(|m| m.folder);
    let path = check(
        tool,
        folder,
        &Check {
            bin: &bin,
            selected: selected.as_deref(),
            installed: &installed,
            profiles: &profiles,
            site_pins: &site_pins,
            running_exes: &running_exes,
            mod_php: mod_php.as_deref(),
        },
    )?;
    crate::util::win::recycle(&path)?;
    log::info!("moved {} to the Recycle Bin", path.display());
    state.reload();
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn installed() -> Vec<String> {
        vec!["php-8.4.1".into(), "php-8.3.9".into(), "php-8.2.20".into()]
    }

    fn profile(name: &str, php: &str) -> Profile {
        let mut versions = BTreeMap::new();
        versions.insert("php".into(), php.into());
        Profile {
            id: name.to_lowercase(),
            name: name.into(),
            versions,
            web_server: "apache".into(),
            start: Vec::new(),
        }
    }

    fn run(
        folder: &str,
        selected: Option<&str>,
        profiles: &[Profile],
        exes: &[String],
    ) -> CmdResult<PathBuf> {
        let inst = installed();
        check(
            Tool::Php,
            folder,
            &Check {
                bin: Path::new("C:\\stack\\bin"),
                selected,
                installed: &inst,
                profiles,
                site_pins: &[("shop".to_string(), "php-8.3.9".to_string())],
                running_exes: exes,
                mod_php: Some("php-8.2.20-ts"),
            },
        )
    }

    #[test]
    fn removable_skips_the_selected_or_newest() {
        let inst = installed();
        assert_eq!(
            removable(Some("php-8.3.9"), &inst),
            vec!["php-8.4.1".to_string(), "php-8.2.20".to_string()]
        );
        // nothing (or a missing folder) selected: the newest is what services use
        assert_eq!(
            removable(None, &inst),
            vec!["php-8.3.9".to_string(), "php-8.2.20".to_string()]
        );
        assert_eq!(
            removable(Some("gone"), &inst),
            vec!["php-8.3.9".to_string(), "php-8.2.20".to_string()]
        );
        assert!(removable(None, &inst[..1]).is_empty());
    }

    #[test]
    fn an_unused_version_can_go() {
        let p = run("php-8.2.20", Some("php-8.4.1"), &[], &[]).unwrap();
        assert_eq!(p, Path::new("C:\\stack\\bin\\php\\php-8.2.20"));
    }

    #[test]
    fn the_version_in_use_stays() {
        let e = run("php-8.3.9", Some("php-8.3.9"), &[], &[]).unwrap_err();
        assert!(e.to_string().contains("in use"), "{e}");
        let e = run("php-8.4.1", None, &[], &[]).unwrap_err();
        assert!(e.to_string().contains("in use"), "{e}");
    }

    #[test]
    fn a_profile_keeps_its_version() {
        let ps = [
            profile("Legacy", "php-8.2.20"),
            profile("Old", "PHP-8.2.20"),
        ];
        let e = run("php-8.2.20", Some("php-8.4.1"), &ps, &[]).unwrap_err();
        assert!(e.to_string().contains("profiles Legacy, Old"), "{e}");
    }

    #[test]
    fn a_pinned_site_keeps_its_php() {
        let e = run("php-8.3.9", Some("php-8.4.1"), &[], &[]).unwrap_err();
        assert!(e.to_string().contains("the site shop"), "{e}");
    }

    #[test]
    fn the_php_mod_php_loads_stays() {
        let mut inst = installed();
        inst.push("php-8.2.20-ts".into());
        let c = Check {
            bin: Path::new("C:\\stack\\bin"),
            selected: Some("php-8.4.1"),
            installed: &inst,
            profiles: &[],
            site_pins: &[],
            running_exes: &[],
            mod_php: Some("PHP-8.2.20-TS"),
        };
        let e = check(Tool::Php, "php-8.2.20-ts", &c).unwrap_err();
        assert!(e.to_string().contains("mod_php.conf"), "{e}");
        assert!(check(Tool::Php, "php-8.2.20", &c).is_ok());
    }

    #[test]
    fn a_running_process_keeps_its_folder() {
        let exes = ["c:\\STACK\\bin\\php\\php-8.2.20\\php-cgi.exe".to_string()];
        let e = run("php-8.2.20", Some("php-8.4.1"), &[], &exes).unwrap_err();
        assert!(e.to_string().contains("running"), "{e}");
        // a sibling with a longer name is not inside it
        let exes = ["C:\\stack\\bin\\php\\php-8.2.20-old\\php.exe".to_string()];
        assert!(run("php-8.2.20", Some("php-8.4.1"), &[], &exes).is_ok());
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for bad in [
            "",
            "..",
            ".hidden",
            "..\\..\\Windows",
            "a/b",
            "C:x",
            " php-8.2.20",
        ] {
            assert!(run(bad, Some("php-8.4.1"), &[], &[]).is_err(), "{bad:?}");
        }
        assert!(matches!(
            run("php-7.4.0", Some("php-8.4.1"), &[], &[]),
            Err(CmdError::NotFound(_))
        ));
    }

    #[test]
    fn single_copy_tools_have_nothing_to_delete() {
        assert!(layout(Tool::Composer).is_none());
        assert!(layout(Tool::Mailpit).is_none());
        assert!(layout(Tool::Node).is_some());
    }
}
