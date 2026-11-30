//! User scripts (`scripts/*.ps1`): discover (description = first `# ` line) and run
//! (PowerShell inside a job, 5 minute timeout, output logged to `logs/scripts/<name>.log`).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::services::job::spawn_in_job;
use crate::types::{ScriptInfo, ScriptResult};

pub const TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// At most this much of the output is returned to the UI (the tail); the log has all of it.
const MAX_OUTPUT_BYTES: u64 = 256 * 1024;

/// Windows PowerShell by absolute path (never resolved through PATH or the current directory).
fn powershell_exe() -> PathBuf {
    crate::util::win::system_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// The description is the first line that starts with `# ` (a leading BOM is ignored).
pub fn description(text: &str) -> Option<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .find_map(|l| l.trim().strip_prefix("# "))
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
}

/// Every `*.ps1` in `dir`, sorted by name. `name` is the file stem.
pub fn discover(dir: &Path) -> Vec<ScriptInfo> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<ScriptInfo> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ps1")))
        .filter_map(|p| {
            let name = p.file_stem()?.to_string_lossy().into_owned();
            let text = std::fs::read(&p)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            Some(ScriptInfo {
                name,
                path: p.to_string_lossy().into_owned(),
                description: description(&text),
            })
        })
        .collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

/// Runs the discovered script called `name` and waits for it (killing the whole process tree
/// on timeout). `php_dir` becomes `PILOTLIGHT_PHP`.
pub fn run(
    name: &str,
    scripts_dir: &Path,
    logs_dir: &Path,
    root: &Path,
    php_dir: Option<&Path>,
) -> CmdResult<ScriptResult> {
    run_with_timeout(name, scripts_dir, logs_dir, root, php_dir, TIMEOUT)
}

pub fn run_with_timeout(
    name: &str,
    scripts_dir: &Path,
    logs_dir: &Path,
    root: &Path,
    php_dir: Option<&Path>,
    timeout: Duration,
) -> CmdResult<ScriptResult> {
    let script = discover(scripts_dir)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| CmdError::not_found(format!("no script named '{name}'")))?;

    let log_dir = logs_dir.join("scripts");
    std::fs::create_dir_all(&log_dir)?;
    let log_path: PathBuf = log_dir.join(format!("{name}.log"));
    let log = File::create(&log_path)?;
    let log_err = log.try_clone()?;

    let mut cmd = Command::new(powershell_exe());
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&script.path)
    .current_dir(if root.is_dir() { root } else { scripts_dir })
    .env("PILOTLIGHT_ROOT", root)
    .env(
        "PILOTLIGHT_PHP",
        php_dir.map(Path::as_os_str).unwrap_or_default(),
    )
    .stdin(Stdio::null())
    .stdout(Stdio::from(log))
    .stderr(Stdio::from(log_err));

    let started = Instant::now();
    let (mut child, job) = spawn_in_job(&mut cmd)
        .map_err(|e| CmdError::Io(format!("cannot start powershell: {e}")))?;

    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {}
            Err(e) => return Err(CmdError::Io(format!("lost track of the script: {e}"))),
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            job.terminate();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    job.terminate(); // anything the script left behind goes too
    drop(job);

    Ok(ScriptResult {
        name: name.to_string(),
        exit_code,
        timed_out,
        output: read_tail(&log_path, MAX_OUTPUT_BYTES),
        duration_ms: started.elapsed().as_millis() as u64,
        log_path: log_path.to_string_lossy().into_owned(),
    })
}

/// Lossy decode of the last `max` bytes (PowerShell 5.1 writes the OEM code page).
fn read_tail(path: &Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(max))).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_is_first_hash_space_line() {
        assert_eq!(
            description("# Does a thing\nWrite-Host 1").as_deref(),
            Some("Does a thing")
        );
        assert_eq!(
            description("\u{feff}#Requires -Version 5\r\n# Real description  \r\n").as_deref(),
            Some("Real description")
        );
        assert_eq!(description("Write-Host 1\n#nospace\n"), None);
        assert_eq!(description("#\n# \n"), None);
        assert_eq!(description(""), None);
    }

    #[test]
    fn discovers_ps1_files_sorted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("b-script.ps1"), "# Second\n").unwrap();
        std::fs::write(dir.path().join("A-script.ps1"), "Write-Host hi\n").unwrap();
        std::fs::write(dir.path().join("readme.txt"), "# not a script\n").unwrap();
        std::fs::create_dir(dir.path().join("sub.ps1")).unwrap();
        let found = discover(dir.path());
        let names: Vec<_> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["A-script", "b-script"]);
        assert_eq!(found[0].description, None);
        assert_eq!(found[1].description.as_deref(), Some("Second"));
        assert!(found[1].path.ends_with("b-script.ps1"));
        assert!(discover(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn seeded_hello_script_is_discoverable() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::config::AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let found = discover(&paths.scripts);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "hello-pilotlight");
        assert!(found[0].description.is_some());
    }

    #[test]
    fn only_discovered_stems_run() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ok.ps1"), "# ok\n").unwrap();
        for bad in ["..\\ok", "ok.ps1", "nope", "", "C:\\Windows\\System32\\x"] {
            let r = run(bad, dir.path(), dir.path(), dir.path(), None);
            assert!(matches!(r, Err(CmdError::NotFound(_))), "{bad}");
        }
    }

    #[test]
    fn runs_script_with_env_and_logs_output() {
        let scripts = tempfile::tempdir().unwrap();
        let logs = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        std::fs::write(scripts.path().join("probe.ps1"), "# probe\nWrite-Output \"root=$env:PILOTLIGHT_ROOT\"\nWrite-Output \"php=$env:PILOTLIGHT_PHP\"\nWrite-Output \"cwd=$((Get-Location).Path)\"\nexit 7\n").unwrap();

        let php = root.path().join("bin").join("php-x");
        let r = run(
            "probe",
            scripts.path(),
            logs.path(),
            root.path(),
            Some(&php),
        )
        .unwrap();
        assert_eq!(r.exit_code, Some(7));
        assert!(!r.timed_out);
        assert!(
            r.output
                .contains(&format!("root={}", root.path().display())),
            "{}",
            r.output
        );
        assert!(
            r.output.contains(&format!("php={}", php.display())),
            "{}",
            r.output
        );
        // PowerShell reports the long path, while TEMP may be an 8.3 short path (C:\Users\RUNNER~1 on CI),
        // so compare the folders themselves rather than their spelling.
        let cwd = r
            .output
            .lines()
            .find_map(|l| l.trim().strip_prefix("cwd="))
            .expect("cwd line");
        assert_eq!(
            std::fs::canonicalize(cwd).unwrap(),
            std::fs::canonicalize(root.path()).unwrap(),
            "{}",
            r.output
        );
        assert_eq!(
            PathBuf::from(&r.log_path),
            logs.path().join("scripts").join("probe.log")
        );
        assert!(std::fs::read_to_string(&r.log_path)
            .unwrap()
            .contains("root="));
    }

    #[test]
    fn timeout_kills_the_script() {
        let scripts = tempfile::tempdir().unwrap();
        let logs = tempfile::tempdir().unwrap();
        std::fs::write(
            scripts.path().join("slow.ps1"),
            "# slow\nStart-Sleep -Seconds 60\n",
        )
        .unwrap();
        let r = run_with_timeout(
            "slow",
            scripts.path(),
            logs.path(),
            scripts.path(),
            None,
            Duration::from_millis(1500),
        )
        .unwrap();
        assert!(r.timed_out);
        assert_eq!(r.exit_code, None);
        assert!(r.duration_ms < 30_000);
    }
}
