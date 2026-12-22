//! What an agent can read. Every string goes through [`redact`] on its way out.

use std::path::Path;

use serde_json::{json, Value};

use crate::error::{CmdError, CmdResult};
use crate::ops::{self, sites};
use crate::php::{discover, ini};
use crate::state::AppState;
use crate::types::{DoctorLevel, LogSource};
use crate::util::redact;
use crate::{logs, schedule};

pub const NAMES: &[&str] = &[
    "status",
    "list_sites",
    "php",
    "list_logs",
    "read_log",
    "doctor",
];

const DEFAULT_LINES: u64 = 100;
const MAX_LINES: u64 = 1000;
/// How much of the end of a log is looked at, and the most text one call returns.
const LOG_TAIL: u64 = 1024 * 1024;
const MAX_TEXT: usize = 100_000;

/// The tools as `tools/list` returns them.
pub fn definitions() -> Value {
    let nothing = json!({ "type": "object", "additionalProperties": false });
    let tool = |name: &str, title: &str, description: &str, input: &Value| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": input,
            "annotations": { "title": title, "readOnlyHint": true, "openWorldHint": false },
        })
    };
    json!([
        tool("status", "Stack status", "The local stack: each service with its version, state (running, stopped, crashed...), ports and last error, the web server and PHP version in use, and the stack folder.", &nothing),
        tool("list_sites", "List sites", "Every local site: URL, project folder, document root, PHP version, whether it is a Laravel app, whether the web server and hosts file know it, its background processes (Vite, queue workers) and the ids of its logs.", &nothing),
        tool("php", "PHP versions", "Installed PHP versions, the one in use, its php.ini and which extensions are on or off.", &nothing),
        tool("list_logs", "List logs", "Every log Pilotlight knows, with the id read_log takes: services, sites, site processes, schedules and Pilotlight itself.", &nothing),
        tool("read_log", "Read a log", "The last lines of a log, oldest first. Passwords, tokens and keys are replaced with [hidden].", &json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "A log id from list_logs or list_sites, such as apache:error or site:blog:laravel.log" },
                "lines": { "type": "integer", "minimum": 1, "maximum": MAX_LINES, "description": "How many lines to return (default 100)" },
                "search": { "type": "string", "description": "Only lines containing this text, ignoring case. Stack trace lines are lines of their own, so leave this out to see a whole trace." },
            },
            "required": ["id"],
            "additionalProperties": false,
        })),
        tool("doctor", "Check the setup", "Checks the whole setup and lists what is wrong: tools, PHP and its extensions, ports, hosts file, certificates, and each site's .env, app key, packages, folders and database. Changes nothing. Takes a few seconds.", &nothing),
    ])
}

/// Runs a tool.
pub fn call(state: &AppState, tool: &str, args: &Value) -> CmdResult<String> {
    let mut v = match tool {
        "status" => status(state),
        "list_sites" => list_sites(state),
        "php" => php(state),
        "list_logs" => json!(all_logs(state)),
        "read_log" => return read_log(&all_logs(state), args),
        "doctor" => doctor(state),
        _ => return Err(CmdError::not_found(format!("unknown tool: {tool}"))),
    };
    redact::json(&mut v);
    serde_json::to_string_pretty(&v).map_err(|e| CmdError::Io(e.to_string()))
}

fn status(state: &AppState) -> Value {
    let services: Vec<Value> = state
        .entries()
        .iter()
        .filter(|e| e.info.enabled)
        .map(|e| {
            let s = state.supervisor.status(&e.info.name);
            json!({
                "name": e.info.name,
                "label": e.info.label,
                "version": e.info.version,
                "state": s.state,
                "ports": e.info.port.iter().chain(&e.info.extra_ports).collect::<Vec<_>>(),
                "lastError": s.last_error,
                "configError": e.info.error,
            })
        })
        .collect();
    json!({
        "pilotlight": env!("CARGO_PKG_VERSION"),
        "stackFolder": ops::win_path(&state.root()),
        "webServer": sites::web_server(state),
        "php": selected_php(state).map(|f| discover::parse_version(&f)),
        "services": services,
    })
}

fn selected_php(state: &AppState) -> Option<String> {
    state.with_cfg(|c| c.versions.get("php").cloned())
}

