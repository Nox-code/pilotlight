//! Pure nuke target selection. A process is a target ONLY if its exe is known and lies under a
//! stack dir; names alone never make a target (that would kill the unrelated MySQL80 service).

use std::path::PathBuf;

use crate::types::ProcessRef;
use crate::util::paths::is_under;

/// Splits `procs` into `(targets, skipped)`.
/// - target: exe known and strictly under one of `stack_dirs`, and not `self_pid`.
/// - skipped: not a target, but its name is in `watch_names` (looks like a stack process yet is
///   outside the dirs or has an unreadable exe). Shown to the user, never touched.
/// - everything else is ignored.
pub fn select(
    procs: &[ProcessRef],
    stack_dirs: &[PathBuf],
    watch_names: &[&str],
    self_pid: u32,
) -> (Vec<ProcessRef>, Vec<ProcessRef>) {
    let dirs: Vec<String> = stack_dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let mut targets = Vec::new();
    let mut skipped = Vec::new();
    for p in procs {
        if p.pid == self_pid {
            continue;
        }
        if p.service.is_some() {
            // Windows-service processes are never touched, wherever their exe lives
            if watch_names.iter().any(|w| w.eq_ignore_ascii_case(&p.name))
                || p.exe
                    .as_deref()
                    .is_some_and(|exe| dirs.iter().any(|d| is_under(exe, d)))
            {
                skipped.push(p.clone());
            }
            continue;
        }
        let under = p
            .exe
            .as_deref()
            .is_some_and(|exe| dirs.iter().any(|d| is_under(exe, d)));
        if under {
            targets.push(p.clone());
        } else if watch_names.iter().any(|w| w.eq_ignore_ascii_case(&p.name)) {
            skipped.push(p.clone());
        }
    }
    targets.sort_by_key(|p| p.pid);
    skipped.sort_by_key(|p| p.pid);
    (targets, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATCH: &[&str] = &["httpd.exe", "php-cgi.exe", "mysqld.exe"];

    fn pr(pid: u32, name: &str, exe: Option<&str>) -> ProcessRef {
        ProcessRef {
            pid,
            name: name.into(),
            exe: exe.map(String::from),
            service: None,
        }
    }

    fn dirs() -> Vec<PathBuf> {
        [
            "C:\\laragon\\bin\\php",
            "C:\\laragon\\bin\\apache",
            "C:\\laragon\\bin\\mysql",
        ]
        .iter()
        .map(PathBuf::from)
        .collect()
    }

    #[test]
    fn stack_processes_under_dirs_are_targets() {
        let procs = [
            pr(
                1,
                "httpd.exe",
                Some("C:\\laragon\\bin\\apache\\httpd-2.4.54\\bin\\httpd.exe"),
            ),
            pr(
                2,
                "php-cgi.exe",
                Some("c:/laragon/bin/php/php-8.4.8/php-cgi.exe"),
            ),
        ];
        let (t, s) = select(&procs, &dirs(), WATCH, 999);
        assert_eq!(t.len(), 2);
        assert!(s.is_empty());
    }

    #[test]
    fn mysql80_service_is_skipped_never_targeted() {
        let mut p = pr(
            3,
            "mysqld.exe",
            Some("C:\\Program Files\\MySQL\\MySQL Server 8.0\\bin\\mysqld.exe"),
        );
        p.service = Some("MySQL80".into());
        let (t, s) = select(&[p], &dirs(), WATCH, 999);
        assert!(t.is_empty());
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].service.as_deref(), Some("MySQL80"));
    }

    #[test]
    fn service_process_under_a_stack_dir_is_skipped_not_targeted() {
        let mut p = pr(
            11,
            "mysqld.exe",
            Some("C:\\laragon\\bin\\mysql\\mysql-8.0\\bin\\mysqld.exe"),
        );
        p.service = Some("MySQL80".into());
        let (t, s) = select(&[p], &dirs(), WATCH, 999);
        assert!(t.is_empty());
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn unknown_exe_is_skipped_when_watch_named_else_ignored() {
        let procs = [pr(4, "httpd.exe", None), pr(5, "notepad.exe", None)];
        let (t, s) = select(&procs, &dirs(), WATCH, 999);
        assert!(t.is_empty());
        assert_eq!(s.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![4]);
    }

    #[test]
    fn own_pid_is_excluded_even_under_a_stack_dir() {
        let p = pr(
            42,
            "php-cgi.exe",
            Some("C:\\laragon\\bin\\php\\x\\php-cgi.exe"),
        );
        let (t, s) = select(&[p], &dirs(), WATCH, 42);
        assert!(t.is_empty() && s.is_empty());
    }

    #[test]
    fn root_git_and_lookalike_dirs_are_not_targets() {
        let procs = [
            pr(6, "laragon.exe", Some("C:\\laragon\\laragon.exe")),
            pr(7, "bash.exe", Some("C:\\laragon\\bin\\git\\bin\\bash.exe")),
            pr(8, "x.exe", Some("C:\\laragon\\bin\\mysql-old\\x.exe")),
            pr(
                9,
                "mysqld.exe",
                Some("C:\\laragon\\bin\\mysql-old\\bin\\mysqld.exe"),
            ),
        ];
        let (t, s) = select(&procs, &dirs(), WATCH, 999);
        assert!(t.is_empty());
        assert_eq!(s.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![9]);
    }

    #[test]
    fn watch_names_match_case_insensitively() {
        let (_, s) = select(
            &[pr(
                10,
                "HTTPD.EXE",
                Some("D:\\xampp\\apache\\bin\\httpd.exe"),
            )],
            &dirs(),
            WATCH,
            1,
        );
        assert_eq!(s.len(), 1);
    }
}
