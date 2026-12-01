//! Sandbox mode, for driving the real app from the e2e harness (`e2e/`) and for test builds.
//!
//! `PILOTLIGHT_SANDBOX=<file>` (any non-empty value) turns it on. Pilotlight then changes nothing on the
//! machine outside PILOTLIGHT_HOME and its stack: the hosts file, the user Path, the Run key, the
//! certificate store, winget and Windows services are refused with an error, and programs Pilotlight
//! would open (browser, Explorer, HeidiSQL, DBeaver, terminals) are written as one JSON line each
//! to `<file>` instead of started, so a test can check what would have opened.

use std::ffi::OsStr;
use std::io::Write;
use std::process::Command;

use crate::error::CmdError;

const VAR: &str = "PILOTLIGHT_SANDBOX";

/// Whether sandbox mode is on (always in test builds).
pub fn active() -> bool {
    cfg!(test) || std::env::var_os(VAR).is_some_and(|v| !v.is_empty())
}

/// Refuses `what` (a change to the machine outside Pilotlight's folders) in sandbox mode.
pub fn guard(what: &str) -> Result<(), CmdError> {
    if active() {
        return Err(CmdError::invalid(format!(
            "sandbox mode: {what} is blocked"
        )));
    }
    Ok(())
}

/// The JSON line recorded for a launch (pure).
pub fn launch_line(program: &OsStr, args: &[&OsStr]) -> String {
    let args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    serde_json::json!({ "program": program.to_string_lossy(), "args": args }).to_string()
}

/// In sandbox mode, records `cmd` instead of starting it and returns true (the caller must not
/// spawn it). Outside sandbox mode returns false.
pub fn intercept(cmd: &Command) -> bool {
    if !active() {
        return false;
    }
    let args: Vec<&OsStr> = cmd.get_args().collect();
    let line = launch_line(cmd.get_program(), &args);
    if let Some(file) = std::env::var_os(VAR).filter(|v| !v.is_empty() && v != "1") {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
        {
            let _ = writeln!(f, "{line}");
        }
    }
    log::info!("[sandbox] not started: {line}");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builds_are_sandboxed() {
        assert!(active());
        assert!(guard("writing the hosts file").is_err());
        let mut c = Command::new("C:\\Windows\\explorer.exe");
        c.arg("http://adminer.test/");
        assert!(intercept(&c));
    }

    #[test]
    fn launch_lines_are_json() {
        let l = launch_line(
            OsStr::new("C:\\x\\heidisql.exe"),
            &[OsStr::new("--port=3306"), OsStr::new("a\"b")],
        );
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["program"], "C:\\x\\heidisql.exe");
        assert_eq!(v["args"][1], "a\"b");
    }
}
