//! Laravel helpers for a site: run `php artisan ...` with the site's PHP (captured output, in a
//! Job, with a timeout), and read / fix `APP_URL` in its `.env`.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::ArtisanResult;

/// Long enough for `migrate` on a big schema; interactive commands get no stdin and give up.
const TIMEOUT: Duration = Duration::from_secs(300);
/// Output kept for the UI (the tail).
const MAX_OUTPUT: usize = 64 * 1024;

/// Splits a typed artisan command line into arguments (pure): whitespace separates, double
/// quotes group. A leading `php artisan` / `artisan` is dropped.
pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    if out.first().is_some_and(|a| a.eq_ignore_ascii_case("php"))
        && out.get(1).is_some_and(|a| a == "artisan")
    {
        out.drain(..2);
    } else if out.first().is_some_and(|a| a == "artisan") {
        out.remove(0);
    }
    out
}

/// Value of `key` in .env text (pure): last assignment wins, quotes stripped, inline `#` comments
/// on unquoted values dropped.
pub fn env_value(text: &str, key: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let t = line.trim_start();
        let t = t.strip_prefix("export ").unwrap_or(t);
        let Some((k, v)) = t.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let v = v.trim();
        let v = if let Some(q) = v.strip_prefix('"').and_then(|r| r.split_once('"')) {
            q.0.to_string()
        } else if let Some(q) = v.strip_prefix('\'').and_then(|r| r.split_once('\'')) {
            q.0.to_string()
        } else {
            v.split(" #").next().unwrap_or("").trim().to_string()
        };
        found = Some(v);
    }
    found
}

/// Sets `key=value` in .env text (pure): replaces the last assignment in place, else appends.
/// Line endings are kept.
pub fn set_env_value(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let is_key = |l: &str| {
        l.trim_start()
            .split_once('=')
            .is_some_and(|(k, _)| k.trim() == key)
    };
    let eol = if text.contains("\r\n") || !text.contains('\n') {
        "\r\n"
    } else {
        "\n"
    };
    match lines.iter().rposition(|l| is_key(l)) {
        Some(i) => {
            let ending = if lines[i].ends_with("\r\n") {
                "\r\n"
            } else if lines[i].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            lines[i] = format!("{key}={value}{ending}");
        }
        None => {
            if lines.last().is_some_and(|l| !l.ends_with('\n')) {
                lines.push(eol.to_string());
            }
            lines.push(format!("{key}={value}{eol}"));
        }
    }
    lines.concat()
}

/// Whether an APP_URL points at `domain` (http or https, optional trailing slash, default port).
pub fn app_url_matches(url: &str, domain: &str) -> bool {
    let u = url.trim().trim_end_matches('/').to_ascii_lowercase();
    let host = u
        .strip_prefix("http://")
        .or_else(|| u.strip_prefix("https://"));
    host.is_some_and(|h| h == domain || h == format!("{domain}:80") || h == format!("{domain}:443"))
}

pub fn read_env(site: &Path) -> Option<String> {
    std::fs::read(site.join(".env"))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Rewrites APP_URL in the site's .env to `url` (backup into Pilotlight's backups first).
pub fn fix_app_url(state: &AppState, site: &str, url: &str) -> CmdResult<()> {
    let found = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let path = found.path.join(".env");
    let text = read_env(&found.path)
        .ok_or_else(|| CmdError::not_found(format!("{} has no .env", found.path.display())))?;
    crate::util::fs::backup_file(&path, &state.paths.backups, "changing APP_URL")?;
    crate::util::fs::write_atomic(&path, set_env_value(&text, "APP_URL", url).as_bytes())?;
    Ok(())
}

