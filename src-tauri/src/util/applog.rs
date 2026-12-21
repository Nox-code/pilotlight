//! Pilotlight's own log: `pilotlight.log` in the Pilotlight home. A release build has no console, so
//! anything worth knowing after the fact goes through the `log` macros (`log::warn!` and friends)
//! and lands here. The file is capped: past [`MAX_BYTES`] it moves to `pilotlight.log.1` (replacing
//! the one before) and a new file starts, so at most two files are ever kept.
//!
//! Debug builds also copy each line to stderr, for `pnpm tauri dev`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Size at which the log moves aside and a new one starts.
pub const MAX_BYTES: u64 = 1024 * 1024;

pub const FILE_NAME: &str = "pilotlight.log";

/// After a failed rollover (another program holds `pilotlight.log.1` open), wait this long before
/// trying again, instead of trying on every line.
const ROTATE_RETRY: Duration = Duration::from_secs(60);

struct Sink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
    /// Set after a failed rollover: no new try before then.
    retry_at: Option<Instant>,
}

impl Sink {
    fn open(path: PathBuf, max: u64) -> Self {
        let mut sink = Self {
            path,
            file: None,
            size: 0,
            max,
            retry_at: None,
        };
        sink.reopen();
        if sink.size >= max {
            sink.rotate();
        }
        sink
    }

    fn reopen(&mut self) {
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.size = self
            .file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map_or(0, |m| m.len());
    }

    fn rotate(&mut self) {
        self.file = None;
        let moved = std::fs::rename(&self.path, rotated(&self.path));
        self.reopen();
        match moved {
            Ok(()) => self.retry_at = None,
            Err(e) => {
                self.retry_at = Some(Instant::now() + ROTATE_RETRY);
                // not through log::warn!: that would take this sink's lock again
                let note = format!(
                    "could not move {FILE_NAME} aside to {FILE_NAME}.1 ({e}); it keeps growing \
                     and tries again in a minute"
                );
                self.append(&format_line(&timestamp(), log::Level::Warn, &note));
            }
        }
    }

    fn write(&mut self, line: &str) {
        let waiting = matches!(self.retry_at, Some(t) if Instant::now() < t);
        if self.size + line.len() as u64 > self.max && self.size > 0 && !waiting {
            self.rotate();
        }
        self.append(line);
    }

    fn append(&mut self, line: &str) {
        if let Some(f) = self.file.as_mut() {
            if f.write_all(line.as_bytes()).is_ok() {
                self.size += line.len() as u64;
            }
        }
    }
}

/// The Logs page's sources for Pilotlight's own log in `home`: `pilotlight:log` always, and the
/// rotated copy `pilotlight:log.1` once it exists.
pub fn log_sources(home: &Path) -> Vec<crate::types::LogSource> {
    let path = home.join(FILE_NAME);
    let old = rotated(&path);
    let mut out = vec![crate::types::LogSource {
        id: "pilotlight:log".into(),
        label: FILE_NAME.into(),
        path: path.to_string_lossy().into_owned(),
    }];
    if old.is_file() {
        out.push(crate::types::LogSource {
            id: "pilotlight:log.1".into(),
            label: format!("{FILE_NAME}.1 (previous)"),
            path: old.to_string_lossy().into_owned(),
        });
    }
    out
}

/// `pilotlight.log` → `pilotlight.log.1`.
fn rotated(path: &Path) -> PathBuf {
    crate::util::fs::rotated_path(path)
}

struct AppLog {
    sink: Mutex<Sink>,
}

impl log::Log for AppLog {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format_line(&timestamp(), record.level(), &record.args().to_string());
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(&line);
    }

    fn flush(&self) {
        if let Some(f) = self
            .sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file
            .as_mut()
        {
            let _ = f.flush();
        }
    }
}

/// One line of the log: `2026-12-01 14:03:22 WARN  message`. A message that spans lines is indented
/// under its first line so every entry still starts with a timestamp.
fn format_line(stamp: &str, level: log::Level, msg: &str) -> String {
    let msg = msg.trim_end().replace('\n', "\n                          ");
    format!("{stamp} {level:<5} {msg}\n")
}

