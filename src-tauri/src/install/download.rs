//! HTTP: small text fetches (indexes, checksum files) and streamed downloads that are hashed on
//! the way in, can be cancelled, and only get their final name once the checksum matched.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::error::CmdError;

const USER_AGENT: &str = concat!(
    "Pilotlight/",
    env!("CARGO_PKG_VERSION"),
    " (local PHP stack manager)"
);

fn agent(total: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .timeout_global(Some(total))
        .build()
        .into()
}

fn http_err(url: &str, e: ureq::Error) -> CmdError {
    match e {
        ureq::Error::StatusCode(code) => CmdError::Io(format!("{url} answered HTTP {code}")),
        other => CmdError::Io(format!("cannot download {url}: {other}")),
    }
}

/// GET a text resource (at most 16 MiB).
pub fn get_text(url: &str) -> Result<String, CmdError> {
    let mut resp = agent(Duration::from_secs(60))
        .get(url)
        .call()
        .map_err(|e| http_err(url, e))?;
    resp.body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| http_err(url, e))
}

/// HEAD request: `Ok(Some(size))` when the URL serves a file, `Ok(None)` on 403/404 (S3
/// answers 403 for keys that do not exist), an error when the server cannot be reached.
pub fn head_size(url: &str) -> Result<Option<u64>, CmdError> {
    match agent(Duration::from_secs(30)).head(url).call() {
        Ok(resp) => Ok(Some(
            resp.headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0),
        )),
        Err(ureq::Error::StatusCode(403 | 404)) => Ok(None),
        Err(e) => Err(http_err(url, e)),
    }
}

/// What the finished file must hash to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    Sha256(String),
    /// Only for upstreams that publish nothing stronger (wordpress.org).
    Sha1(String),
    Unchecked,
}

enum Hasher {
    Sha256(Sha256),
    Sha1(Sha1),
    None,
}

impl Hasher {
    fn new(e: &Expect) -> Self {
        match e {
            Expect::Sha256(_) => Hasher::Sha256(Sha256::new()),
            Expect::Sha1(_) => Hasher::Sha1(Sha1::new()),
            Expect::Unchecked => Hasher::None,
        }
    }
    fn update(&mut self, b: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(b),
            Hasher::Sha1(h) => h.update(b),
            Hasher::None => {}
        }
    }
    fn hex(self) -> Option<String> {
        let bytes: Vec<u8> = match self {
            Hasher::Sha256(h) => h.finalize().to_vec(),
            Hasher::Sha1(h) => h.finalize().to_vec(),
            Hasher::None => return None,
        };
        Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// Lower-case hex SHA-256 of `bytes`, for tests and small files.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Hasher::new(&Expect::Sha256(String::new()));
    h.update(bytes);
    h.hex().unwrap_or_default()
}

/// Checks a computed hash against `expect` (pure).
pub fn verify(expect: &Expect, got: Option<&str>, what: &str) -> Result<(), CmdError> {
    let (want, kind) = match expect {
        Expect::Sha256(w) => (w, "SHA-256"),
        Expect::Sha1(w) => (w, "SHA-1"),
        Expect::Unchecked => return Ok(()),
    };
    match got {
        Some(g) if g.eq_ignore_ascii_case(want) => Ok(()),
        Some(g) => Err(CmdError::invalid(format!(
            "{what} failed its {kind} check (expected {want}, got {g}); the download was deleted"
        ))),
        None => Err(CmdError::invalid(format!("{what}: no {kind} computed"))),
    }
}

/// Streams `url` into `dest` via `dest.part`, reporting `(done, total)` about four times a
/// second. The part file is deleted on any failure, cancel or checksum mismatch.
pub fn download(
    url: &str,
    dest: &Path,
    expect: &Expect,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), CmdError> {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let result = (|| {
        let resp = agent(Duration::from_secs(60 * 60))
            .get(url)
            .call()
            .map_err(|e| http_err(url, e))?;
        let total = resp.body().content_length();
        let mut reader = resp.into_body().into_reader();
        let mut file = std::fs::File::create(&part)?;
        let mut hasher = Hasher::new(expect);
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        let mut last = Instant::now();
        progress(0, total);
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(CmdError::Cancelled("the download was cancelled".into()));
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| CmdError::Io(format!("download of {url} broke off: {e}")))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
            done += n as u64;
            if last.elapsed() >= Duration::from_millis(250) {
                progress(done, total);
                last = Instant::now();
            }
        }
        file.sync_all()?;
        drop(file);
        progress(done, total);
        if let Some(t) = total {
            if done < t {
                return Err(CmdError::Io(format!(
                    "download of {url} stopped at {done} of {t} bytes"
                )));
            }
        }
        verify(
            expect,
            hasher.hex().as_deref(),
            &crate::install::display_name(dest),
        )?;
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        std::fs::rename(&part, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_verifies() {
        let h = sha256_hex(b"abc");
        assert_eq!(
            h,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verify(&Expect::Sha256(h.to_uppercase()), Some(&h), "x").is_ok());
        assert!(matches!(
            verify(&Expect::Sha256("00".into()), Some(&h), "x"),
            Err(CmdError::Invalid(_))
        ));
        assert!(verify(&Expect::Unchecked, None, "x").is_ok());
        let mut s1 = Hasher::new(&Expect::Sha1(String::new()));
        s1.update(b"abc");
        assert_eq!(
            s1.hex().as_deref(),
            Some("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
    }
}
