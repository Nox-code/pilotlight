//! Runs a command in a Job and hands its output to a callback line by line (stdout and stderr
//! interleaved as they arrive), with a timeout and a cancel flag. Used by the new site wizard
//! and by actions.

use std::io::{self, BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl Outcome {
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out && !self.cancelled
    }
}

/// Last frame of a chunk that may hold `\r` progress redraws, trailing whitespace trimmed (pure).
pub fn clean_line(raw: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(raw);
    let s = s.trim_end_matches(['\r', '\n']);
    let last = s.rsplit('\r').find(|p| !p.trim().is_empty())?;
    Some(last.trim_end().to_string())
}

/// Runs `cmd` (stdin closed, no window) until it exits, `timeout` passes or `cancel` is set;
/// the whole process tree is killed in the last two cases and when it exits (leftovers).
pub fn run(
    cmd: &mut Command,
    timeout: Duration,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(String),
) -> io::Result<Outcome> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let (mut child, job) = crate::services::job::spawn_in_job(cmd)?;
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    let pipes: Vec<Box<dyn io::Read + Send>> = [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn io::Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    for pipe in pipes {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            let mut r = BufReader::new(pipe);
            let mut buf = Vec::new();
            while r
                .read_until(b'\n', &mut buf)
                .map(|n| n > 0)
                .unwrap_or(false)
            {
                if let Some(l) = clean_line(&buf) {
                    let _ = tx.send(l);
                }
                buf.clear();
            }
        }));
    }
    drop(tx);
    let started = Instant::now();
    let (mut cancelled, mut timed_out) = (false, false);
    let status = loop {
        while let Ok(l) = rx.try_recv() {
            on_line(l);
        }
        if !cancelled && cancel.load(Ordering::SeqCst) {
            job.terminate();
            cancelled = true;
        }
        if !timed_out && started.elapsed() > timeout {
            job.terminate();
            timed_out = true;
        }
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break None,
        }
    };
    job.terminate();
    for r in readers {
        let _ = r.join();
    }
    while let Ok(l) = rx.try_recv() {
        on_line(l);
    }
    Ok(Outcome {
        code: status.and_then(|s| s.code()),
        timed_out,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraws_keep_the_last_frame() {
        assert_eq!(
            clean_line(b"  - Downloading 10%\r  - Downloading 100%\r\n").as_deref(),
            Some("  - Downloading 100%")
        );
        assert_eq!(clean_line(b"\r\n"), None);
    }

    #[test]
    fn streams_lines_and_reports_the_exit_code() {
        let mut lines = Vec::new();
        let cancel = AtomicBool::new(false);
        let mut c = Command::new(crate::util::win::system_dir().join("cmd.exe"));
        c.raw_arg("/d /s /c \"echo one& echo two 1>&2& exit 3\"");
        let o = run(&mut c, Duration::from_secs(20), &cancel, &mut |l| {
            lines.push(l)
        })
        .unwrap();
        assert_eq!(o.code, Some(3));
        assert!(!o.success());
        lines.sort();
        assert_eq!(lines, ["one", "two"]);
    }

    #[test]
    fn times_out() {
        let cancel = AtomicBool::new(false);
        let mut c = Command::new(crate::util::win::system_dir().join("ping.exe"));
        c.args(["-n", "30", "127.0.0.1"]);
        let started = Instant::now();
        let o = run(&mut c, Duration::from_millis(500), &cancel, &mut |_| {}).unwrap();
        assert!(o.timed_out && !o.success());
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
