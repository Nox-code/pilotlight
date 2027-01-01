//! Embeds `defaults/` (services, scripts, templates) with `include_str!` and seeds each target
//! directory only if it does not exist yet, so user edits (and deletions of single files) stick.

use std::io;
use std::path::Path;

use crate::config::AppPaths;

pub const SERVICES: &[(&str, &str)] = &[
    (
        "apache.toml",
        include_str!("../defaults/services/apache.toml"),
    ),
    (
        "mysql.toml",
        include_str!("../defaults/services/mysql.toml"),
    ),
    (
        "nginx.toml",
        include_str!("../defaults/services/nginx.toml"),
    ),
    (
        "redis.toml",
        include_str!("../defaults/services/redis.toml"),
    ),
    (
        "memcached.toml",
        include_str!("../defaults/services/memcached.toml"),
    ),
    (
        "mailpit.toml",
        include_str!("../defaults/services/mailpit.toml"),
    ),
    (
        "php-fcgi.toml",
        include_str!("../defaults/services/php-fcgi.toml"),
    ),
    (
        "postgresql.toml",
        include_str!("../defaults/services/postgresql.toml"),
    ),
];

/// Records which default files a folder has already been given, so files added to Pilotlight later
/// are seeded into existing homes while files the user deleted stay deleted.
pub const SEEDED_MARKER: &str = ".pilotlight-seeded";

/// What a folder seeded before the marker existed had: the first release's defaults.
const SEEDED_BEFORE_MARKER: &[&str] = &[
    "apache.toml",
    "mysql.toml",
    "nginx.toml",
    "redis.toml",
    "memcached.toml",
    "mailpit.toml",
    "hello-pilotlight.ps1",
    "apache-php.conf.tpl",
];

/// Writes defaults this folder has never been given (pure apart from the files). Returns them.
pub fn seed_new(dir: &Path, files: &[(&str, &str)]) -> io::Result<Vec<String>> {
    let marker = dir.join(SEEDED_MARKER);
    let mut given: Vec<String> = match std::fs::read_to_string(&marker) {
        Ok(t) => t
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
        Err(_) => SEEDED_BEFORE_MARKER.iter().map(|s| s.to_string()).collect(),
    };
    let mut added = Vec::new();
    for (name, content) in files {
        if given.iter().any(|g| g == name) {
            continue;
        }
        let path = dir.join(name);
        if !path.exists() {
            std::fs::write(&path, content)?;
            added.push(name.to_string());
        }
        given.push(name.to_string());
    }
    let text = given.join("\n") + "\n";
    if std::fs::read_to_string(&marker).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&marker, text)?;
    }
    Ok(added)
}

pub const SCRIPTS: &[(&str, &str)] = &[(
    "hello-pilotlight.ps1",
    include_str!("../defaults/scripts/hello-pilotlight.ps1"),
)];

pub const TEMPLATES: &[(&str, &str)] = &[(
    "apache-php.conf.tpl",
    include_str!("../defaults/templates/apache-php.conf.tpl"),
)];

/// Writes `files` into `dir` if `dir` does not exist. Returns true if it seeded.
pub fn seed_dir(dir: &Path, files: &[(&str, &str)]) -> io::Result<bool> {
    if dir.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    for (name, content) in files {
        std::fs::write(dir.join(name), content)?;
    }
    Ok(true)
}

/// Earlier shipped versions of seeded files: `(file name, old contents)`. A seeded file still
/// equal to one of these (line endings ignored) was never edited, so it is upgraded to the
/// current default.
pub const SUPERSEDED: &[(&str, &str)] = &[
    // v1 lacked `Options +ExecCGI`, so Apache answered 403 for every .php in standalone mode
    (
        "apache-php.conf.tpl",
        include_str!("../defaults/legacy/apache-php.conf.v1.tpl"),
    ),
    // v1 only knew MySQL's shutdown event, so MariaDB was killed instead of shut down
    (
        "mysql.toml",
        include_str!("../defaults/legacy/mysql.v1.toml"),
    ),
    // v1 was an unused placeholder: tcp health, no graceful stop, no access log
    (
        "nginx.toml",
        include_str!("../defaults/legacy/nginx.v1.toml"),
    ),
    // v1 described a single php-cgi process; the pool comment is the only change
    (
        "php-fcgi.toml",
        include_str!("../defaults/legacy/php-fcgi.v1.toml"),
    ),
];

