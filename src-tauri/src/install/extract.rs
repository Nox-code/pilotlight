//! Unzips a download into its final folder: into a hidden temp folder next to it first, then one
//! rename, so a half-extracted tool never looks installed. Unsafe entry names (`..`, absolute
//! paths) fail the whole extract.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::error::CmdError;
use crate::install::catalog::Layout;

/// The first path component of an entry name, if it has more than one.
fn top_of(p: &Path) -> Option<String> {
    let mut c = p.components();
    let first = c.next()?;
    c.next()?;
    match first {
        Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// Where an entry lands relative to the target folder, or `None` to skip it (pure).
/// `top` is the single top-level folder shared by every entry, when there is one.
pub fn map_entry(name: &Path, layout: &Layout, top: Option<&str>) -> Option<PathBuf> {
    let strip = |p: &Path, first: &str| -> Option<PathBuf> {
        let mut c = p.components();
        match c.next() {
            Some(Component::Normal(s)) if s.to_string_lossy().eq_ignore_ascii_case(first) => {
                let rest: PathBuf = c.collect();
                (!rest.as_os_str().is_empty()).then_some(rest)
            }
            _ => None,
        }
    };
    match layout {
        Layout::Flat | Layout::File(_) => Some(name.to_path_buf()),
        Layout::StripTop => match top {
            Some(t) => strip(name, t),
            None => Some(name.to_path_buf()),
        },
        // `a/b` keeps only what is under a/b (Memcached's zip: `<top>/bin`)
        Layout::Subdir(d) => d
            .split('/')
            .filter(|p| !p.is_empty())
            .try_fold(name.to_path_buf(), |p, part| strip(&p, part)),
        // under the shared top folder, only the named first-level folders
        Layout::Pick(keep) => {
            let rel = strip(name, top?)?;
            let first = rel
                .components()
                .next()?
                .as_os_str()
                .to_string_lossy()
                .into_owned();
            keep.iter()
                .any(|k| k.eq_ignore_ascii_case(&first))
                .then_some(rel)
        }
    }
}

fn remove_dir_quiet(p: &Path) {
    if p.exists() {
        let _ = std::fs::remove_dir_all(p);
    }
}

/// Extracts `zip` into `dest`, which must not exist yet (or, with `merge`, may exist: then
/// files are written into it, never replacing existing ones; used for unversioned tools like
/// Mailpit that live directly in `bin\mailpit`). Returns the number of files written.
pub fn extract(zip: &Path, dest: &Path, layout: &Layout, merge: bool) -> Result<usize, CmdError> {
    if dest.exists() && !merge {
        return Err(CmdError::invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| CmdError::invalid("no parent folder"))?;
    std::fs::create_dir_all(parent)?;
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{name}.pilotlight-tmp"));
    remove_dir_quiet(&tmp);
    let result = extract_into(zip, &tmp, layout).and_then(|n| {
        if dest.exists() {
            merge_into(&tmp, dest)?;
            remove_dir_quiet(&tmp);
        } else {
            std::fs::rename(&tmp, dest).map_err(|e| {
                CmdError::Io(format!(
                    "cannot move the extracted files to {}: {e}",
                    dest.display()
                ))
            })?;
        }
        Ok(n)
    });
    if result.is_err() {
        remove_dir_quiet(&tmp);
    }
    result
}

fn extract_into(zip: &Path, out: &Path, layout: &Layout) -> Result<usize, CmdError> {
    let file = std::fs::File::open(zip)?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| CmdError::invalid(format!("{} is not a valid zip: {e}", zip.display())))?;
    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| CmdError::invalid(format!("zip entry {i}: {e}")))?;
        let raw = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        let safe = entry
            .enclosed_name()
            .ok_or_else(|| CmdError::invalid(format!("the zip has an unsafe entry name: {raw}")))?;
        names.push((safe, entry.is_dir()));
    }
    // one shared top folder (StripTop): every entry starts with it and at least one is nested
    let tops: std::collections::BTreeSet<String> = names
        .iter()
        .map(|(n, _)| {
            n.components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        })
        .collect();
    let top = if tops.len() == 1 {
        names.iter().find_map(|(n, _)| top_of(n))
    } else {
        None
    };
    std::fs::create_dir_all(out)?;
    let mut written = 0;
    for (i, (name, is_dir)) in names.iter().enumerate() {
        let Some(rel) = map_entry(name, layout, top.as_deref()) else {
            continue;
        };
        let target = out.join(&rel);
        if *is_dir {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(d) = target.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CmdError::invalid(format!("zip entry {i}: {e}")))?;
        let mut f = std::fs::File::create(&target)?;
        let mut buf = vec![0u8; 128 * 1024];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| CmdError::invalid(format!("cannot unpack {}: {e}", name.display())))?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut f, &buf[..n])?;
        }
        written += 1;
    }
    if written == 0 {
        return Err(CmdError::invalid(format!(
            "{} had nothing to extract",
            zip.display()
        )));
    }
    Ok(written)
}

