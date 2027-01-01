//! Installing a download: fetch and verify, unpack (moving an old copy aside on update),
//! configure, and install from a zip the user picked.

use super::*;

pub(super) struct Run<'a> {
    pub(super) tool: Tool,
    pub(super) emit: &'a dyn Fn(InstallProgress),
}

impl Run<'_> {
    pub(super) fn phase(&self, phase: &str, line: Option<String>) {
        (self.emit)(InstallProgress {
            tool: self.tool,
            phase: phase.into(),
            done: 0,
            total: None,
            line,
        });
    }
    pub(super) fn bytes(&self, done: u64, total: Option<u64>) {
        (self.emit)(InstallProgress {
            tool: self.tool,
            phase: "download".into(),
            done,
            total,
            line: None,
        });
    }
    pub(super) fn line(&self, phase: &str, l: String) {
        self.phase(phase, Some(l));
    }
}

pub(super) fn expect_for(c: &Checksum) -> CmdResult<Expect> {
    Ok(match c {
        Checksum::Sha256(h) => Expect::Sha256(h.clone()),
        Checksum::None => Expect::Unchecked,
        Checksum::Sha256List { url, file } => {
            let text = download::get_text(url)?;
            let h = catalog::checksum_from_list(&text, file.as_deref()).ok_or_else(|| {
                CmdError::invalid(format!(
                    "no SHA-256 for {} in {url}",
                    file.as_deref().unwrap_or("the download")
                ))
            })?;
            Expect::Sha256(h)
        }
    })
}

pub(super) fn fetch_pkg(run: &Run, p: &Pkg, downloads: &Path) -> CmdResult<PathBuf> {
    run.phase(
        "verify",
        Some(format!("Getting the checksum for {}", p.label)),
    );
    let expect = expect_for(&p.checksum)?;
    let file = downloads.join(p.url.rsplit('/').next().unwrap_or("download.bin"));
    run.phase("download", Some(format!("Downloading {}", p.url)));
    download::download(&p.url, &file, &expect, &CANCEL, &mut |d, t| run.bytes(d, t))?;
    run.phase(
        "verify",
        Some(match expect {
            Expect::Unchecked => {
                "No checksum is published for this file; downloaded over HTTPS.".into()
            }
            Expect::Sha256(_) => "SHA-256 matches.".into(),
            Expect::Sha1(_) => "SHA-1 matches.".into(),
        }),
    );
    Ok(file)
}

pub(super) fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_file(&p, name) {
                return Some(f);
            }
        } else if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return Some(p);
        }
    }
    None
}

/// Makes a freshly installed version the selected one when nothing valid is selected yet, and
/// says whether it did. Never in Laragon mode, where laragon.ini seeds the selection. For PHP
/// this only records the choice (the caller wires Apache); the user PATH is left alone.
pub(super) fn select_if_unset(state: &AppState, key: &str, folder: &str) -> bool {
    if state.mode() == Mode::Laragon || folder.is_empty() {
        return false;
    }
    let root = state.root();
    let mut cfg = state.cfg_mut();
    let dir = root.join("bin").join(key);
    if cfg.versions.get(key).is_some_and(|f| dir.join(f).is_dir()) {
        return false;
    }
    cfg.versions.insert(key.into(), folder.into());
    config::save(&state.paths, &cfg).is_ok()
}

/// Installs `version` (or the recommended one) of `tool`, streaming progress through `emit`.
pub fn install(
    state: &AppState,
    tool: Tool,
    version: Option<String>,
    emit: &dyn Fn(InstallProgress),
) -> CmdResult<InstallReport> {
    install_or_update(state, tool, version, false, emit)
}

/// Replaces a single-copy tool (Composer, Mailpit, cloudflared, Adminer) with the newest
/// release, backing up the old file first. Versioned tools install side by side instead.
pub fn update(
    state: &AppState,
    tool: Tool,
    emit: &dyn Fn(InstallProgress),
) -> CmdResult<InstallReport> {
    if !updates::SINGLE.contains(&tool) {
        return Err(CmdError::invalid(format!(
            "{tool:?} installs new versions side by side; it is not updated in place"
        )));
    }
    install_or_update(state, tool, None, true, emit)
}

