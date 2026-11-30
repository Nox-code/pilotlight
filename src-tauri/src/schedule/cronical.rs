//! Laragon's Cronical (`bin\cronical\cronical.dat`): read its jobs and offer them as schedules.
//! Read only: Pilotlight never runs Cronical, it can only stop a running copy (so jobs do not run
//! twice).

use std::path::PathBuf;

use super::cron::Cron;
use super::{RunWhat, ScheduleDef, When};
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{CronicalJob, CronicalState, Mode};

/// One job line: `(line number, expression, command)`, or why it is not a job Pilotlight can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub line: u32,
    pub expr: String,
    pub command: String,
    pub error: Option<String>,
}

/// `Key = value` settings (`RunMissedJobs = true`) and per-job settings blocks are not jobs.
fn is_setting(line: &str) -> bool {
    let mut it = line.splitn(2, '=');
    let key = it.next().unwrap_or("").trim();
    it.next().is_some()
        && !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The job lines of a cronical.dat (pure). Comments, blank lines and settings are skipped.
pub fn parse(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || is_setting(line) {
            continue;
        }
        let n = i as u32 + 1;
        let (expr, command) = if line.starts_with('@') {
            match line.split_once(char::is_whitespace) {
                Some((m, rest)) => (m.to_string(), rest.trim().to_string()),
                None => (line.to_string(), String::new()),
            }
        } else {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 6 {
                out.push(Line {
                    line: n,
                    expr: String::new(),
                    command: line.to_string(),
                    error: Some("not a job line (5 time fields and a command)".into()),
                });
                continue;
            }
            // the command keeps its own spacing: cut after the 5th field in the original text
            let mut rest = line;
            for _ in 0..5 {
                rest = rest.trim_start();
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                rest = &rest[end..];
            }
            (parts[..5].join(" "), rest.trim().to_string())
        };
        let error = match Cron::parse(&expr) {
            Err(e) => Some(e),
            Ok(_) if command.is_empty() => Some("no command".into()),
            Ok(_) => None,
        };
        out.push(Line {
            line: n,
            expr,
            command,
            error,
        });
    }
    out
}

pub fn path(state: &AppState) -> PathBuf {
    state
        .root()
        .join("bin")
        .join("cronical")
        .join("cronical.dat")
}

fn same(def: &ScheduleDef, l: &Line) -> bool {
    def.site.is_none()
        && matches!(&def.when, When::Cron { expr } if *expr == l.expr)
        && matches!(&def.run, RunWhat::Command { command } if *command == l.command)
}

/// Running Cronical.exe processes from this Laragon: `(pid, exe, Windows service name)`.
fn running(state: &AppState) -> Vec<(u32, String, Option<String>)> {
    let dir = state.root().join("bin").join("cronical");
    let dir = dir.to_string_lossy().into_owned();
    crate::nuke::list_processes(&crate::winsvc::service_pids())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case("cronical.exe"))
        .filter_map(|p| {
            let exe = p.exe.clone()?;
            crate::util::paths::is_under_or_same(&exe, &dir).then_some((
                p.pid,
                exe,
                p.service.clone(),
            ))
        })
        .collect()
}

/// Laragon mode with a cronical.dat: its jobs, and whether Cronical is running.
pub fn state(state: &AppState) -> Option<CronicalState> {
    if state.mode() != Mode::Laragon {
        return None;
    }
    let file = path(state);
    let text = std::fs::read_to_string(&file).ok()?;
    let defs = state.cfg().schedules;
    let jobs: Vec<CronicalJob> = parse(&text)
        .into_iter()
        .map(|l| CronicalJob {
            line: l.line,
            description: if l.error.is_none() {
                super::describe(&When::Cron {
                    expr: l.expr.clone(),
                })
            } else {
                String::new()
            },
            imported: defs.iter().any(|d| same(d, &l)),
            expr: l.expr,
            command: l.command,
            error: l.error,
        })
        .collect();
    let procs = running(state);
    Some(CronicalState {
        path: file.to_string_lossy().into_owned(),
        jobs,
        running: !procs.is_empty(),
        service: procs.iter().find_map(|p| p.2.clone()),
    })
}

/// Adds the chosen job lines as global schedules (paused when Cronical is still running, so
/// nothing runs twice). Returns how many were added.
pub fn import(state: &AppState, lines: &[u32]) -> CmdResult<usize> {
    let text = std::fs::read_to_string(path(state))
        .map_err(|e| CmdError::Io(format!("cannot read cronical.dat: {e}")))?;
    let still_running = !running(state).is_empty();
    let mut added = 0;
    for l in parse(&text).into_iter().filter(|l| lines.contains(&l.line)) {
        if let Some(e) = &l.error {
            return Err(CmdError::invalid(format!("line {}: {e}", l.line)));
        }
        if state.cfg().schedules.iter().any(|d| same(d, &l)) {
            continue;
        }
        let label: String = l.command.chars().take(60).collect();
        super::save(
            state,
            ScheduleDef {
                id: String::new(),
                label,
                site: None,
                service: None,
                run: RunWhat::Command {
                    command: l.command.clone(),
                },
                when: When::Cron {
                    expr: l.expr.clone(),
                },
                paused: still_running,
                timeout_secs: None,
                catch_up: false,
            },
        )?;
        added += 1;
    }
    Ok(added)
}

/// Stops Cronical.exe from this Laragon (not when it runs as a Windows service).
pub fn stop(state: &AppState) -> CmdResult<()> {
    let procs = running(state);
    if let Some(svc) = procs.iter().find_map(|p| p.2.clone()) {
        return Err(CmdError::invalid(format!(
            "Cronical runs as the Windows service {svc}: stop it in Services"
        )));
    }
    let targets: Vec<crate::types::ProcessRef> = procs
        .into_iter()
        .map(|(pid, exe, _)| crate::types::ProcessRef {
            pid,
            name: "Cronical.exe".into(),
            exe: Some(exe),
            service: None,
        })
        .collect();
    let out = crate::nuke::kill(&targets)?;
    if let Some(f) = out.failed.first() {
        return Err(CmdError::win32(format!(
            "could not stop Cronical: {}",
            f.error
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_job_lines_and_skips_the_rest() {
        let text = "\u{feff}# === Format ===\r\n#  *  *  * * * cmd /c echo x\r\n\r\nRunMissedJobs = true            # On startup\r\nTimeout       = 3600\r\n\r\n*/5  *    * * *        php  C:\\laragon\\www\\a\\artisan schedule:run\r\n@daily cmd /c echo hi\r\n@reboot cmd /c echo boot\r\n0 0 30 2 * echo never\r\nnot a job\r\n";
        let lines = parse(text);
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert_eq!(
            lines[0],
            Line {
                line: 7,
                expr: "*/5 * * * *".into(),
                command: "php  C:\\laragon\\www\\a\\artisan schedule:run".into(),
                error: None
            }
        );
        assert_eq!(
            (
                lines[1].expr.as_str(),
                lines[1].command.as_str(),
                lines[1].error.is_none()
            ),
            ("@daily", "cmd /c echo hi", true)
        );
        assert!(lines[2].error.as_deref().unwrap().contains("once at start"));
        assert!(lines[3].error.as_deref().unwrap().contains("never"));
        assert!(lines[4].error.is_some());
    }
}
