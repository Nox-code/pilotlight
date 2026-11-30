//! Log tailing: `read_chunk` (tail / offset / truncation reset) and source lookup.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::CmdError;
use crate::types::{LogChunk, LogSource};

pub const DEFAULT_MAX_BYTES: u64 = 65536;
/// Upper bound for one `read_log` request.
pub const MAX_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// Finds a declared log source by id; only declared paths are ever readable.
pub fn resolve_source<'a>(sources: &'a [LogSource], id: &str) -> Result<&'a LogSource, CmdError> {
    sources
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| CmdError::not_found(format!("unknown log source: {id}")))
}

/// Length of the longest prefix of `b` that does not end inside a UTF-8 multi-byte sequence.
fn complete_prefix_len(b: &[u8]) -> usize {
    let n = b.len();
    for back in 1..=n.min(3) {
        let byte = b[n - back];
        if byte & 0xC0 == 0x80 {
            continue; // continuation byte, keep looking for its lead
        }
        let need = match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if need > back { n - back } else { n };
    }
    n
}

/// Reads a chunk of `path`.
/// - `offset = None`: the last `max_bytes` (default 64 KiB).
/// - `offset = Some(o)`: bytes from `o`; if the file is now smaller than `o` it was truncated or
///   rotated, so the tail is returned with `reset = true`.
/// - Missing file: `exists = false`, empty text.
///
/// The returned `offset` is where the next call should continue.
pub fn read_chunk(
    path: &Path,
    offset: Option<u64>,
    max_bytes: Option<u64>,
) -> Result<LogChunk, CmdError> {
    let max = max_bytes.filter(|&m| m > 0).unwrap_or(DEFAULT_MAX_BYTES);
    let path_s = path.to_string_lossy().into_owned();
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogChunk {
                path: path_s,
                exists: false,
                offset: 0,
                size: 0,
                text: String::new(),
                reset: false,
            })
        }
        Err(e) => return Err(e.into()),
    };
    let size = f.metadata()?.len();
    let (start, reset) = match offset {
        None => (size.saturating_sub(max), false),
        Some(o) if o > size => (size.saturating_sub(max), true),
        Some(o) => (o, false),
    };
    let want = (size - start).min(max) as usize;
    f.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; want];
    let mut got = 0;
    while got < want {
        let n = f.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    buf.truncate(got);

    // A tail may start in the middle of a character: drop the stray continuation bytes.
    let mut begin = 0;
    if offset.is_none() || reset {
        while begin < buf.len() && begin < 3 && buf[begin] & 0xC0 == 0x80 {
            begin += 1;
        }
    }
    let end = begin + complete_prefix_len(&buf[begin..]);
    let text = String::from_utf8_lossy(&buf[begin..end]).into_owned();
    Ok(LogChunk {
        path: path_s,
        exists: true,
        offset: start + end as u64,
        size,
        text,
        reset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, s: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, s).unwrap();
        p
    }

    #[test]
    fn missing_file_does_not_exist() {
        let d = tempfile::tempdir().unwrap();
        let c = read_chunk(&d.path().join("none.log"), None, None).unwrap();
        assert!(!c.exists && c.text.is_empty() && !c.reset);
    }

    #[test]
    fn tail_returns_last_bytes_then_offset_continues() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), "a.log", "0123456789");
        let c = read_chunk(&p, None, Some(4)).unwrap();
        assert_eq!(
            (c.text.as_str(), c.offset, c.size, c.reset),
            ("6789", 10, 10, false)
        );
        std::fs::write(&p, "0123456789abc").unwrap();
        let c2 = read_chunk(&p, Some(c.offset), None).unwrap();
        assert_eq!((c2.text.as_str(), c2.offset, c2.reset), ("abc", 13, false));
        let c3 = read_chunk(&p, Some(c2.offset), None).unwrap();
        assert_eq!((c3.text.as_str(), c3.offset), ("", 13));
    }

    #[test]
    fn truncation_sets_reset_and_returns_tail() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), "a.log", "short");
        let c = read_chunk(&p, Some(100), None).unwrap();
        assert!(c.reset);
        assert_eq!((c.text.as_str(), c.offset), ("short", 5));
    }

    #[test]
    fn offset_reads_in_bounded_pieces() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), "a.log", "abcdefgh");
        let c = read_chunk(&p, Some(2), Some(3)).unwrap();
        assert_eq!((c.text.as_str(), c.offset), ("cde", 5));
    }

    #[test]
    fn multibyte_characters_are_not_split() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), "a.log", "aéb"); // a, 0xC3 0xA9, b
                                                 // tail of 2 bytes starts on the continuation byte of é
        let c = read_chunk(&p, None, Some(2)).unwrap();
        assert_eq!(c.text, "b");
        // chunk ending after the lead byte of é must not emit U+FFFD
        let c = read_chunk(&p, Some(0), Some(2)).unwrap();
        assert_eq!((c.text.as_str(), c.offset), ("a", 1));
        let c = read_chunk(&p, Some(c.offset), Some(8)).unwrap();
        assert_eq!(c.text, "éb");
    }

    #[test]
    fn resolve_only_declared_sources() {
        let s = vec![LogSource {
            id: "apache:error".into(),
            label: "Error".into(),
            path: "x".into(),
        }];
        assert!(resolve_source(&s, "apache:error").is_ok());
        assert!(matches!(
            resolve_source(&s, "../etc"),
            Err(CmdError::NotFound(_))
        ));
    }
}