/// Runs `php artisan <args> --no-interaction --no-ansi` in a Laravel site with its PHP.
pub fn run(state: &AppState, site: &str, args: &[String]) -> CmdResult<ArtisanResult> {
    if args.is_empty() {
        return Err(CmdError::invalid("type an artisan command, e.g. migrate"));
    }
    let found = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    if !found.path.join("artisan").is_file() {
        return Err(CmdError::invalid(format!(
            "{} is not a Laravel app (no artisan file)",
            found.domain
        )));
    }
    let php_dir = crate::ops::sites::site_php_dir(state, site)
        .or_else(|| {
            state
                .cfg()
                .versions
                .get("php")
                .map(|v| crate::php::discover::php_root(&state.root()).join(v))
        })
        .ok_or_else(|| CmdError::invalid("no PHP version is selected"))?;
    let php = php_dir.join("php.exe");
    if !php.is_file() {
        return Err(CmdError::not_found(format!("{} not found", php.display())));
    }
    let (path, _) = crate::ops::sites::stack_path(state, &found.path);
    let mut cmd = crate::util::cmd::background(&php);
    cmd.arg("artisan")
        .args(args)
        .args(["--no-interaction", "--no-ansi"])
        .current_dir(&found.path)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let (mut child, job) = crate::services::job::spawn_in_job(&mut cmd)
        .map_err(|e| CmdError::Io(format!("cannot run artisan: {e}")))?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_end(&mut buf);
        }
        buf
    });
    let mut timed_out = false;
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if started.elapsed() > TIMEOUT => {
                job.terminate();
                timed_out = true;
                break child.wait().ok().and_then(|s| s.code());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(CmdError::Io(format!("lost track of artisan: {e}"))),
        }
    };
    job.terminate(); // anything it left behind
    let mut text = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let errs = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).into_owned();
    if !errs.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&errs);
    }
    if timed_out {
        text.push_str(&format!(
            "\n[Pilotlight stopped it after {} minutes]",
            TIMEOUT.as_secs() / 60
        ));
    }
    if text.len() > MAX_OUTPUT {
        let cut = text.len() - MAX_OUTPUT;
        let cut = (cut..text.len())
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(cut);
        text = format!("[...]\n{}", &text[cut..]);
    }
    Ok(ArtisanResult {
        command: format!("php artisan {}", args.join(" ")),
        ok: code == Some(0) && !timed_out,
        code,
        output: text,
        millis: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_a_shell_without_one() {
        assert_eq!(
            split_args("php artisan migrate --seed"),
            ["migrate", "--seed"]
        );
        assert_eq!(
            split_args("artisan make:model \"Blog Post\" -m"),
            ["make:model", "Blog Post", "-m"]
        );
        assert_eq!(split_args("  optimize:clear  "), ["optimize:clear"]);
        assert_eq!(split_args("x \"\""), ["x", ""]);
        assert!(split_args("   ").is_empty());
    }

    #[test]
    fn env_values() {
        let env = "APP_NAME=\"My App\"\r\nAPP_URL=http://localhost # old\r\n#APP_URL=nope\r\nDB=x\r\nAPP_URL='http://ally.test'\r\n";
        assert_eq!(env_value(env, "APP_NAME").as_deref(), Some("My App"));
        assert_eq!(
            env_value(env, "APP_URL").as_deref(),
            Some("http://ally.test"),
            "last wins"
        );
        assert_eq!(
            env_value("APP_URL=http://localhost # c", "APP_URL").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(env_value(env, "MISSING"), None);
    }

    #[test]
    fn set_env_value_replaces_in_place_or_appends() {
        let env = "A=1\r\nAPP_URL=http://localhost\r\nB=2\r\n";
        assert_eq!(
            set_env_value(env, "APP_URL", "http://ally.test"),
            "A=1\r\nAPP_URL=http://ally.test\r\nB=2\r\n"
        );
        assert_eq!(
            set_env_value("A=1\n", "APP_URL", "http://x.test"),
            "A=1\nAPP_URL=http://x.test\n"
        );
        assert_eq!(set_env_value("A=1", "APP_URL", "u"), "A=1\r\nAPP_URL=u\r\n");
    }

    #[test]
    fn app_url_matching() {
        assert!(app_url_matches("http://ally.test", "ally.test"));
        assert!(app_url_matches("https://ally.test/", "ally.test"));
        assert!(app_url_matches("HTTP://Ally.Test:80", "ally.test"));
        assert!(!app_url_matches("http://localhost", "ally.test"));
        assert!(!app_url_matches("http://ally.test.evil", "ally.test"));
        assert!(!app_url_matches("ally.test", "ally.test"));
    }
}
