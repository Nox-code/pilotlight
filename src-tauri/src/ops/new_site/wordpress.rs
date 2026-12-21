//! The WordPress template: download (checksummed), wp-config.php with fresh salts, and the
//! front-controller .htaccess.

use super::*;

pub(super) const WP_VERSION_CHECK: &str = "https://api.wordpress.org/core/version-check/1.7/";

/// The newest WordPress release from wordpress.org's version check: (version, zip URL). Pure.
pub fn parse_wp_offer(json: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let offer = v.get("offers")?.as_array()?.first()?;
    let version = offer.get("version")?.as_str()?.to_string();
    let url = offer
        .get("packages")
        .and_then(|p| p.get("full"))
        .or_else(|| offer.get("download"))?
        .as_str()?
        .to_string();
    (url.starts_with("https://") && url.ends_with(".zip")).then_some((version, url))
}

/// The hex digest at the start of a `.sha1` file, if it is one. Pure.
pub fn parse_sha1(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?;
    (h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| h.to_ascii_lowercase())
}

/// A PHP single-quoted string literal. Pure.
pub fn php_quote(v: &str) -> String {
    format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// 64 random characters for WordPress's keys and salts (no quotes or backslashes).
pub(super) fn wp_salt() -> CmdResult<String> {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#$%^&*()-_[]{}<>~+=,.;:/?|";
    let mut bytes = [0u8; 64];
    getrandom::fill(&mut bytes).map_err(|e| {
        CmdError::Io(format!(
            "Windows gave no random bytes for the WordPress keys: {e}"
        ))
    })?;
    Ok(bytes
        .iter()
        .map(|b| SET[*b as usize % SET.len()] as char)
        .collect())
}

/// `wp-config.php` from WordPress's `wp-config-sample.php` (pure apart from `salt`): the database
/// settings, fresh keys and salts, and `WP_ENVIRONMENT_TYPE` local. Line endings are kept.
pub fn wp_config(
    sample: &str,
    db: &str,
    user: &str,
    password: &str,
    host: &str,
    salt: &mut dyn FnMut() -> String,
) -> Result<String, String> {
    let mut out = sample.to_string();
    for (placeholder, value) in [
        ("'database_name_here'", db),
        ("'username_here'", user),
        ("'password_here'", password),
    ] {
        if !out.contains(placeholder) {
            return Err(format!("wp-config-sample.php has no {placeholder}"));
        }
        out = out.replacen(placeholder, &php_quote(value), 1);
    }
    out = out.replacen(
        "define( 'DB_HOST', 'localhost' );",
        &format!("define( 'DB_HOST', {} );", php_quote(host)),
        1,
    );
    while let Some(i) = out.find("'put your unique phrase here'") {
        out.replace_range(
            i..i + "'put your unique phrase here'".len(),
            &php_quote(&salt()),
        );
    }
    if let Some(i) = out.find("/* That's all, stop editing!") {
        let nl = if sample.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        out.insert_str(
            i,
            &format!("define( 'WP_ENVIRONMENT_TYPE', 'local' );{nl}{nl}"),
        );
    }
    Ok(out)
}

/// A front controller `.htaccess` for Apache (Symfony's skeleton ships none).
pub(super) const FRONT_CONTROLLER_HTACCESS: &str = "# Written by Pilotlight: send everything that is not a file to index.php\r\n<IfModule mod_rewrite.c>\r\n    RewriteEngine On\r\n    RewriteCond %{REQUEST_FILENAME} !-f\r\n    RewriteRule ^ index.php [QSA,L]\r\n</IfModule>\r\n";

/// Downloads WordPress into `path` (which must not exist): version check, zip with its SHA-1,
/// one atomic extract. Returns the version.
pub(super) fn fetch_wordpress(
    state: &AppState,
    run: &mut Runner,
    path: &Path,
) -> CmdResult<String> {
    use crate::install::{catalog::Layout, download};
    run.step("Finding the latest WordPress");
    let (version, url) =
        parse_wp_offer(&download::get_text(WP_VERSION_CHECK)?).ok_or_else(|| {
            CmdError::Io(
                "wordpress.org's version check answered something Pilotlight could not read".into(),
            )
        })?;
    let sha1 = parse_sha1(&download::get_text(&format!("{url}.sha1"))?)
        .ok_or_else(|| CmdError::Io(format!("no SHA-1 for {url}")))?;
    run.step(&format!("Downloading WordPress {version}"));
    run.line(&url);
    let downloads = state.paths.home.join("downloads");
    let zip = downloads.join(format!("wordpress-{version}.zip"));
    let mut last = 0u64;
    let result = download::download(
        &url,
        &zip,
        &download::Expect::Sha1(sha1),
        &CANCEL,
        &mut |done, total| {
            let mb = done / (1024 * 1024);
            if mb >= last + 5 || total == Some(done) {
                last = mb;
                run.line(&match total {
                    Some(t) => format!("{mb} of {} MB", t / (1024 * 1024)),
                    None => format!("{mb} MB"),
                });
            }
        },
    );
    if let Err(e) = result {
        return Err(match e {
            CmdError::Cancelled(_) => CmdError::Cancelled("the new site was cancelled".into()),
            other => other,
        });
    }
    run.line("SHA-1 matches.");
    run.step("Unpacking WordPress");
    let n = crate::install::extract::extract(&zip, path, &Layout::StripTop, false);
    let _ = std::fs::remove_file(&zip);
    run.line(&format!("{} files", n?));
    Ok(version)
}

/// The MySQL database and `wp-config.php` for a freshly unpacked WordPress. A database that
/// cannot be created is a warning (WordPress's install page says so too); everything else fails.
pub(super) fn configure_wordpress(
    state: &AppState,
    run: &mut Runner,
    name: &str,
    path: &Path,
    warnings: &mut Vec<String>,
) -> CmdResult<()> {
    let db = name.replace('-', "_");
    let login = mysql::login(state);
    let (client, port) = mysql::client(state)
        .ok_or_else(|| CmdError::not_found("no MySQL client (mysql.exe) is configured"))?;
    run.step(&format!("Creating the MySQL database {db}"));
    let sql = format!(
        "CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    );
    if !run.run(&mut mysql::cmd(&client, port, &login, &sql))? {
        warnings.push(format!("the MySQL database {db} could not be created; create it on the Databases page, then open the site"));
    }
    run.step("Writing wp-config.php");
    let sample = std::fs::read_to_string(path.join("wp-config-sample.php"))
        .map_err(|e| CmdError::Io(format!("cannot read wp-config-sample.php: {e}")))?;
    let mut salts = (0..8).map(|_| wp_salt()).collect::<CmdResult<Vec<_>>>()?;
    let text = wp_config(
        &sample,
        &db,
        &login.0,
        &login.1,
        &format!("127.0.0.1:{port}"),
        &mut || salts.pop().unwrap_or_default(),
    )
    .map_err(CmdError::Io)?;
    crate::util::fs::write_atomic(&path.join("wp-config.php"), text.as_bytes())?;
    run.line(&win_path(&path.join("wp-config.php")));
    Ok(())
}
