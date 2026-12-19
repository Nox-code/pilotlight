//! How Apache loads PHP, and keeping that in step with Pilotlight's per-site PHP.
//!
//! Pilotlight runs PHP under Apache through mod_fcgid: Laragon's `etc\apache2\fcgid.conf` or the
//! standalone `etc\pilotlight\apache-php.conf`. Two things can quietly defeat that:
//!
//! - **mod_php.** Laragon's own Apache can load PHP through `etc\apache2\mod_php.conf` instead
//!   (`LoadModule php_module ...php8apache2_4.dll`). That needs a thread-safe PHP build, loads a
//!   single PHP for the whole server, and is a file Pilotlight's PHP switch does not touch. So a
//!   switch changes nothing Apache serves, per-site PHP is ignored, and deleting the old folder
//!   stops Apache from starting. Pilotlight detects it and offers to use fcgid.conf instead;
//!   nothing is changed until the person agrees.
//! - **Include order.** A site pinned to its own PHP gets `<IfModule fcgid_module>` lines in its
//!   vhost. Apache evaluates `<IfModule>` while it reads the file, so the vhosts must be included
//!   after the file that loads mod_fcgid, or the pinned lines are silently skipped.

use std::path::{Path, PathBuf};

use crate::php::apache_include::include_arg;
use crate::util::paths::same_path;

/// `{root}\etc\apache2\mod_php.conf` (Laragon).
pub fn mod_php_path(root: &Path) -> PathBuf {
    root.join("etc").join("apache2").join("mod_php.conf")
}

/// `{root}\etc\apache2\sites-enabled\*.conf` (Laragon's vhosts).
pub fn laragon_sites_glob(root: &Path) -> PathBuf {
    root.join("etc")
        .join("apache2")
        .join("sites-enabled")
        .join("*.conf")
}

/// The DLL mod_php loads from a thread-safe PHP build. Non-thread-safe builds (the ones Setup
/// installs) do not have it.
pub fn has_apache_module(php_dir: &Path) -> bool {
    ["php8apache2_4.dll", "php7apache2_4.dll"]
        .iter()
        .any(|d| php_dir.join(d).is_file())
}

/// Index of the first active (not commented) Include/IncludeOptional line naming `path`.
fn include_line(lines: &[&str], path: &str) -> Option<usize> {
    lines
        .iter()
        .position(|l| include_arg(l).is_some_and(|a| same_path(&a, path)))
}

/// Whether `conf` (httpd.conf) actively includes `path`.
pub fn includes(conf: &str, path: &Path) -> bool {
    let lines: Vec<&str> = conf.lines().collect();
    include_line(&lines, &path.to_string_lossy()).is_some()
}

/// The PHP folder (under `{root}/bin/php/`) a mod_php.conf loads, if it names one.
pub fn mod_php_folder(mod_php: &str, root: &Path) -> Option<String> {
    let php_root = crate::ops::win_path(&crate::php::discover::php_root(root));
    crate::php::hooks::current(mod_php, &php_root)
}

/// Moves the include of `php_conf` to just before the first include of `sites` when it comes
/// after it (pure). `None` when there is nothing to move: already in order, or either line
/// missing. Every other line is kept as it is.
pub fn php_before_sites(conf: &str, php_conf: &Path, sites: &Path) -> Option<String> {
    let eol = if conf.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = conf.lines().collect();
    let php = include_line(&lines, &php_conf.to_string_lossy())?;
    let site = include_line(&lines, &sites.to_string_lossy())?;
    if php < site {
        return None;
    }
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        if i == site {
            out.push(lines[php]);
        }
        if i != php {
            out.push(l);
        }
    }
    let mut s = out.join(eol);
    if conf.ends_with('\n') {
        s.push_str(eol);
    }
    Some(s)
}

/// Swaps the active include of `mod_php` for an include of `fcgid` (pure), keeping the
/// directive and quoting, and puts it before the include of `sites` when there is one. `None`
/// when `conf` does not include `mod_php`.
pub fn swap_to_fcgid(conf: &str, mod_php: &Path, fcgid: &Path, sites: &Path) -> Option<String> {
    let lines: Vec<&str> = conf.lines().collect();
    let at = include_line(&lines, &mod_php.to_string_lossy())?;
    let old = lines[at];
    let indent = &old[..old.len() - old.trim_start().len()];
    let word = old.split_whitespace().next().unwrap_or("Include");
    let new_line = format!(
        "{indent}{word} \"{}\"",
        fcgid.to_string_lossy().replace('\\', "/")
    );
    let eol = if conf.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    out[at] = new_line;
    let mut s = out.join(eol);
    if conf.ends_with('\n') {
        s.push_str(eol);
    }
    Some(php_before_sites(&s, fcgid, sites).unwrap_or(s))
}