/// Same content, ignoring line endings, trailing spaces and blank lines (pure).
fn same_text(a: &str, b: &str) -> bool {
    let lines = |s: &str| {
        s.lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    lines(a) == lines(b)
}

/// Replaces files in `dir` that still hold a superseded default with the current one (backup
/// first). Edited files are left alone. Returns the names it upgraded.
pub fn upgrade_untouched(
    dir: &Path,
    files: &[(&str, &str)],
    superseded: &[(&str, &str)],
    backups: &Path,
) -> Vec<String> {
    let mut done = Vec::new();
    for (name, current) in files {
        let path = dir.join(name);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if same_text(&text, current)
            || !superseded
                .iter()
                .any(|(n, old)| n == name && same_text(&text, old))
        {
            continue;
        }
        if crate::util::fs::backup_file(&path, backups, "a Pilotlight update").is_ok()
            && crate::util::fs::write_atomic(&path, current.as_bytes()).is_ok()
        {
            done.push(name.to_string());
        }
    }
    done
}

/// Seeds services, scripts and templates (a missing folder gets every default), adds defaults
/// that are new since the folder was seeded, and upgrades seeded files that were never edited.
pub fn seed_defaults(paths: &AppPaths) -> io::Result<()> {
    for (dir, files) in [
        (&paths.services, SERVICES),
        (&paths.scripts, SCRIPTS),
        (&paths.templates, TEMPLATES),
    ] {
        if !seed_dir(dir, files)? {
            for name in upgrade_untouched(dir, files, SUPERSEDED, &paths.backups) {
                log::info!(
                    "upgraded {} to the current default (it was unedited)",
                    dir.join(name).display()
                );
            }
        }
        for name in seed_new(dir, files)? {
            log::info!("added the new default {}", dir.join(name).display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_defaults_reach_old_homes_but_deleted_files_stay_deleted() {
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        // a home seeded by the first release: no marker, no php-fcgi.toml, redis deleted
        std::fs::create_dir_all(&paths.services).unwrap();
        for (n, c) in SERVICES
            .iter()
            .filter(|(n, _)| SEEDED_BEFORE_MARKER.contains(n) && *n != "redis.toml")
        {
            std::fs::write(paths.services.join(n), c).unwrap();
        }
        seed_defaults(&paths).unwrap();
        assert!(
            paths.services.join("php-fcgi.toml").is_file(),
            "new default added"
        );
        assert!(
            !paths.services.join("redis.toml").exists(),
            "deleted default stays deleted"
        );
        // the user deletes the new one too: it is not brought back
        std::fs::remove_file(paths.services.join("php-fcgi.toml")).unwrap();
        seed_defaults(&paths).unwrap();
        assert!(!paths.services.join("php-fcgi.toml").exists());
        let marker = std::fs::read_to_string(paths.services.join(SEEDED_MARKER)).unwrap();
        assert!(marker.contains("php-fcgi.toml") && marker.contains("redis.toml"));
    }

    #[test]
    fn untouched_old_template_is_upgraded_and_edited_one_kept() {
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed_defaults(&paths).unwrap();
        let tpl = paths.templates.join("apache-php.conf.tpl");
        // an old seeded copy, CRLF on disk
        std::fs::write(
            &tpl,
            SUPERSEDED[0].1.replace("\r\n", "\n").replace('\n', "\r\n"),
        )
        .unwrap();
        seed_defaults(&paths).unwrap();
        let now = std::fs::read_to_string(&tpl).unwrap();
        assert!(now.contains("Options +ExecCGI"), "upgraded");
        let backed_up = std::fs::read_dir(&paths.backups)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name() != crate::util::fs::BACKUP_INDEX)
            .count();
        assert_eq!(backed_up, 1, "backed up first");
        // an edited copy stays
        std::fs::write(&tpl, format!("{}\n# mine\n", SUPERSEDED[0].1)).unwrap();
        seed_defaults(&paths).unwrap();
        assert!(std::fs::read_to_string(&tpl).unwrap().ends_with("# mine\n"));
    }

    #[test]
    fn seeds_missing_dirs_once() {
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed_defaults(&paths).unwrap();
        assert!(paths.services.join("apache.toml").is_file());
        assert!(paths.scripts.join("hello-pilotlight.ps1").is_file());
        assert!(paths.templates.join("apache-php.conf.tpl").is_file());
        let tomls = std::fs::read_dir(&paths.services)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
            .count();
        assert_eq!(tomls, SERVICES.len());
        assert!(paths.services.join(SEEDED_MARKER).is_file());

        // user deletes a file and edits another: a second run changes nothing
        std::fs::remove_file(paths.services.join("nginx.toml")).unwrap();
        std::fs::write(paths.services.join("redis.toml"), "# mine").unwrap();
        seed_defaults(&paths).unwrap();
        assert!(!paths.services.join("nginx.toml").exists());
        assert_eq!(
            std::fs::read_to_string(paths.services.join("redis.toml")).unwrap(),
            "# mine"
        );
    }
}
