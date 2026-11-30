//! "Laragon is running" guard. Detection only; applies in `laragon` mode only.

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use crate::types::Mode;

/// True if a `laragon.exe` process exists (matched by process name, case-insensitive).
pub fn laragon_running() -> bool {
    let Ok(mut sys) = System::new() else {
        return false;
    };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    sys.processes()
        .values()
        .any(|p| is_laragon_name(&p.name().to_string_lossy()))
}

pub fn is_laragon_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("laragon.exe")
}

/// The guard only exists when Pilotlight runs against a Laragon install.
pub fn guard_applies(mode: Mode) -> bool {
    mode == Mode::Laragon
}

/// Whether a start/switch must be refused right now (pure; feed it [`laragon_running`]).
pub fn blocks(mode: Mode, laragon_is_running: bool) -> bool {
    guard_applies(mode) && laragon_is_running
}

/// Convenience: refuses with the message when the guard applies and Laragon is running.
pub fn check(mode: Mode) -> Result<(), crate::error::CmdError> {
    if guard_applies(mode) && laragon_running() {
        return Err(crate::error::CmdError::LaragonRunning(
            "Laragon is running. Quit Laragon first so it does not fight Pilotlight over the same services.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_is_off_in_standalone() {
        assert!(!blocks(Mode::Standalone, true));
        assert!(!guard_applies(Mode::Standalone));
        assert!(blocks(Mode::Laragon, true));
        assert!(!blocks(Mode::Laragon, false));
    }

    #[test]
    fn matches_name_case_insensitively() {
        assert!(is_laragon_name("Laragon.exe"));
        assert!(!is_laragon_name("laragon-helper.exe"));
        assert!(!is_laragon_name("httpd.exe"));
    }
}