/// IO: what Laragon's Apache does with mod_php, when `main_config` includes Laragon's
/// mod_php.conf. `None` when it does not (or cannot be read).
pub fn detect(root: &Path, main_config: &Path) -> Option<crate::types::ApacheModPhp> {
    let conf = std::fs::read_to_string(main_config).ok()?;
    let mod_php = mod_php_path(root);
    if !includes(&conf, &mod_php) {
        return None;
    }
    let folder = std::fs::read_to_string(&mod_php)
        .ok()
        .and_then(|t| mod_php_folder(&t, root));
    let loadable = folder
        .as_ref()
        .is_some_and(|f| has_apache_module(&crate::php::discover::php_root(root).join(f)));
    let fcgid = crate::php::fcgid::fcgid_path(root);
    Some(crate::types::ApacheModPhp {
        main_config: main_config.to_string_lossy().into_owned(),
        mod_php_conf: mod_php.to_string_lossy().into_owned(),
        folder,
        loadable,
        fcgid_conf: fcgid
            .is_file()
            .then(|| fcgid.to_string_lossy().into_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "C:\\laragon";

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// The tail of an httpd.conf as Pilotlight's Setup wrote it for Laragon before this fix.
    const PILOTLIGHT_LARAGON: &str = "ServerName localhost\r\n\r\n# Added by Pilotlight: Laragon's shared Apache config\r\nIncludeOptional \"C:/laragon/etc/apache2/alias/*.conf\"\r\nIncludeOptional \"C:/laragon/etc/apache2/sites-enabled/*.conf\"\r\nInclude \"C:/laragon/etc/apache2/fcgid.conf\"\r\n";

    /// Laragon's own Apache running PHP through mod_php.
    const LARAGON_MOD_PHP: &str = "ServerName localhost\r\nIncludeOptional \"C:/laragon/etc/apache2/alias/*.conf\"\r\nIncludeOptional \"C:/laragon/etc/apache2/sites-enabled/*.conf\"\r\n#Include \"C:/laragon/etc/apache2/fcgid.conf\"\r\nInclude \"C:/laragon/etc/apache2/mod_php.conf\"\r\n";

    fn sites() -> PathBuf {
        laragon_sites_glob(&p(ROOT))
    }

    fn fcgid() -> PathBuf {
        crate::php::fcgid::fcgid_path(&p(ROOT))
    }

    #[test]
    fn fcgid_moves_above_the_vhosts() {
        let out = php_before_sites(PILOTLIGHT_LARAGON, &fcgid(), &sites()).unwrap();
        assert_eq!(
            out,
            "ServerName localhost\r\n\r\n# Added by Pilotlight: Laragon's shared Apache config\r\nIncludeOptional \"C:/laragon/etc/apache2/alias/*.conf\"\r\nInclude \"C:/laragon/etc/apache2/fcgid.conf\"\r\nIncludeOptional \"C:/laragon/etc/apache2/sites-enabled/*.conf\"\r\n"
        );
        // already in order: nothing to do
        assert_eq!(php_before_sites(&out, &fcgid(), &sites()), None);
    }

    #[test]
    fn nothing_moves_without_both_lines() {
        assert_eq!(php_before_sites("Listen 80\n", &fcgid(), &sites()), None);
        // a commented fcgid include is not an include
        assert_eq!(php_before_sites(LARAGON_MOD_PHP, &fcgid(), &sites()), None);
    }

    #[test]
    fn lf_files_stay_lf() {
        let conf = PILOTLIGHT_LARAGON.replace("\r\n", "\n");
        let out = php_before_sites(&conf, &fcgid(), &sites()).unwrap();
        assert!(!out.contains('\r'));
        assert!(out.ends_with("sites-enabled/*.conf\"\n"));
    }

    #[test]
    fn mod_php_is_detected_and_swapped_for_fcgid() {
        let mp = mod_php_path(&p(ROOT));
        assert!(includes(LARAGON_MOD_PHP, &mp));
        assert!(!includes(LARAGON_MOD_PHP, &fcgid()));
        assert!(!includes(PILOTLIGHT_LARAGON, &mp));
        let out = swap_to_fcgid(LARAGON_MOD_PHP, &mp, &fcgid(), &sites()).unwrap();
        assert!(!includes(&out, &mp));
        assert!(includes(&out, &fcgid()));
        // the commented line is left alone, and fcgid now loads before the vhosts
        assert!(out.contains("#Include \"C:/laragon/etc/apache2/fcgid.conf\"\r\n"));
        let at = |s: &str| out.find(s).unwrap();
        assert!(at("\r\nInclude \"C:/laragon/etc/apache2/fcgid.conf\"") < at("sites-enabled"));
        assert_eq!(
            swap_to_fcgid(PILOTLIGHT_LARAGON, &mp, &fcgid(), &sites()),
            None
        );
    }

    #[test]
    fn the_folder_mod_php_loads() {
        let conf = "LoadModule php_module \"C:/laragon/bin/php/php-8.1.10-Win32-vs16-x64/php8apache2_4.dll\"\r\nPHPIniDir \"C:/laragon/bin/php/php-8.1.10-Win32-vs16-x64\"\r\n";
        assert_eq!(
            mod_php_folder(conf, &p(ROOT)).as_deref(),
            Some("php-8.1.10-Win32-vs16-x64")
        );
        assert_eq!(mod_php_folder("# empty\r\n", &p(ROOT)), None);
    }

    #[test]
    fn only_thread_safe_builds_have_the_apache_module() {
        let d = tempfile::tempdir().unwrap();
        assert!(!has_apache_module(d.path()));
        std::fs::write(d.path().join("php8apache2_4.dll"), "").unwrap();
        assert!(has_apache_module(d.path()));
    }
}