pub(super) fn install_or_update(
    state: &AppState,
    tool: Tool,
    version: Option<String>,
    replace: bool,
    emit: &dyn Fn(InstallProgress),
) -> CmdResult<InstallReport> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(CmdError::Busy("another install is already running".into()));
    }
    CANCEL.store(false, Ordering::SeqCst);
    let run = Run { tool, emit };
    let result = match tool {
        Tool::Nvm | Tool::Git | Tool::Vcredist | Tool::Dbeaver => winget(&run, tool),
        _ => install_pkg(state, &run, tool, version, replace),
    };
    RUNNING.store(false, Ordering::SeqCst);
    if result.is_ok() {
        state.reload();
    }
    result
}

/// The file an in-place update moves aside (and backs up) before unpacking the new one.
pub(super) fn replaced_file(root: &Path, p: &Pkg) -> PathBuf {
    match &p.layout {
        Layout::File(_) => target(root, p),
        _ => installed_marker(root, p),
    }
}

/// Copies `file` to the backups folder, then renames it to `<file>.old` (a running exe can be
/// renamed but not overwritten). Returns the `.old` path and the backup.
pub(super) fn move_aside(file: &Path, backups: &Path) -> CmdResult<(PathBuf, PathBuf)> {
    let backup = crate::util::fs::backup_file(file, backups, "an update")?;
    let old = file.with_file_name(format!(
        "{}.old",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    let _ = std::fs::remove_file(&old);
    std::fs::rename(file, &old)
        .map_err(|e| CmdError::Io(format!("cannot move {} aside: {e}", file.display())))?;
    Ok((old, backup))
}

pub(super) fn install_pkg(
    state: &AppState,
    run: &Run,
    tool: Tool,
    version: Option<String>,
    replace: bool,
) -> CmdResult<InstallReport> {
    let root = state.root();
    if !config::validate_root(&root) {
        return Err(CmdError::invalid("choose or create a stack folder first"));
    }
    let list = catalog_for(tool, false)?;
    let pkg = match &version {
        Some(v) => list.iter().find(|p| &p.version == v || &p.folder == v),
        None => list.iter().find(|p| p.recommended).or(list.first()),
    }
    .cloned()
    .ok_or_else(|| {
        CmdError::not_found(format!(
            "no download found for {tool:?} {}",
            version.unwrap_or_default()
        ))
    })?;
    let dest = target(&root, &pkg);
    let present = installed_marker(&root, &pkg).exists();
    if present && !replace {
        return Err(CmdError::invalid(format!(
            "{} is already installed in {}",
            pkg.label,
            dest.display()
        )));
    }
    if replace && !present {
        return Err(CmdError::not_found(format!(
            "{tool:?} is not installed, so there is nothing to update"
        )));
    }
    let downloads = state.paths.home.join("downloads");
    let file = fetch_pkg(run, &pkg, &downloads)?;

    // an update moves the old copy aside only now, once the new one is downloaded and verified
    let aside = if replace {
        let old = replaced_file(&root, &pkg);
        let (moved, backup) = move_aside(&old, &state.paths.backups)?;
        run.line(
            "extract",
            format!("Backed up {} to {}", old.display(), backup.display()),
        );
        Some((old, moved, backup))
    } else {
        None
    };
    run.phase("extract", Some(format!("Unpacking to {}", dest.display())));
    let placed = (|| -> CmdResult<()> {
        match &pkg.layout {
            Layout::File(_) => {
                if let Some(d) = dest.parent() {
                    std::fs::create_dir_all(d)?;
                }
                std::fs::rename(&file, &dest)
                    .or_else(|_| std::fs::copy(&file, &dest).map(|_| ()))?;
            }
            layout => {
                let merge = pkg.folder.is_empty();
                let n = extract::extract(&file, &dest, layout, merge)?;
                run.line("extract", format!("{n} files"));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&file);
    if let Err(e) = placed {
        if let Some((old, moved, _)) = &aside {
            let _ = std::fs::remove_file(old);
            let _ = std::fs::rename(moved, old);
        }
        return Err(e);
    }

    let mut fcgid = None;
    if let Some(extra) = pkg.extra.as_deref() {
        fcgid = fetch_fcgid(run, extra, &downloads);
    }
    let mut report = configure(
        state,
        run,
        pkg.tool,
        &dest,
        &pkg.folder,
        &pkg.version,
        fcgid.as_ref().map(|(so, _)| so.as_path()),
    );
    if let Some((_, tmp)) = fcgid {
        let _ = std::fs::remove_dir_all(tmp);
    }
    report.verified = pkg.checksum != Checksum::None;
    if let Some((_, moved, backup)) = aside {
        report.notes.insert(
            0,
            format!(
                "Updated to {}. The old copy is backed up at {}.",
                pkg.label,
                backup.display()
            ),
        );
        // still running (Mailpit, a share's cloudflared): the .old file stays until it stops
        if std::fs::remove_file(&moved).is_err() {
            report
                .notes
                .push("The old copy is still running. Restart it to use the new version.".into());
        }
    }
    Ok(report)
}

/// Downloads and unpacks mod_fcgid; returns the `.so` and the temp folder to delete afterwards.
pub(super) fn fetch_fcgid(run: &Run, extra: &Pkg, downloads: &Path) -> Option<(PathBuf, PathBuf)> {
    let go = || -> CmdResult<(PathBuf, PathBuf)> {
        let f = fetch_pkg(run, extra, downloads)?;
        let tmp = downloads.join(format!("{}-unpacked", extra.label));
        let _ = std::fs::remove_dir_all(&tmp);
        extract::extract(&f, &tmp, &Layout::Flat, false)?;
        let _ = std::fs::remove_file(&f);
        let so = find_file(&tmp, "mod_fcgid.so")
            .ok_or_else(|| CmdError::not_found("the mod_fcgid zip had no mod_fcgid.so"))?;
        Ok((so, tmp))
    };
    match go() {
        Ok(v) => Some(v),
        Err(e) => {
            run.line("setup", format!("mod_fcgid: {e}"));
            None
        }
    }
}

/// The configuration step shared by downloads and zips: php.ini, httpd.conf, my.ini and data
/// folder, composer.bat, then a run check.
pub(super) fn configure(
    state: &AppState,
    run: &Run,
    tool: Tool,
    dest: &Path,
    folder: &str,
    version: &str,
    fcgid_so: Option<&Path>,
) -> InstallReport {
    let root = state.root();
    run.phase("setup", Some("Configuring".into()));
    let mut warnings = Vec::new();
    let o = match tool {
        Tool::Php => {
            let cacert = post::cacert_path(&root);
            let ca = cabundle::files(&root);
            let ca_lock = cabundle::lock();
            if let Err(e) = cabundle::ensure_split(&root) {
                warnings.push(format!("Could not read the CA bundle: {e}"));
            }
            if !ca.upstream.is_file() {
                if let Some(dir) = ca.upstream.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = fetch_cacert(run, &ca.upstream) {
                    warnings.push(format!("Could not fetch the CA bundle, so PHP's HTTPS requests may fail certificate checks: {e}"));
                }
            }
            if let Err(e) = cabundle::rebuild(&root) {
                warnings.push(format!("Could not write the CA bundle: {e}"));
            }
            drop(ca_lock);
            let mut o = post::setup_php(dest, cacert.exists().then_some(cacert.as_path()));
            if select_if_unset(state, "php", folder) {
                o.notes.push("Selected as the stack's PHP. Use Add to PATH for new terminals.".into());
            } else if state.cfg().versions.get("php").is_none_or(|f| f != folder) {
                o.notes.push("Switch to it on the PHP page to use it.".into());
            }
            o
        }
        Tool::Apache => {
            let www = crate::ops::sites::sites_dir(state);
            let o = post::setup_apache(dest, &root, &www, state.mode() == Mode::Laragon, fcgid_so, &state.paths.backups);
            let _ = select_if_unset(state, "apache", folder);
            o
        }
        Tool::Mysql | Tool::Mariadb => {
            let mariadb = tool == Tool::Mariadb || folder.to_ascii_lowercase().starts_with("mariadb");
            let o = post::setup_db(dest, &root.join("data"), mariadb, version, &mut |l| run.line("setup", l));
            let _ = select_if_unset(state, "mysql", folder);
            o
        }
        Tool::Postgresql => {
            let mut o = post::setup_postgres(dest, &root.join("data"), version, &mut |l| run.line("setup", l));
            let _ = select_if_unset(state, "postgresql", folder);
            let manifest = state.paths.services.join("postgresql.toml");
            match post::enable_service(&manifest, &state.paths.backups) {
                Ok(true) => o.notes.push("Turned the PostgreSQL service on: it shows on the Dashboard and starts with Start all.".into()),
                Ok(false) => {}
                Err(e) => o.warnings.push(format!("Could not turn the service on in {}: {e}", manifest.display())),
            }
            o
        }
        Tool::Composer => post::setup_composer(dest.parent().unwrap_or(dest)),
        Tool::Heidisql => post::Outcome {
            notes: vec!["Opens from the Databases page with Pilotlight's MySQL login. Portable: its saved sessions stay in bin\\heidisql.".into()],
            warnings: Vec::new(),
        },
        Tool::Adminer => {
            let mut o = post::setup_adminer(dest.parent().unwrap_or(dest), &state.paths.backups);
            // the vhost is written now; the hosts line waits for the Sites page's Apply (UAC)
            match crate::ops::sites::sync_vhosts(state) {
                Ok(()) => {
                    if let Some(url) = crate::ops::sites::adminer_url(state) {
                        o.notes.push(format!("Served at {url}. Apply on the Sites page adds it to the hosts file."));
                    }
                }
                Err(e) => o.warnings.push(format!("Could not write Adminer's site file: {e}")),
            }
            o
        }
        Tool::Node => post::setup_node(dest),
        Tool::Nginx => {
            let o = post::setup_nginx(dest, &root, &state.paths.backups);
            let _ = select_if_unset(state, "nginx", folder);
            o
        }
        Tool::Redis | Tool::Memcached => {
            let name = catalog::bin_dir(tool);
            let mut o = if tool == Tool::Redis { post::setup_redis(dest) } else { post::setup_memcached(dest) };
            let _ = select_if_unset(state, name, folder);
            let manifest = state.paths.services.join(format!("{name}.toml"));
            match post::enable_service(&manifest, &state.paths.backups) {
                Ok(true) => o.notes.push(format!("Turned the {} service on: it shows on the Dashboard and starts with Start all.", if tool == Tool::Redis { "Redis" } else { "Memcached" })),
                Ok(false) => {}
                Err(e) => o.warnings.push(format!("Could not turn the service on in {}: {e}", manifest.display())),
            }
            o
        }
        _ => post::Outcome::default(),
    };
    let mut notes = o.notes;
    warnings.extend(o.warnings);
    if tool == Tool::Apache
        && state.mode() == Mode::Standalone
        && !root
            .join("etc")
            .join("pilotlight")
            .join("modules")
            .join("mod_fcgid.so")
            .exists()
    {
        warnings.push("mod_fcgid.so is missing, so Apache cannot run PHP. Put it in etc\\pilotlight\\modules (from apachelounge.com).".into());
    }
    // standalone: wire PHP into Apache as soon as both exist, whichever was installed second
    if state.mode() == Mode::Standalone && matches!(tool, Tool::Apache | Tool::Php) {
        let other_present = match tool {
            Tool::Apache => !crate::php::discover::discover(&root).is_empty(),
            _ => !detect::version_folders(&root.join("bin").join("apache"), "bin\\httpd.exe")
                .is_empty(),
        };
        state.reload();
        if other_present {
            match crate::commands::ensure_apache_include_op(state) {
                Ok(_) => notes.push("Apache runs PHP through Pilotlight's config.".into()),
                Err(e) => warnings.push(format!(
                    "Could not wire PHP into Apache: {e}. The PHP page offers the Include line."
                )),
            }
        } else if tool == Tool::Apache {
            notes.push("Install PHP next; Pilotlight wires it into Apache automatically.".into());
        }
    }
    InstallReport {
        tool,
        version: version.to_string(),
        path: dest.to_string_lossy().into_owned(),
        notes,
        warnings,
        verified: true,
    }
}

/// The exe that proves a folder holds `tool`.
pub(super) fn proof_exe(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Php => Some("php.exe"),
        Tool::Apache => Some("bin\\httpd.exe"),
        Tool::Mysql | Tool::Mariadb => Some("bin\\mysqld.exe"),
        Tool::Postgresql => Some("bin\\postgres.exe"),
        Tool::Node => Some("node.exe"),
        Tool::Nginx => Some("nginx.exe"),
        Tool::Redis => Some("redis-server.exe"),
        Tool::Memcached => Some("memcached.exe"),
        _ => None,
    }
}

/// Folder name for a zip the user picked (pure): its file name without `.zip`, refusing names
/// that could escape `bin\<tool>`.
pub fn folder_from_zip(zip: &Path) -> CmdResult<String> {
    let stem = zip
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ok = !stem.is_empty()
        && !stem.starts_with('.')
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    if !ok {
        return Err(CmdError::invalid(format!(
            "rename the zip to something like mysql-8.4.6-winx64.zip first (got {stem})"
        )));
    }
    Ok(stem)
}

/// Installs a zip the user downloaded themselves (MySQL, whose site blocks automated
/// downloads, or any PHP/Apache/Node/MariaDB build). Unpacked and configured like a download.
pub fn install_from_zip(
    state: &AppState,
    tool: Tool,
    zip: &Path,
    emit: &dyn Fn(InstallProgress),
) -> CmdResult<InstallReport> {
    let exe = proof_exe(tool)
        .ok_or_else(|| CmdError::invalid("this tool is not installed from a zip"))?;
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(CmdError::Busy("another install is already running".into()));
    }
    CANCEL.store(false, Ordering::SeqCst);
    let run = Run { tool, emit };
    let result = (|| {
        let root = state.root();
        if !config::validate_root(&root) {
            return Err(CmdError::invalid("choose or create a stack folder first"));
        }
        if !zip.is_file() {
            return Err(CmdError::not_found(format!("{} not found", zip.display())));
        }
        let folder = folder_from_zip(zip)?;
        let dest = root.join("bin").join(catalog::bin_dir(tool)).join(&folder);
        if dest.exists() {
            return Err(CmdError::invalid(format!(
                "{} already exists",
                dest.display()
            )));
        }
        // Apache Lounge zips keep Apache in Apache24\; everything else is one top folder or flat
        let layout = if zip_has_top(zip, "Apache24") {
            Layout::Subdir("Apache24".into())
        } else {
            Layout::StripTop
        };
        run.phase("extract", Some(format!("Unpacking to {}", dest.display())));
        let n = extract::extract(zip, &dest, &layout, false)?;
        run.line("extract", format!("{n} files"));
        if !dest.join(exe).is_file() {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(CmdError::invalid(format!(
                "that zip has no {exe}; is it the right download?"
            )));
        }
        let mut fcgid = None;
        if tool == Tool::Apache
            && !root
                .join("etc")
                .join("pilotlight")
                .join("modules")
                .join("mod_fcgid.so")
                .exists()
        {
            if let Ok(Some(p)) = catalog_for(Tool::Apache, false).map(|l| l.into_iter().next()) {
                if let Some(extra) = p.extra.as_deref() {
                    fcgid = fetch_fcgid(&run, extra, &state.paths.home.join("downloads"));
                }
            }
        }
        let version = crate::php::discover::parse_version(&folder);
        let report = configure(
            state,
            &run,
            tool,
            &dest,
            &folder,
            &version,
            fcgid.as_ref().map(|(so, _)| so.as_path()),
        );
        if let Some((_, tmp)) = fcgid {
            let _ = std::fs::remove_dir_all(tmp);
        }
        Ok(report)
    })();
    RUNNING.store(false, Ordering::SeqCst);
    if result.is_ok() {
        state.reload();
    }
    result
}

pub(super) fn zip_has_top(zip: &Path, top: &str) -> bool {
    let Ok(f) = std::fs::File::open(zip) else {
        return false;
    };
    let Ok(mut a) = ::zip::ZipArchive::new(std::io::BufReader::new(f)) else {
        return false;
    };
    (0..a.len()).any(|i| {
        a.by_index(i)
            .ok()
            .and_then(|e| e.enclosed_name())
            .is_some_and(|n| {
                n.components()
                    .next()
                    .is_some_and(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(top))
            })
    })
}

pub(super) fn fetch_cacert(run: &Run, dest: &Path) -> CmdResult<()> {
    run.phase(
        "download",
        Some("Downloading the CA bundle from curl.se".into()),
    );
    let sums = download::get_text(post::CACERT_SHA_URL)?;
    let sha = catalog::checksum_from_list(&sums, Some("cacert.pem"))
        .or_else(|| catalog::checksum_from_list(&sums, None))
        .ok_or_else(|| CmdError::invalid("no SHA-256 in cacert.pem.sha256"))?;
    download::download(
        post::CACERT_URL,
        dest,
        &Expect::Sha256(sha),
        &CANCEL,
        &mut |d, t| run.bytes(d, t),
    )
}
