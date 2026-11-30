//! stack_dirs, watch_names, process listing, kill and re-check.
pub mod select;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::error::CmdError;
use crate::types::{NukeFailure, ProcessRef};
use crate::util::paths::{is_under_or_same, same_path};

/// Executable names that look like stack processes. Used ONLY to list lookalikes in `skipped`;
/// they never make a process a target.
pub fn watch_names() -> &'static [&'static str] {
    &[
        "httpd.exe",
        "php.exe",
        "php-cgi.exe",
        "php-win.exe",
        "mysqld.exe",
        "nginx.exe",
        "redis-server.exe",
        "memcached.exe",
        "mailpit.exe",
    ]
}

/// The directories whose processes Nuke may kill: `{root}\bin\php` plus the given service dirs.
/// Dirs outside the root, the root itself, `{root}\bin`, `bin\git` (and anything beneath it) and
/// anything under a `cmder` folder are dropped, so git, composer and friends are never touched.
pub fn stack_dirs(root: &Path, service_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let root_s = root.to_string_lossy().into_owned();
    let bin = root.join("bin").to_string_lossy().into_owned();
    let git = root.join("bin").join("git").to_string_lossy().into_owned();

    let mut out: Vec<PathBuf> = vec![root.join("bin").join("php")];
    for d in service_dirs {
        let s = d.to_string_lossy();
        let inside_root = crate::util::paths::is_under(&s, &root_s);
        let dotted = s.split(['/', '\\']).any(|c| c == "." || c == "..");
        let forbidden = dotted
            || same_path(&s, &root_s)
            || same_path(&s, &bin)
            || is_under_or_same(&s, &git)
            || crate::util::paths::norm(&s)
                .split('\\')
                .any(|c| c == "cmder");
        if inside_root && !forbidden && !out.iter().any(|o| same_path(&o.to_string_lossy(), &s)) {
            out.push(d.clone());
        }
    }
    out
}

fn refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet)
}

/// Every process with its exe (when readable) and, via `service_pids`, its Windows service.
pub fn list_processes(service_pids: &HashMap<u32, String>) -> Result<Vec<ProcessRef>, CmdError> {
    let mut sys = System::new().map_err(|e| CmdError::win32(format!("sysinfo: {e}")))?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());
    Ok(sys
        .processes()
        .iter()
        .map(|(pid, p)| ProcessRef {
            pid: pid.as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            exe: p.exe().map(|e| e.to_string_lossy().into_owned()),
            service: service_pids.get(&pid.as_u32()).cloned(),
        })
        .collect())
}

/// Read-only: `(targets, skipped)` for the current machine state.
pub fn scan(
    dirs: &[PathBuf],
    service_pids: &HashMap<u32, String>,
) -> Result<(Vec<ProcessRef>, Vec<ProcessRef>), CmdError> {
    let procs = list_processes(service_pids)?;
    Ok(select::select(
        &procs,
        dirs,
        watch_names(),
        std::process::id(),
    ))
}

/// Result of a kill pass.
#[derive(Debug, Clone, Default)]
pub struct KillOutcome {
    pub killed: Vec<ProcessRef>,
    pub failed: Vec<NukeFailure>,
}

/// Kills `targets`, then re-checks after 500 ms. A PID whose exe no longer matches the target
/// (PID reuse) is not touched. Targets that are still alive after the re-check are `failed`.
pub fn kill(targets: &[ProcessRef]) -> Result<KillOutcome, CmdError> {
    let mut out = KillOutcome::default();
    if targets.is_empty() {
        return Ok(out);
    }
    let mut sys = System::new().map_err(|e| CmdError::win32(format!("sysinfo: {e}")))?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());

    let mut attempted: Vec<&ProcessRef> = Vec::new();
    for t in targets {
        let Some(p) = sys.process(Pid::from_u32(t.pid)) else {
            out.killed.push(t.clone()); // already gone
            continue;
        };
        let cur = p.exe().map(|e| e.to_string_lossy().into_owned());
        let same = match (&cur, &t.exe) {
            (Some(c), Some(e)) => same_path(c, e),
            _ => false,
        };
        if !same {
            out.failed.push(NukeFailure {
                process: t.clone(),
                error: "process changed since the scan; left alone".into(),
            });
            continue;
        }
        if p.kill() {
            attempted.push(t);
        } else {
            out.failed.push(NukeFailure {
                process: t.clone(),
                error: "kill was refused (access denied?)".into(),
            });
        }
    }

    std::thread::sleep(Duration::from_millis(500));
    let pids: Vec<Pid> = attempted.iter().map(|t| Pid::from_u32(t.pid)).collect();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, refresh_kind());
    for t in attempted {
        if sys.process(Pid::from_u32(t.pid)).is_some() {
            out.failed.push(NukeFailure {
                process: t.clone(),
                error: "still running after kill".into(),
            });
        } else {
            out.killed.push(t.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn stack_dirs_are_php_plus_service_dirs_only() {
        let root = Path::new("C:\\laragon");
        let svc = vec![
            PathBuf::from("C:\\laragon\\bin\\apache\\httpd-2.4.54"),
            PathBuf::from("C:\\laragon\\bin\\mysql\\mysql-8.3.0-winx64"),
        ];
        let d = stack_dirs(root, &svc);
        assert_eq!(s(&d[0]), "C:\\laragon\\bin\\php");
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn stack_dirs_never_include_root_bin_git_cmder_or_outsiders() {
        let root = Path::new("C:\\laragon");
        let svc = vec![
            PathBuf::from("C:\\laragon"),
            PathBuf::from("C:\\laragon\\"),
            PathBuf::from("C:\\laragon\\bin"),
            PathBuf::from("C:\\laragon\\bin\\git"),
            PathBuf::from("C:\\laragon\\bin\\git\\bin"),
            PathBuf::from("C:\\laragon\\bin\\cmder"),
            PathBuf::from("C:\\laragon\\bin\\tools\\Cmder\\x"),
            PathBuf::from("C:\\Program Files\\MySQL\\MySQL Server 8.0"),
            PathBuf::from("C:\\laragon\\bin\\php"), // duplicate of the built-in entry
            PathBuf::from("C:\\laragon\\bin\\redis\\redis-x64"),
            PathBuf::from("C:\\laragon\\bin\\..\\..\\Windows"),
            PathBuf::from("C:\\laragon\\bin\\.\\x"),
        ];
        let d = stack_dirs(root, &svc);
        assert_eq!(
            d.iter().map(|p| s(p)).collect::<Vec<_>>(),
            vec![
                "C:\\laragon\\bin\\php",
                "C:\\laragon\\bin\\redis\\redis-x64"
            ]
        );
    }

    #[test]
    fn kill_of_nothing_is_a_noop() {
        let o = kill(&[]).unwrap();
        assert!(o.killed.is_empty() && o.failed.is_empty());
    }

    #[test]
    fn watch_names_contain_the_stack() {
        for n in ["httpd.exe", "php-cgi.exe", "mysqld.exe"] {
            assert!(watch_names().contains(&n));
        }
    }

    #[test]
    fn scan_of_an_empty_dir_set_never_targets_anything() {
        let (t, _) = scan(&[], &HashMap::new()).unwrap();
        assert!(t.is_empty());
    }
}
