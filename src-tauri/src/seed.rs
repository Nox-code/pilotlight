//! Embeds `defaults/` (services, scripts, templates) with `include_str!` and seeds each target
//! directory only if it does not exist yet, so user edits (and deletions of single files) stick.

use std::io;
use std::path::Path;

use crate::config::AppPaths;

pub const SERVICES: &[(&str, &str)] = &[
    ("apache.toml", include_str!("../defaults/services/apache.toml")),
    ("mysql.toml", include_str!("../defaults/services/mysql.toml")),
    ("nginx.toml", include_str!("../defaults/services/nginx.toml")),
    ("redis.toml", include_str!("../defaults/services/redis.toml")),
    ("memcached.toml", include_str!("../defaults/services/memcached.toml")),
    ("mailpit.toml", include_str!("../defaults/services/mailpit.toml")),
];

pub const SCRIPTS: &[(&str, &str)] = &[("hello-kiln.ps1", include_str!("../defaults/scripts/hello-kiln.ps1"))];

pub const TEMPLATES: &[(&str, &str)] = &[("apache-php.conf.tpl", include_str!("../defaults/templates/apache-php.conf.tpl"))];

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

/// Seeds services, scripts and templates (each only if its directory is missing).
pub fn seed_defaults(paths: &AppPaths) -> io::Result<()> {
    seed_dir(&paths.services, SERVICES)?;
    seed_dir(&paths.scripts, SCRIPTS)?;
    seed_dir(&paths.templates, TEMPLATES)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_missing_dirs_once() {
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed_defaults(&paths).unwrap();
        assert!(paths.services.join("apache.toml").is_file());
        assert!(paths.scripts.join("hello-kiln.ps1").is_file());
        assert!(paths.templates.join("apache-php.conf.tpl").is_file());
        assert_eq!(std::fs::read_dir(&paths.services).unwrap().count(), SERVICES.len());

        // user deletes a file and edits another: a second run changes nothing
        std::fs::remove_file(paths.services.join("nginx.toml")).unwrap();
        std::fs::write(paths.services.join("redis.toml"), "# mine").unwrap();
        seed_defaults(&paths).unwrap();
        assert!(!paths.services.join("nginx.toml").exists());
        assert_eq!(std::fs::read_to_string(paths.services.join("redis.toml")).unwrap(), "# mine");
    }
}
