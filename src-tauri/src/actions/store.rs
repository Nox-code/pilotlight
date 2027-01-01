//! Where actions come from: built-ins compiled into Pilotlight, and `PILOTLIGHT_HOME\actions\<id>.toml`
//! files. A file with a built-in's id replaces it ("edited built-in"); deleting that file brings
//! the built-in back. Built-ins can also be hidden (kept in pilotlight.json).

use std::path::{Path, PathBuf};

use super::{from_toml, to_toml, valid_id, validate, ActionDef};
use crate::error::{CmdError, CmdResult};
use crate::types::ActionInfo;

macro_rules! builtin {
    ($($id:literal),* $(,)?) => {
        &[$(($id, include_str!(concat!("../../defaults/actions/", $id, ".toml")))),*]
    };
}

/// (id, TOML) of every built-in action.
pub const BUILTINS: &[(&str, &str)] = builtin!(
    "laravel-migrate",
    "laravel-fresh-seed",
    "laravel-clear-caches",
    "laravel-storage-link",
    "laravel-routes",
    "laravel-about",
    "laravel-setup",
    "composer-install",
    "npm-build",
    "site-check",
    "apache-test-config",
    "mysql-backup",
    "composer-self-update",
    "composer-require-predis",
);

pub fn builtin(id: &str) -> Option<ActionDef> {
    BUILTINS
        .iter()
        .find(|b| b.0 == id)
        .and_then(|b| from_toml(b.1).ok())
}

fn file_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.toml"))
}

