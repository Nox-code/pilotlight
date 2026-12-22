//! The only place Pilotlight builds a [`Command`], so no spawn can forget what every one needs:
//! - [`background`] (and [`shell`], [`powershell_script`]) never flash a console window;
//! - [`launch`] (and [`explorer`]) open a program the user is meant to see, and in sandbox mode are
//!   recorded instead of started. [`Launch::open`] is the only way to start one.
//!
//! `clippy.toml` refuses `Command::new` and `creation_flags` anywhere else. PATH and other variables
//! stay with the caller: which PHP comes first depends on the site (`ops::sites::stack_path`).
#![allow(clippy::disallowed_methods)]

use std::ffi::OsStr;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::win::{system_dir, CREATE_NO_WINDOW};

/// A program run in the background, without a console window.
pub fn background(exe: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(exe);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// cmd.exe's arguments for one command line, passed verbatim (pure). `/s` with the outer quotes makes
/// cmd run exactly what is between them; `/d` skips AutoRun.
pub fn shell_args(line: &str) -> String {
    format!("/d /s /c \"{line}\"")
}

/// One command line run by the real cmd.exe in the background.
pub fn shell(line: &str) -> Command {
    let mut c = background(system_dir().join("cmd.exe"));
    c.raw_arg(shell_args(line));
    c
}

/// Windows PowerShell by absolute path (never resolved through PATH or the current directory).
pub fn powershell_exe() -> PathBuf {
    system_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// A `.ps1` file run by Windows PowerShell in the background.
pub fn powershell_script(script: &Path) -> Command {
    let mut c = background(powershell_exe());
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(script);
    c
}

/// A program the user is meant to see. It has no `spawn`: only [`open`](Self::open) starts it.
#[must_use = "nothing starts until open() is called"]
pub struct Launch(Command);

/// A program to open for the user (HeidiSQL, a terminal...).
pub fn launch(exe: impl AsRef<OsStr>) -> Launch {
    Launch(Command::new(exe))
}

/// Explorer, which opens folders, files and (in the default browser) web addresses.
pub fn explorer() -> Launch {
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    launch(windows.join("explorer.exe"))
}

impl Launch {
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.0.arg(arg);
        self
    }

    pub fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.0.args(args);
        self
    }

    /// Appended to the command line as it is, without quoting.
    pub fn raw_arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.0.raw_arg(arg);
        self
    }

    pub fn current_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.0.current_dir(dir);
        self
    }

    pub fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.0.env(key, value);
        self
    }

    /// Gives a console program a console window of its own.
    pub fn new_console(mut self) -> Self {
        self.0
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE);
        self
    }

    /// Starts it without waiting, or only records it in sandbox mode.
    pub fn open(mut self) -> io::Result<()> {
        if super::sandbox::intercept(&self.0) {
            return Ok(());
        }
        self.0.spawn().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_runs_the_line_between_the_outer_quotes() {
        assert_eq!(shell_args("npm run build"), "/d /s /c \"npm run build\"");
        let out = shell("echo \"a b\"& exit 3").output().unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "\"a b\"");
    }

    #[test]
    fn launches_are_recorded_not_started_in_the_sandbox() {
        // test builds are sandboxed: starting this missing program would be an error
        launch("C:\\no\\such\\program.exe")
            .args(["a", "b"])
            .new_console()
            .open()
            .unwrap();
    }

    #[test]
    fn explorer_is_an_absolute_path() {
        let c = explorer().arg("http://demo.test/").0;
        assert!(Path::new(c.get_program()).is_absolute());
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["http://demo.test/"]);
    }
}