/// Moves files from `from` into `to`, keeping anything already in `to`.
fn merge_into(from: &Path, to: &Path) -> Result<(), CmdError> {
    for e in std::fs::read_dir(from)?.flatten() {
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            std::fs::create_dir_all(&target)?;
            merge_into(&e.path(), &target)?;
        } else if !target.exists() {
            std::fs::rename(e.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(path: &Path, entries: &[&str]) {
        let f = std::fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for e in entries {
            if e.ends_with('/') {
                w.add_directory(e.trim_end_matches('/'), opts).unwrap();
            } else {
                w.start_file(*e, opts).unwrap();
                w.write_all(e.as_bytes()).unwrap();
            }
        }
        w.finish().unwrap();
    }

    #[test]
    fn maps_entries_per_layout() {
        let p = Path::new("Apache24/bin/httpd.exe");
        assert_eq!(
            map_entry(p, &Layout::Subdir("apache24".into()), None),
            Some(PathBuf::from("bin/httpd.exe"))
        );
        assert_eq!(
            map_entry(
                Path::new("ReadMe.txt"),
                &Layout::Subdir("Apache24".into()),
                None
            ),
            None
        );
        assert_eq!(map_entry(p, &Layout::Flat, None), Some(p.to_path_buf()));
        assert_eq!(
            map_entry(p, &Layout::StripTop, Some("Apache24")),
            Some(PathBuf::from("bin/httpd.exe"))
        );
        assert_eq!(
            map_entry(Path::new("Apache24"), &Layout::StripTop, Some("Apache24")),
            None
        );
        let mc = Layout::Subdir("memcached-1.6.8-win64-mingw/bin".into());
        assert_eq!(
            map_entry(
                Path::new("memcached-1.6.8-win64-mingw/bin/memcached.exe"),
                &mc,
                None
            ),
            Some(PathBuf::from("memcached.exe"))
        );
        assert_eq!(
            map_entry(
                Path::new("memcached-1.6.8-win64-mingw/include/config.h"),
                &mc,
                None
            ),
            None
        );
        assert_eq!(
            map_entry(Path::new("memcached-1.6.8-win64-mingw/bin"), &mc, None),
            None
        );
    }

    #[test]
    fn strips_a_single_top_folder() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("node.zip");
        make_zip(
            &z,
            &[
                "node-v24-win-x64/",
                "node-v24-win-x64/node.exe",
                "node-v24-win-x64/node_modules/npm/x.js",
            ],
        );
        let dest = d.path().join("bin").join("nodejs").join("node-v24-win-x64");
        assert_eq!(extract(&z, &dest, &Layout::StripTop, false).unwrap(), 2);
        assert!(dest.join("node.exe").is_file());
        assert!(dest.join("node_modules/npm/x.js").is_file());
        // no temp folder left behind, and a second extract refuses
        let left: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 1);
        assert!(matches!(
            extract(&z, &dest, &Layout::StripTop, false),
            Err(CmdError::Invalid(_))
        ));
    }

    #[test]
    fn flat_zip_keeps_root_files_with_strip_top() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("php.zip");
        make_zip(&z, &["php.exe", "ext/php_curl.dll"]);
        let dest = d.path().join("php-8.4");
        extract(&z, &dest, &Layout::StripTop, false).unwrap();
        assert!(dest.join("php.exe").is_file() && dest.join("ext/php_curl.dll").is_file());
    }

    #[test]
    fn subdir_only_takes_that_folder() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("httpd.zip");
        make_zip(
            &z,
            &[
                "ReadMe.txt",
                "-- Win64 VS18 --",
                "Apache24/bin/httpd.exe",
                "Apache24/conf/httpd.conf",
            ],
        );
        let dest = d.path().join("httpd-2.4.71");
        assert_eq!(
            extract(&z, &dest, &Layout::Subdir("Apache24".into()), false).unwrap(),
            2
        );
        assert!(dest.join("bin/httpd.exe").is_file() && !dest.join("ReadMe.txt").exists());
    }

    #[test]
    fn pick_keeps_only_the_named_folders_under_the_top() {
        let keep = Layout::Pick(vec!["bin".into(), "lib".into(), "share".into()]);
        assert_eq!(
            map_entry(Path::new("pgsql/bin/postgres.exe"), &keep, Some("pgsql")),
            Some(PathBuf::from("bin/postgres.exe"))
        );
        assert_eq!(
            map_entry(
                Path::new("pgsql/pgAdmin 4/runtime/pgAdmin4.exe"),
                &keep,
                Some("pgsql")
            ),
            None
        );
        assert_eq!(
            map_entry(Path::new("pgsql/server_license.txt"), &keep, Some("pgsql")),
            None
        );
        assert_eq!(
            map_entry(Path::new("bin/postgres.exe"), &keep, None),
            None,
            "no shared top folder: nothing matches"
        );
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("pg.zip");
        make_zip(
            &z,
            &[
                "pgsql/bin/postgres.exe",
                "pgsql/share/timezone/UTC",
                "pgsql/pgAdmin 4/x.exe",
                "pgsql/doc/index.html",
                "pgsql/server_license.txt",
            ],
        );
        let dest = d.path().join("postgresql-18.7");
        assert_eq!(extract(&z, &dest, &keep, false).unwrap(), 2);
        assert!(
            dest.join("bin/postgres.exe").is_file() && dest.join("share/timezone/UTC").is_file()
        );
        assert!(!dest.join("pgAdmin 4").exists() && !dest.join("doc").exists());
    }

    #[test]
    fn unsafe_names_fail_and_leave_nothing() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("evil.zip");
        make_zip(&z, &["ok.txt", "../evil.txt"]);
        let dest = d.path().join("out").join("tool");
        assert!(matches!(
            extract(&z, &dest, &Layout::Flat, false),
            Err(CmdError::Invalid(_))
        ));
        assert!(!dest.exists());
        assert!(!d.path().join("evil.txt").exists());
        assert_eq!(
            std::fs::read_dir(d.path().join("out")).unwrap().count(),
            0,
            "temp folder cleaned up"
        );
    }

    #[test]
    fn merge_keeps_existing_files() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("mailpit.zip");
        make_zip(&z, &["mailpit.exe", "LICENSE"]);
        let dest = d.path().join("mailpit");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("LICENSE"), "mine").unwrap();
        extract(&z, &dest, &Layout::Flat, true).unwrap();
        assert!(dest.join("mailpit.exe").is_file());
        assert_eq!(
            std::fs::read_to_string(dest.join("LICENSE")).unwrap(),
            "mine"
        );
    }
}