fn timestamp() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime fills the struct it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Starts logging to `<home>\pilotlight.log` and records panics there too (a release build aborts
/// on panic, and its stderr goes nowhere). Call once, as early as possible; later calls do nothing.
pub fn init(home: &Path) {
    let logger = AppLog {
        sink: Mutex::new(Sink::open(home.join(FILE_NAME), MAX_BYTES)),
    };
    if log::set_boxed_logger(Box::new(logger)).is_err() {
        return;
    }
    log::set_max_level(log::LevelFilter::Info);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        log::error!(
            "panic on thread {}: {info}",
            thread.name().unwrap_or("unnamed")
        );
        log::logger().flush();
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_start_with_time_and_level() {
        assert_eq!(
            format_line("2026-12-01 14:03:22", log::Level::Warn, "cannot save\n"),
            "2026-12-01 14:03:22 WARN  cannot save\n"
        );
        assert_eq!(
            format_line("2026-12-01 14:03:22", log::Level::Error, "a\nb"),
            "2026-12-01 14:03:22 ERROR a\n                          b\n"
        );
    }

    #[test]
    fn sources_list_the_previous_log_only_once_it_exists() {
        let d = tempfile::tempdir().unwrap();
        let ids = |h: &Path| log_sources(h).into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(d.path()), ["pilotlight:log"]);
        std::fs::write(d.path().join("pilotlight.log.1"), "old\n").unwrap();
        assert_eq!(ids(d.path()), ["pilotlight:log", "pilotlight:log.1"]);
        assert_eq!(
            log_sources(d.path())[0].path,
            d.path().join(FILE_NAME).to_string_lossy()
        );
    }

    #[test]
    fn timestamp_has_the_expected_shape() {
        let t = timestamp();
        assert_eq!(t.len(), 19, "{t}");
        assert_eq!(&t[4..5], "-");
        assert_eq!(&t[10..11], " ");
    }

    #[test]
    fn appends_and_rotates_past_the_cap() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(FILE_NAME);
        std::fs::write(&path, "earlier run\n").unwrap();
        let mut sink = Sink::open(path.clone(), 40);
        sink.write("0123456789012345678901234\n"); // 12 + 26 = 38 bytes, still under the cap
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "earlier run\n0123456789012345678901234\n"
        );
        sink.write("next\n"); // would pass 40: the file moves aside first
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "next\n");
        assert_eq!(
            std::fs::read_to_string(rotated(&path)).unwrap(),
            "earlier run\n0123456789012345678901234\n"
        );
        sink.write("0123456789012345678901234567890123456789\n"); // one line over the cap
        sink.write("x\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
        assert_eq!(
            std::fs::read_to_string(rotated(&path)).unwrap(),
            "0123456789012345678901234567890123456789\n"
        );
    }

    #[test]
    fn a_locked_old_copy_is_noted_once_and_retried_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(FILE_NAME);
        std::fs::write(rotated(&path), "older\n").unwrap();
        let mut sink = Sink::open(path.clone(), 20);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ only: no rename over it
            .open(rotated(&path))
            .unwrap();
        sink.write("0123456789012345\n");
        sink.write("one\n"); // over the cap: the rollover fails, a note goes in
        sink.write("two\n"); // still over, but no new try (and no second note) yet
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("could not move").count(), 1, "{text}");
        assert!(text.ends_with("one\ntwo\n"), "{text}");
        drop(held);
        sink.retry_at = Some(Instant::now()); // a minute later
        sink.write("three\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        assert!(std::fs::read_to_string(rotated(&path))
            .unwrap()
            .ends_with("one\ntwo\n"));
    }

    #[test]
    fn an_oversized_file_rotates_on_open() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(FILE_NAME);
        std::fs::write(&path, "x".repeat(50)).unwrap();
        let sink = Sink::open(path.clone(), 40);
        assert_eq!(sink.size, 0);
        assert_eq!(std::fs::read(rotated(&path)).unwrap().len(), 50);
    }
}