/// User action files in `dir`: (id, path, parsed or the parse error).
fn user_files(dir: &Path) -> Vec<(String, PathBuf, Result<ActionDef, String>)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
        })
        .filter_map(|p| {
            let id = p.file_stem()?.to_string_lossy().into_owned();
            let parsed = std::fs::read(&p)
                .map_err(|e| e.to_string())
                .and_then(|b| from_toml(&String::from_utf8_lossy(&b)));
            Some((id, p, parsed))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Every action, user files first replacing built-ins, sorted by group then label.
pub fn list(dir: &Path, hidden: &[String]) -> Vec<ActionInfo> {
    let mut out: Vec<ActionInfo> = Vec::new();
    for (id, path, parsed) in user_files(dir) {
        let is_builtin = BUILTINS.iter().any(|b| b.0 == id);
        let (def, error) = match parsed {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(e)),
        };
        let mut problems = def.as_ref().map(validate).unwrap_or_default();
        if !valid_id(&id) {
            problems.push(format!(
                "the file name {id}.toml must be lowercase letters, digits and hyphens"
            ));
        }
        out.push(ActionInfo {
            source: if is_builtin { "override" } else { "user" }.into(),
            path: Some(path.to_string_lossy().into_owned()),
            hidden: hidden.contains(&id),
            id,
            def,
            error,
            problems,
        });
    }
    for (id, text) in BUILTINS {
        if out.iter().any(|a| a.id == *id) {
            continue;
        }
        let (def, error) = match from_toml(text) {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(e)),
        };
        out.push(ActionInfo {
            id: id.to_string(),
            source: "builtin".into(),
            path: None,
            hidden: hidden.iter().any(|h| h == id),
            def,
            error,
            problems: Vec::new(),
        });
    }
    out.sort_by(|a, b| {
        let key = |x: &ActionInfo| {
            x.def
                .as_ref()
                .map(|d| (d.group.to_lowercase(), d.label.to_lowercase()))
                .unwrap_or_default()
        };
        key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// The action that runs for `id` (a user file wins), if it parses and validates.
pub fn get(dir: &Path, id: &str) -> CmdResult<ActionDef> {
    if !valid_id(id) {
        return Err(CmdError::invalid(format!("invalid action id {id:?}")));
    }
    let def = match std::fs::read(file_of(dir, id)) {
        Ok(b) => from_toml(&String::from_utf8_lossy(&b))
            .map_err(|e| CmdError::invalid(format!("{id}.toml: {e}")))?,
        Err(_) => {
            builtin(id).ok_or_else(|| CmdError::not_found(format!("no action named {id}")))?
        }
    };
    let problems = validate(&def);
    if !problems.is_empty() {
        return Err(CmdError::invalid(format!("{id}: {}", problems.join("; "))));
    }
    Ok(def)
}

/// Saves `def` as `<id>.toml`. `previous` is the id it was opened under: renaming removes the
/// old file; a new action may not take an id that is already used.
pub fn save(
    dir: &Path,
    backups: &Path,
    id: &str,
    def: &ActionDef,
    previous: Option<&str>,
) -> CmdResult<()> {
    if !valid_id(id) {
        return Err(CmdError::invalid(
            "the id must be lowercase letters, digits and hyphens",
        ));
    }
    let problems = validate(def);
    if !problems.is_empty() {
        return Err(CmdError::invalid(problems.join("; ")));
    }
    let path = file_of(dir, id);
    let taken = path.exists() || BUILTINS.iter().any(|b| b.0 == id);
    if taken && previous != Some(id) {
        return Err(CmdError::invalid(format!(
            "an action called {id} already exists; pick another id"
        )));
    }
    std::fs::create_dir_all(dir)?;
    let text = to_toml(def).map_err(CmdError::Io)?;
    if path.exists() {
        crate::util::fs::backup_file(&path, backups, "saving the action")?;
    }
    crate::util::fs::write_atomic(&path, text.as_bytes())?;
    if let Some(old) = previous.filter(|p| *p != id && valid_id(p)) {
        let old_path = file_of(dir, old);
        if old_path.is_file() {
            crate::util::fs::backup_file(&old_path, backups, "renaming the action")?;
            std::fs::remove_file(old_path)?;
        }
    }
    Ok(())
}

/// Deletes the user file for `id` (backed up first). For an edited built-in this restores it.
pub fn delete(dir: &Path, backups: &Path, id: &str) -> CmdResult<()> {
    if !valid_id(id) {
        return Err(CmdError::invalid(format!("invalid action id {id:?}")));
    }
    let path = file_of(dir, id);
    if !path.is_file() {
        return Err(CmdError::not_found(if BUILTINS.iter().any(|b| b.0 == id) {
            format!("{id} is built in; hide it instead")
        } else {
            format!("no action file {id}.toml")
        }));
    }
    crate::util::fs::backup_file(&path, backups, "deleting the action")?;
    std::fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_parses_and_validates() {
        for (id, text) in BUILTINS {
            let def = from_toml(text).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(validate(&def).is_empty(), "{id}: {:?}", validate(&def));
            assert!(valid_id(id));
        }
    }

    #[test]
    fn user_files_override_builtins_and_delete_restores() {
        let home = tempfile::tempdir().unwrap();
        let (dir, backups) = (home.path().join("actions"), home.path().join("backups"));
        let mut def = builtin("laravel-migrate").unwrap();
        def.label = "My migrate".into();
        assert!(
            save(&dir, &backups, "laravel-migrate", &def, None).is_err(),
            "a new action cannot take a built-in id"
        );
        save(
            &dir,
            &backups,
            "laravel-migrate",
            &def,
            Some("laravel-migrate"),
        )
        .unwrap();
        let all = list(&dir, &[]);
        let m = all.iter().find(|a| a.id == "laravel-migrate").unwrap();
        assert_eq!(
            (m.source.as_str(), m.def.as_ref().unwrap().label.as_str()),
            ("override", "My migrate")
        );
        assert_eq!(get(&dir, "laravel-migrate").unwrap().label, "My migrate");
        delete(&dir, &backups, "laravel-migrate").unwrap();
        assert_ne!(get(&dir, "laravel-migrate").unwrap().label, "My migrate");
        assert!(delete(&dir, &backups, "laravel-migrate").is_err());
    }

    #[test]
    fn rename_moves_the_file_and_broken_files_are_listed() {
        let home = tempfile::tempdir().unwrap();
        let (dir, backups) = (home.path().join("actions"), home.path().join("backups"));
        let def = from_toml("label = \"Hi\"\n[[steps]]\nrun = \"echo hi\"").unwrap();
        save(&dir, &backups, "hi", &def, None).unwrap();
        assert!(save(&dir, &backups, "hi", &def, None).is_err(), "taken");
        save(&dir, &backups, "hello", &def, Some("hi")).unwrap();
        assert!(!dir.join("hi.toml").exists() && dir.join("hello.toml").exists());
        std::fs::write(dir.join("broken.toml"), "label = ").unwrap();
        let b = list(&dir, &[])
            .into_iter()
            .find(|a| a.id == "broken")
            .unwrap();
        assert!(b.def.is_none() && b.error.is_some());
        assert!(get(&dir, "broken").is_err());
        let bad = ActionDef {
            label: "x".into(),
            ..Default::default()
        };
        assert!(save(&dir, &backups, "x", &bad, None).is_err(), "no steps");
    }
}