fn list_sites(state: &AppState) -> Value {
    let st = sites::status(state);
    let scheme = sites::scheme(state);
    let port = sites::web_port(state);
    // the port a non-standard http port adds; https is always on 443
    let suffix = if scheme == "http" && port != 80 {
        format!(":{port}")
    } else {
        String::new()
    };
    let stack_php = selected_php(state);
    let list: Vec<Value> = st
        .sites
        .iter()
        .map(|s| {
            let procs: Vec<Value> = s
                .procs
                .iter()
                .map(|p| {
                    json!({
                        "label": p.label,
                        "command": p.command,
                        "state": state.supervisor.status(&p.key).state,
                        "log": p.log.id,
                    })
                })
                .collect();
            json!({
                "name": s.name,
                "url": format!("{scheme}://{}{suffix}", s.domain),
                "path": s.path,
                "documentRoot": s.doc_root,
                "laravel": s.laravel,
                "php": s.php.as_ref().or(stack_php.as_ref()).map(|f| discover::parse_version(f)),
                "inWebServer": s.vhost,
                "inHostsFile": s.hosts,
                "processes": procs,
                "logs": s.logs.iter().map(|l| &l.id).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!(list)
}

fn php(state: &AppState) -> Value {
    let root = state.root();
    let selected = selected_php(state);
    let versions: Vec<Value> = discover::discover(&root)
        .iter()
        .map(|v| {
            let info = ini::info(Path::new(&v.path), &v.folder);
            let names = |on: bool| -> Vec<&str> {
                info.extensions
                    .iter()
                    .filter(|e| e.enabled == on)
                    .map(|e| e.name.as_str())
                    .collect()
            };
            json!({
                "version": v.version,
                "folder": ops::win_path(Path::new(&v.path)),
                "inUse": selected.as_deref() == Some(v.folder.as_str()),
                "phpIni": info.exists.then(|| ops::win_path(Path::new(&info.path))),
                "extensionsOn": names(true),
                "extensionsOff": names(false),
            })
        })
        .collect();
    json!(versions)
}

fn doctor(state: &AppState) -> Value {
    let checks = ops::doctor::run(state).checks;
    let (fine, found): (Vec<_>, Vec<_>) =
        checks.into_iter().partition(|c| c.level == DoctorLevel::Ok);
    json!({
        "findings": found.iter().map(|c| json!({
            "level": c.level,
            "area": c.group,
            "title": c.title,
            "detail": c.detail,
            "fixOnDoctorPage": c.fix.is_some(),
        })).collect::<Vec<_>>(),
        "ok": fine.iter().map(|c| &c.title).collect::<Vec<_>>(),
    })
}

/// Every log the Logs page offers.
fn all_logs(state: &AppState) -> Vec<LogSource> {
    let mut out: Vec<LogSource> = state
        .entries()
        .into_iter()
        .filter(|e| e.info.enabled)
        .flat_map(|e| e.info.logs)
        .collect();
    out.extend(sites::log_sources(state));
    out.extend(ops::site_procs::log_sources(state));
    out.extend(schedule::log_sources(state));
    out.extend(ops::share::log_sources(state));
    out.extend(crate::util::applog::log_sources(&state.paths.home));
    out
}

fn read_log(sources: &[LogSource], args: &Value) -> CmdResult<String> {
    let id = args["id"]
        .as_str()
        .ok_or_else(|| CmdError::invalid("read_log needs an id (see list_logs)"))?;
    let lines = match &args["lines"] {
        Value::Null => DEFAULT_LINES,
        v => v
            .as_u64()
            .filter(|n| (1..=MAX_LINES).contains(n))
            .ok_or_else(|| CmdError::invalid(format!("lines must be 1 to {MAX_LINES}")))?,
    };
    let search = args["search"].as_str().unwrap_or("").to_lowercase();
    let source = logs::resolve_source(sources, id)?;
    let chunk = logs::read_chunk(Path::new(&source.path), None, Some(LOG_TAIL))?;
    if !chunk.exists {
        return Ok(format!(
            "{} doesn't exist yet: nothing was logged.",
            source.path
        ));
    }
    // hidden before anything is cut away, because a private key spans lines
    let text = redact::secrets(&chunk.text);
    let picked: Vec<&str> = text
        .lines()
        .filter(|l| search.is_empty() || l.to_lowercase().contains(&search))
        .collect();
    let from = picked.len().saturating_sub(lines as usize);
    let mut out = picked[from..].join("\n");
    if out.len() > MAX_TEXT {
        let mut cut = out.len() - MAX_TEXT;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = format!("(cut to the last {MAX_TEXT} bytes)\n{}", &out[cut..]);
    }
    Ok(match (out.is_empty(), search.is_empty()) {
        (false, _) => out,
        (true, true) => "The log is empty.".into(),
        (true, false) => "No lines match in the last 1 MB of the log.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_match_the_names() {
        let d = definitions();
        let names: Vec<&str> = d
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, NAMES);
    }

    #[test]
    fn read_log_picks_lines_and_hides_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        std::fs::write(
            &path,
            "one\nERROR two DB_PASSWORD=hunter2\nthree\nerror four\n",
        )
        .unwrap();
        let src = |id: &str, p: &Path| LogSource {
            id: id.into(),
            label: "a".into(),
            path: p.to_string_lossy().into_owned(),
        };
        let sources = [
            src("a:log", &path),
            src("a:none", &dir.path().join("none.log")),
        ];
        let read = |args: Value| read_log(&sources, &args);
        assert_eq!(
            read(json!({ "id": "a:log", "lines": 2 })).unwrap(),
            "three\nerror four"
        );
        assert_eq!(
            read(json!({ "id": "a:log", "search": "Error" })).unwrap(),
            "ERROR two DB_PASSWORD=[hidden]\nerror four"
        );
        assert!(read(json!({ "id": "a:none" }))
            .unwrap()
            .contains("doesn't exist yet"));
        assert!(read(json!({ "id": "a:log", "search": "zzz" }))
            .unwrap()
            .starts_with("No lines"));
        // only declared logs, never a path
        assert!(read(json!({ "id": path.to_string_lossy() })).is_err());
        assert!(read(json!({})).is_err());
        assert!(read(json!({ "id": "a:log", "lines": 0 })).is_err());
    }
}
