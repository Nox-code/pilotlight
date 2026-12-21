//! The Setup page's installer: checks what the stack has, downloads missing tools into
//! `{root}\bin\<tool>\<version>` (checksummed, unpacked atomically, then configured), and runs
//! winget for the few things that are system installs (Git, nvm, the VC++ runtime).
//!
//! One install at a time; it takes no operation lock (downloads take minutes), like the new
//! site wizard.

pub mod cabundle;
pub mod catalog;
pub mod detect;
pub mod download;
pub mod extract;
pub mod post;
pub mod remove;
pub mod updates;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use catalog::{Checksum, Layout, Pkg};
use download::Expect;

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{
    AvailableVersion, CacertStatus, InstallProgress, InstallReport, Mode, SetupState, Tool,
    ToolUpdate,
};

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().trim_end_matches(".part").to_string())
        .unwrap_or_default()
}

/// Node source preference values.
pub const NODE_SOURCES: &[&str] = &["auto", "system", "pilotlight"];

/// Proposed stack folder for a machine with none: `C:\pilotlight`, or `C:\pilotlight-stack` if `C:\pilotlight`
/// is taken by something that is not a stack.
pub fn suggested_root() -> String {
    let a = Path::new("C:\\pilotlight");
    if !a.exists() || a.join("bin").is_dir() {
        return a.to_string_lossy().into_owned();
    }
    "C:\\pilotlight-stack".into()
}

pub fn setup_state(state: &AppState) -> SetupState {
    let cfg = state.cfg();
    let root = cfg.root_path();
    let root_valid = config::validate_root(&root);
    let winget = detect::winget_available();
    let ctx = detect::Ctx {
        root: &root,
        root_valid,
        versions: &cfg.versions,
        node_source: &cfg.prefs.node_source,
        winget,
        web_server: &cfg.prefs.web_server,
    };
    let tools = detect::tools(&ctx);
    let system = detect::system_node()
        .is_some_and(|p| detect::source_of(&p, &root, &detect::nvm_dirs()) != "pilotlight");
    SetupState {
        root: cfg.root.clone(),
        root_valid,
        mode: config::detect_mode(&root),
        suggested_root: suggested_root(),
        tools,
        node_source: cfg.prefs.node_source.clone(),
        node_effective: detect::node_effective(
            &root,
            cfg.versions.get("node").map(String::as_str),
            &cfg.prefs.node_source,
            system,
        )
        .map(|p| p.to_string_lossy().into_owned()),
        winget,
    }
}

// ---- catalog --------------------------------------------------------------------------------

type Cache = HashMap<Tool, (Instant, Vec<Pkg>)>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
const CACHE_FOR: Duration = Duration::from_secs(60 * 60);

fn fetch(tool: Tool) -> CmdResult<Vec<Pkg>> {
    let get = download::get_text;
    let parsed = match tool {
        Tool::Php => catalog::php_releases(&get(catalog::PHP_INDEX)?),
        Tool::Node => catalog::node_releases(&get(catalog::NODE_INDEX)?),
        Tool::Mailpit => catalog::mailpit_release(&get(catalog::MAILPIT_INDEX)?),
        Tool::Cloudflared => catalog::cloudflared_release(&get(catalog::CLOUDFLARED_INDEX)?),
        Tool::Redis => catalog::redis_release(&get(catalog::REDIS_INDEX)?),
        Tool::Memcached => catalog::memcached_release(&get(catalog::MEMCACHED_INDEX)?),
        Tool::Composer => catalog::composer_release(&get(catalog::COMPOSER_INDEX)?),
        Tool::Nginx => catalog::nginx_releases(&get(catalog::NGINX_PAGE)?),
        Tool::Apache => {
            catalog::apache_release(&get(catalog::APACHE_PAGE)?).map(|p| p.into_iter().collect())
        }
        Tool::Postgresql => return postgres_catalog(&get(catalog::POSTGRES_INDEX)?),
        Tool::Mysql | Tool::Mariadb => {
            // MariaDB LTS lines. MySQL is installed from a zip the user downloads: dev.mysql.com
            // refuses automated clients (HTTP 403), and Pilotlight does not pretend to be a browser.
            catalog::mariadb_majors(&get(catalog::MARIADB_MAJORS)?).and_then(|majors| {
                let mut out = Vec::new();
                for m in majors {
                    let json = get(&catalog::mariadb_latest_url(&m)).map_err(|e| e.to_string())?;
                    if let Some(p) = catalog::mariadb_release(&json)? {
                        out.push(p);
                    }
                }
                if let Some(first) = out.first_mut() {
                    first.recommended = true;
                }
                Ok(out)
            })
        }
        Tool::Heidisql => catalog::heidisql_release(&get(catalog::HEIDISQL_INDEX)?),
        Tool::Adminer => catalog::adminer_release(&get(catalog::ADMINER_INDEX)?),
        Tool::Nvm | Tool::Git | Tool::Vcredist | Tool::Dbeaver => Ok(Vec::new()),
    };
    parsed.map_err(CmdError::Io)
}

/// PostgreSQL's majors from postgresql.org, each pointed at the newest build EnterpriseDB has
/// published for it (a HEAD per guess, newest first; a version with no zip yet is left out).
fn postgres_catalog(json: &str) -> CmdResult<Vec<Pkg>> {
    let mut out = Vec::new();
    for mut p in catalog::postgres_releases(json).map_err(CmdError::Io)? {
        for build in (1..=3).rev() {
            let url = catalog::postgres_zip_url(&p.version, build);
            if let Some(size) = download::head_size(&url)? {
                p.url = url;
                p.size = Some(size);
                out.push(p);
                break;
            }
        }
    }
    if out.is_empty() {
        return Err(CmdError::Io(
            "EnterpriseDB has no Windows zip for any supported PostgreSQL version".into(),
        ));
    }
    if !out.iter().any(|p| p.recommended) {
        out[0].recommended = true;
    }
    Ok(out)
}

fn catalog_for(tool: Tool, refresh: bool) -> CmdResult<Vec<Pkg>> {
    let key = if tool == Tool::Mariadb {
        Tool::Mysql
    } else {
        tool
    };
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = cache.as_ref().and_then(|c| c.get(&key)) {
            if !refresh && at.elapsed() < CACHE_FOR {
                return Ok(list.clone());
            }
        }
    }
    let list = fetch(key)?;
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(key, (Instant::now(), list.clone()));
    Ok(list)
}

/// Where a package lands (the folder, or the file for single-file tools).
fn target(root: &Path, p: &Pkg) -> PathBuf {
    let dir = root.join("bin").join(catalog::bin_dir(p.tool));
    match &p.layout {
        Layout::File(name) => dir.join(name),
        _ if p.folder.is_empty() => dir,
        _ => dir.join(&p.folder),
    }
}

/// Marker file proving an unversioned tool is installed.
fn installed_marker(root: &Path, p: &Pkg) -> PathBuf {
    match p.tool {
        Tool::Mailpit => target(root, p).join("mailpit.exe"),
        Tool::Heidisql => target(root, p).join("heidisql.exe"),
        // Pilotlight's index.php, not adminer.php: installing again rewrites a lost one
        Tool::Adminer => target(root, p).with_file_name("index.php"),
        _ => target(root, p),
    }
}

pub fn list_available(
    state: &AppState,
    tool: Tool,
    refresh: bool,
) -> CmdResult<Vec<AvailableVersion>> {
    let root = state.root();
    Ok(catalog_for(tool, refresh)?
        .into_iter()
        .map(|p| AvailableVersion {
            tool: p.tool,
            installed: installed_marker(&root, &p).exists(),
            version: p.version.clone(),
            label: p.label.clone(),
            folder: p.folder.clone(),
            size: p.size,
            recommended: p.recommended,
            note: p.note.clone(),
            verified: p.checksum != Checksum::None,
        })
        .collect())
}

// ---- install --------------------------------------------------------------------------------

struct Run<'a> {
    tool: Tool,
    emit: &'a dyn Fn(InstallProgress),
}

impl Run<'_> {
    fn phase(&self, phase: &str, line: Option<String>) {
        (self.emit)(InstallProgress {
            tool: self.tool,
            phase: phase.into(),
            done: 0,
            total: None,
            line,
        });
    }
    fn bytes(&self, done: u64, total: Option<u64>) {
        (self.emit)(InstallProgress {
            tool: self.tool,
            phase: "download".into(),
            done,
            total,
            line: None,
        });
    }
    fn line(&self, phase: &str, l: String) {
        self.phase(phase, Some(l));
    }
}

fn expect_for(c: &Checksum) -> CmdResult<Expect> {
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

fn fetch_pkg(run: &Run, p: &Pkg, downloads: &Path) -> CmdResult<PathBuf> {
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

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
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
fn select_if_unset(state: &AppState, key: &str, folder: &str) -> bool {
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

fn install_or_update(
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
fn replaced_file(root: &Path, p: &Pkg) -> PathBuf {
    match &p.layout {
        Layout::File(_) => target(root, p),
        _ => installed_marker(root, p),
    }
}

/// Copies `file` to the backups folder, then renames it to `<file>.old` (a running exe can be
/// renamed but not overwritten). Returns the `.old` path and the backup.
fn move_aside(file: &Path, backups: &Path) -> CmdResult<(PathBuf, PathBuf)> {
    let backup = crate::util::fs::backup_file(file, backups)?;
    let old = file.with_file_name(format!(
        "{}.old",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    let _ = std::fs::remove_file(&old);
    std::fs::rename(file, &old)
        .map_err(|e| CmdError::Io(format!("cannot move {} aside: {e}", file.display())))?;
    Ok((old, backup))
}

fn install_pkg(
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
fn fetch_fcgid(run: &Run, extra: &Pkg, downloads: &Path) -> Option<(PathBuf, PathBuf)> {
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
fn configure(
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
fn proof_exe(tool: Tool) -> Option<&'static str> {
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

fn zip_has_top(zip: &Path, top: &str) -> bool {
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

fn fetch_cacert(run: &Run, dest: &Path) -> CmdResult<()> {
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

// ---- staying up to date ---------------------------------------------------------------------

/// Newer releases of what the stack has: the newest on each installed line for versioned tools,
/// the latest for single-copy ones. Catalogs are fetched in parallel (cached for an hour); one
/// that cannot be reached is skipped, so being offline shows nothing rather than an error.
pub fn check_updates(state: &AppState, refresh: bool) -> Vec<ToolUpdate> {
    let root = state.root();
    if !config::validate_root(&root) {
        return Vec::new();
    }
    let setup = setup_state(state);
    let installed = |t: Tool| {
        setup
            .tools
            .iter()
            .find(|s| s.tool == t)
            .map(|s| s.installed.clone())
            .unwrap_or_default()
    };
    let mut found: Vec<(usize, Vec<ToolUpdate>)> = std::thread::scope(|sc| {
        let mut jobs = Vec::new();
        for (i, &tool) in updates::VERSIONED.iter().chain(updates::SINGLE).enumerate() {
            let have = installed(tool);
            if have.is_empty() {
                continue;
            }
            let root = &root;
            jobs.push(sc.spawn(move || {
                let single = updates::SINGLE.contains(&tool);
                // read the installed version first: no catalog fetch for a copy that says nothing
                let current = if single {
                    updates::single_version(root, tool)
                } else {
                    None
                };
                if single && current.is_none() {
                    return (i, Vec::new());
                }
                let Ok(cat) = catalog_for(tool, refresh) else {
                    return (i, Vec::new());
                };
                (
                    i,
                    match current {
                        Some(v) => updates::newer_single(&v, &cat).into_iter().collect(),
                        None => updates::newer_on_line(tool, &have, &cat),
                    },
                )
            }));
        }
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    });
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().flat_map(|(_, u)| u).collect()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// When the CA bundle is checked: `Status` only reports, `IfDue` checks monthly (Pilotlight's start),
/// `Now` checks regardless (Setup's "Check now").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacertCheck {
    Status,
    IfDue,
    Now,
}

/// Checks the stack's copy of curl.se's CA bundle against curl.se's published SHA-256 (see
/// [`CacertCheck`]), and replaces it when curl.se has a newer one; `cacert.pem` is then rebuilt
/// (backup first) with the certificates added on the Certificates page kept (see [`cabundle`]).
/// A stack without a bundle is left alone: installing PHP fetches it.
pub fn check_cacert(state: &AppState, when: CacertCheck) -> CmdResult<CacertStatus> {
    let root = state.root();
    let path = post::cacert_path(&root);
    let stamp = state.paths.home.join("cacert-checked");
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    let mut st = CacertStatus {
        path: path.to_string_lossy().into_owned(),
        exists: path.is_file(),
        checked_at: last,
        message: None,
        backup: None,
    };
    let go = match when {
        CacertCheck::Status => false,
        CacertCheck::IfDue => updates::cacert_due(last, now_secs()),
        CacertCheck::Now => true,
    };
    if !go || !config::validate_root(&root) || !st.exists {
        return Ok(st);
    }
    let _ca_lock = cabundle::lock();
    cabundle::ensure_split(&root)?;
    let upstream = cabundle::files(&root).upstream;
    let sums = download::get_text(post::CACERT_SHA_URL)?;
    let sha = catalog::checksum_from_list(&sums, Some("cacert.pem"))
        .or_else(|| catalog::checksum_from_list(&sums, None))
        .ok_or_else(|| CmdError::invalid("no SHA-256 in cacert.pem.sha256"))?;
    if download::sha256_hex(&std::fs::read(&upstream)?).eq_ignore_ascii_case(&sha) {
        st.message = Some("The CA bundle is up to date.".into());
        cabundle::rebuild(&root)?;
    } else {
        let tmp = path.with_file_name("cacert.pem.download");
        let never = AtomicBool::new(false);
        download::download(
            post::CACERT_URL,
            &tmp,
            &Expect::Sha256(sha),
            &never,
            &mut |_, _| {},
        )?;
        let backup = crate::util::fs::backup_file(&path, &state.paths.backups)?;
        std::fs::rename(&tmp, &upstream)
            .map_err(|e| CmdError::Io(format!("cannot replace {}: {e}", upstream.display())))?;
        cabundle::rebuild(&root)?;
        let kept = cabundle::custom_files(&cabundle::files(&root).custom).len();
        st.message = Some(if kept == 0 {
            "Updated the CA bundle (cacert.pem) from curl.se.".into()
        } else {
            format!("Updated the CA bundle (cacert.pem) from curl.se, keeping the {kept} certificate{} you added.", if kept == 1 { "" } else { "s" })
        });
        st.backup = Some(backup.to_string_lossy().into_owned());
    }
    let now = now_secs();
    std::fs::write(&stamp, now.to_string())?;
    st.checked_at = Some(now);
    Ok(st)
}

// ---- winget ---------------------------------------------------------------------------------

pub fn winget_id(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Git => Some("Git.Git"),
        Tool::Nvm => Some("CoreyButler.NVMforWindows"),
        Tool::Vcredist => Some("Microsoft.VCRedist.2015+.x64"),
        Tool::Dbeaver => Some("DBeaver.DBeaver.Community"),
        _ => None,
    }
}

fn winget(run: &Run, tool: Tool) -> CmdResult<InstallReport> {
    let id = winget_id(tool).ok_or_else(|| CmdError::invalid("not a winget package"))?;
    crate::util::sandbox::guard("winget install")?;
    if !detect::winget_available() {
        return Err(CmdError::not_found(
            "winget is not available; install App Installer from the Microsoft Store",
        ));
    }
    run.phase(
        "run",
        Some(format!(
            "winget install {id} (Windows may ask for permission)"
        )),
    );
    let mut cmd = std::process::Command::new("winget");
    cmd.args([
        "install",
        "--id",
        id,
        "--exact",
        "--source",
        "winget",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    let mut tail: Vec<String> = Vec::new();
    let out = crate::util::stream::run(&mut cmd, Duration::from_secs(30 * 60), &CANCEL, &mut |l| {
        // winget draws spinners and progress bars; skip lines that are only that
        let t = l.trim();
        if t.chars().any(|c| c.is_alphanumeric()) && !t.starts_with('█') && !t.starts_with('▒')
        {
            tail.push(t.to_string());
            if tail.len() > 12 {
                tail.remove(0);
            }
            run.line("run", t.to_string());
        }
    })
    .map_err(|e| CmdError::Io(format!("cannot run winget: {e}")))?;
    if out.cancelled {
        return Err(CmdError::Cancelled("the install was cancelled".into()));
    }
    // 0x8A15002B: already installed, no newer version
    let already = out.code == Some(0x8A15_002B_u32 as i32);
    if !out.success() && !already {
        return Err(CmdError::Io(format!(
            "winget failed (exit {:?}): {}",
            out.code,
            tail.last().cloned().unwrap_or_default()
        )));
    }
    let mut notes = vec![if already {
        format!("{id} is already installed and up to date.")
    } else {
        format!("Installed {id}.")
    }];
    match tool {
        Tool::Nvm => notes.push("Open a new terminal and run `nvm install lts` then `nvm use lts`; Pilotlight picks up the active Node.".into()),
        Tool::Git => notes.push("New terminals (and Pilotlight's) have git on PATH.".into()),
        Tool::Dbeaver => notes.push("Open it from the Databases page to connect to Pilotlight's MySQL or PostgreSQL.".into()),
        _ => {}
    }
    Ok(InstallReport {
        tool,
        version: String::new(),
        path: String::new(),
        notes,
        warnings: Vec::new(),
        verified: true,
    })
}

// ---- PATH -----------------------------------------------------------------------------------

/// The folder to put on the user PATH for `tool`, and the folder whose other entries it replaces.
pub fn path_entry(state: &AppState, tool: Tool) -> CmdResult<(PathBuf, PathBuf)> {
    let root = state.root();
    let cfg = state.cfg();
    let bin = root.join("bin");
    let pick = |key: &str, exe: &str| -> CmdResult<String> {
        let folders = detect::version_folders(&bin.join(key), exe);
        cfg.versions
            .get(key)
            .filter(|f| folders.contains(f))
            .cloned()
            .or_else(|| folders.first().cloned())
            .ok_or_else(|| CmdError::not_found(format!("nothing installed in bin\\{key}")))
    };
    Ok(match tool {
        Tool::Php => {
            let f = cfg
                .versions
                .get("php")
                .cloned()
                .ok_or_else(|| CmdError::invalid("switch to a PHP version first"))?;
            (bin.join("php").join(f), bin.join("php"))
        }
        Tool::Node => {
            let folders = detect::version_folders(&bin.join("nodejs"), "node.exe");
            let f = cfg
                .versions
                .get("node")
                .filter(|f| folders.contains(f))
                .cloned()
                .or_else(|| folders.first().cloned())
                .ok_or_else(|| CmdError::not_found("no Node in bin\nodejs"))?;
            (bin.join("nodejs").join(f), bin.join("nodejs"))
        }
        Tool::Mysql | Tool::Mariadb => (
            bin.join("mysql")
                .join(pick("mysql", "bin\\mysqld.exe")?)
                .join("bin"),
            bin.join("mysql"),
        ),
        Tool::Postgresql => (
            bin.join("postgresql")
                .join(pick("postgresql", "bin\\postgres.exe")?)
                .join("bin"),
            bin.join("postgresql"),
        ),
        Tool::Composer => (bin.join("composer"), bin.join("composer")),
        _ => {
            return Err(CmdError::invalid(
                "this tool is not put on PATH by Pilotlight",
            ))
        }
    })
}

/// Puts the tool's folder on the user PATH (backup first), replacing other entries for it.
pub fn add_to_path(state: &AppState, tool: Tool) -> CmdResult<()> {
    let (dir, family) = path_entry(state, tool)?;
    if !dir.is_dir() {
        return Err(CmdError::not_found(format!(
            "{} does not exist",
            dir.display()
        )));
    }
    let dir_s = crate::ops::win_path(&dir);
    let fam_s = crate::ops::win_path(&family);
    crate::ops::real_path_edit(&state.paths.backups, &|p| {
        crate::env::path_edit::set_php_entry(p, &fam_s, &dir_s).value
    })?;
    Ok(())
}

/// The Node folder site processes and terminals should put first, if any.
pub fn node_dir(state: &AppState) -> Option<PathBuf> {
    let cfg = state.cfg();
    let root = cfg.root_path();
    let system = detect::system_node()
        .is_some_and(|p| detect::source_of(&p, &root, &detect::nvm_dirs()) != "pilotlight");
    detect::node_effective(
        &root,
        cfg.versions.get("node").map(String::as_str),
        &cfg.prefs.node_source,
        system,
    )
}

/// Selects a Pilotlight-managed Node version. Returns a note when the user PATH was re-pointed.
pub fn set_node_version(
    state: &AppState,
    folder: &str,
    edit_path: crate::ops::PathEditFn,
) -> CmdResult<Option<String>> {
    let root = state.root();
    if !detect::version_folders(&root.join("bin").join("nodejs"), "node.exe")
        .iter()
        .any(|f| f == folder)
    {
        return Err(CmdError::not_found(format!(
            "{folder} is not installed in bin\\nodejs"
        )));
    }
    let mut cfg = state.cfg_mut();
    cfg.versions.insert("node".into(), folder.into());
    config::save(&state.paths, &cfg)
        .map_err(|e| CmdError::Io(format!("cannot save pilotlight.json: {e}")))?;
    drop(cfg);
    // keep a Pilotlight Node PATH entry in step with the selection
    Ok(follow_path(state, Tool::Node, edit_path))
}

/// After a version switch: when the user PATH has an entry for `tool` (they chose Add to
/// PATH), points it at the selected version (backup first). Returns what to tell the user:
/// `None` when PATH was left alone (no entry, or already right). A failed edit is reported in
/// the text, not as an error: the switch itself is done.
pub fn follow_path(
    state: &AppState,
    tool: Tool,
    edit_path: crate::ops::PathEditFn,
) -> Option<String> {
    let (dir, family) = path_entry(state, tool).ok()?;
    if !dir.is_dir() {
        return None;
    }
    let (dir_s, fam_s) = (crate::ops::win_path(&dir), crate::ops::win_path(&family));
    match edit_path(&state.paths.backups, &|p| {
        crate::env::path_edit::follow_entry(p, &fam_s, &dir_s)
            .map_or_else(|| p.to_string(), |e| e.value)
    }) {
        Ok(o) if o.changed => Some(match o.backup {
            Some(b) => format!("PATH now has {dir_s} (backup: {})", b.display()),
            None => format!("PATH now has {dir_s}"),
        }),
        Ok(_) => None,
        Err(e) => Some(format!("could not update PATH to {dir_s}: {e}")),
    }
}

/// Creates a new stack folder (`bin`, `www`, `data`, `etc`, `tmp`) and returns its path.
pub fn create_root(path: &str) -> CmdResult<PathBuf> {
    let p = PathBuf::from(path.trim().trim_matches('"'));
    if !p.is_absolute() {
        return Err(CmdError::invalid("give a full path, like C:\\pilotlight"));
    }
    if p.exists()
        && std::fs::read_dir(&p)
            .map(|mut r| r.next().is_some())
            .unwrap_or(false)
        && !p.join("bin").is_dir()
    {
        return Err(CmdError::invalid(format!(
            "{} already has files in it and is not a stack folder; pick an empty or new folder",
            p.display()
        )));
    }
    for d in ["bin", "www", "data", "etc", "tmp"] {
        std::fs::create_dir_all(p.join(d))?;
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_per_layout() {
        let root = Path::new("C:\\k");
        let mk = |tool, folder: &str, layout| Pkg {
            tool,
            version: "1".into(),
            label: "x".into(),
            folder: folder.into(),
            url: String::new(),
            checksum: Checksum::None,
            size: None,
            recommended: false,
            layout,
            note: None,
            extra: None,
        };
        assert_eq!(
            target(root, &mk(Tool::Php, "php-8.4", Layout::Flat)),
            Path::new("C:\\k\\bin\\php\\php-8.4")
        );
        assert_eq!(
            target(
                root,
                &mk(Tool::Mariadb, "mariadb-11.8.9-winx64", Layout::StripTop)
            ),
            Path::new("C:\\k\\bin\\mysql\\mariadb-11.8.9-winx64")
        );
        assert_eq!(
            target(root, &mk(Tool::Mailpit, "", Layout::Flat)),
            Path::new("C:\\k\\bin\\mailpit")
        );
        assert_eq!(
            installed_marker(root, &mk(Tool::Mailpit, "", Layout::Flat)),
            Path::new("C:\\k\\bin\\mailpit\\mailpit.exe")
        );
        assert_eq!(
            target(
                root,
                &mk(Tool::Composer, "", Layout::File("composer.phar".into()))
            ),
            Path::new("C:\\k\\bin\\composer\\composer.phar")
        );
    }

    /// Real downloads into a scratch stack. Starts no services (MySQL/MariaDB only run their
    /// data-folder initialiser against the scratch data folder).
    /// `PILOTLIGHT_LIVE_INSTALL=<empty scratch folder> PILOTLIGHT_LIVE_TOOLS=php,composer,node,mailpit,apache,mariadb,mysql
    ///  cargo test live_install -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_install() {
        use crate::config::{AppPaths, PilotlightJson};
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_INSTALL").unwrap());
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
        let paths = AppPaths::from_home(home, false);
        crate::seed::seed_defaults(&paths).unwrap();
        let cfg = PilotlightJson {
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let state = AppState::new(paths, cfg);
        for t in std::env::var("PILOTLIGHT_LIVE_TOOLS").unwrap().split(',') {
            let tool: Tool = serde_json::from_str(&format!("\"{t}\"")).unwrap();
            let version = if tool == Tool::Mariadb {
                list_available(&state, tool, false)
                    .unwrap()
                    .into_iter()
                    .find(|v| v.folder.starts_with("mariadb"))
                    .map(|v| v.version)
            } else {
                None
            };
            let started = Instant::now();
            let r = install(&state, tool, version, &|p| {
                if let Some(l) = p.line {
                    println!("  [{}] {l}", p.phase);
                }
            });
            match r {
                Ok(r) => println!(
                    "{t}: OK {} in {:?}\n  -> {}\n  notes: {:#?}\n  warnings: {:#?}",
                    r.version,
                    started.elapsed(),
                    r.path,
                    r.notes,
                    r.warnings
                ),
                Err(e) => println!("{t}: FAILED {e}"),
            }
        }
        println!(
            "{:#?}",
            setup_state(&state)
                .tools
                .iter()
                .map(|t| (t.tool, t.health, t.installed.clone(), t.note.clone()))
                .collect::<Vec<_>>()
        );
    }

    /// Fresh stack end to end: install PHP, Apache and MariaDB, start them through the real
    /// lifecycle on spare ports (Apache 8089, database 3307), fetch a PHP page, query the
    /// database, stop. The scratch root has its own exe paths, so nothing else gets adopted.
    /// `PILOTLIGHT_LIVE_SERVE=<empty scratch folder> cargo test live_serve -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_serve() {
        use crate::config::{AppPaths, PilotlightJson};
        use crate::types::ServiceState;
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
        let paths = AppPaths::from_home(home, false);
        crate::seed::seed_defaults(&paths).unwrap();
        // spare ports in the scratch manifests
        let svc = |n: &str| paths.services.join(format!("{n}.toml"));
        // the default manifests' line endings differ (CRLF or LF), so edit line by line
        let set_port = |n: &str, from: &str, to: &str| {
            let t = std::fs::read_to_string(svc(n)).unwrap();
            let out: Vec<String> = t
                .split_inclusive('\n')
                .map(|l| {
                    if l.trim_end() == format!("port = {from}") {
                        l.replacen(from, to, 1)
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            let out = out.concat();
            assert!(
                out.contains(&format!("port = {to}")),
                "{n}.toml: port not moved"
            );
            std::fs::write(svc(n), out).unwrap();
        };
        set_port("apache", "80", "8089");
        set_port("mysql", "3306", "3307");
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let say = |p: InstallProgress| {
            if let Some(l) = p.line {
                if p.phase != "download" {
                    println!("  [{}] {l}", p.phase);
                }
            }
        };
        for tool in [Tool::Php, Tool::Apache, Tool::Mysql] {
            let r = install(&state, tool, None, &say).unwrap_or_else(|e| panic!("{tool:?}: {e}"));
            println!(
                "{tool:?} {}: notes {:?} warnings {:?}",
                r.version, r.notes, r.warnings
            );
        }
        let cfg = state.cfg();
        println!("selected: {:?}", cfg.versions);
        assert!(cfg.versions.contains_key("php"), "first PHP is selected");
        // ports
        let apache_dir = root
            .join("bin")
            .join("apache")
            .join(&cfg.versions["apache"]);
        let conf = apache_dir.join("conf").join("httpd.conf");
        let text = std::fs::read_to_string(&conf)
            .unwrap()
            .replace("\nListen 80\r", "\nListen 8089\r")
            .replace("\nListen 80\n", "\nListen 8089\n");
        std::fs::write(&conf, text).unwrap();
        let my_ini = root
            .join("bin")
            .join("mysql")
            .join(&cfg.versions["mysql"])
            .join("my.ini");
        std::fs::write(
            &my_ini,
            std::fs::read_to_string(&my_ini)
                .unwrap()
                .replace("port=3306", "port=3307"),
        )
        .unwrap();
        std::fs::write(root.join("www").join("index.php"), "<?php echo 'pilotlight-ok ', PHP_VERSION, ' ', extension_loaded('pdo_mysql') ? 'pdo' : 'nopdo';").unwrap();

        state.reload();
        let wait = |name: &str| {
            let t = Instant::now();
            loop {
                let s = state.supervisor.status(name);
                if matches!(s.state, ServiceState::Running) || t.elapsed() > Duration::from_secs(60)
                {
                    return s;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        };
        let mut failures = Vec::new();
        for name in ["apache", "mysql"] {
            match crate::ops::lifecycle::start(&state, name) {
                Ok(_) => {
                    let s = wait(name);
                    println!("{name}: {:?} {:?}", s.state, s.last_error);
                    if !matches!(s.state, ServiceState::Running) {
                        failures.push(format!("{name} did not reach running: {:?}", s.last_error));
                    }
                }
                Err(e) => failures.push(format!("{name} start: {e}")),
            }
        }
        match download::get_text("http://127.0.0.1:8089/index.php") {
            Ok(body) => {
                println!("GET /index.php -> {body}");
                if !body.starts_with("pilotlight-ok ") {
                    failures.push(format!("PHP page: {body}"));
                }
            }
            Err(e) => failures.push(format!("GET: {e}")),
        }
        let client = root
            .join("bin")
            .join("mysql")
            .join(&cfg.versions["mysql"])
            .join("bin")
            .join("mariadb.exe");
        match post::probe(
            &client,
            &[
                "-uroot",
                "-h127.0.0.1",
                "-P3307",
                "-N",
                "-e",
                "select version()",
            ],
            Duration::from_secs(20),
        ) {
            Some((0, v)) => println!("database: {v}"),
            other => failures.push(format!("database query: {other:?}")),
        }
        let t = Instant::now();
        let report = crate::ops::lifecycle::stop_all(&state);
        println!("stop_all in {:?}: {:?}", t.elapsed(), report);
        // the database must have been asked to shut down (its shutdown event), not killed
        let err_log = std::fs::read_dir(root.join("data"))
            .unwrap()
            .flatten()
            .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .find(|f| f.path().extension().is_some_and(|e| e == "err"));
        match err_log.map(|f| std::fs::read_to_string(f.path()).unwrap_or_default()) {
            Some(text) if text.contains("Shutdown complete") => {
                println!("database shut down cleanly")
            }
            other => failures.push(format!(
                "database was not shut down cleanly: {:?}",
                other.map(|t| t.lines().last().unwrap_or_default().to_string())
            )),
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The Nginx path end to end: install PHP and Nginx into an empty folder, switch the sites
    /// to Nginx through the real `set_web_server`, start php-fcgi + Nginx (port 8089), fetch the
    /// default server, a site by Host header and a pretty URL through its front controller.
    /// `PILOTLIGHT_LIVE_SERVE=<empty scratch folder> cargo test live_serve_nginx -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_serve_nginx() {
        use crate::config::{AppPaths, PilotlightJson};
        use crate::types::ServiceState;
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
        let paths = AppPaths::from_home(home, false);
        crate::seed::seed_defaults(&paths).unwrap();
        let ng = paths.services.join("nginx.toml");
        let t = std::fs::read_to_string(&ng).unwrap();
        let t: String = t
            .split_inclusive('\n')
            .map(|l| {
                if l.trim_end() == "port = 80" {
                    l.replacen("80", "8089", 1)
                } else {
                    l.to_string()
                }
            })
            .collect();
        assert!(t.contains("port = 8089"));
        std::fs::write(&ng, t).unwrap();
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let say = |p: InstallProgress| {
            if let (Some(l), true) = (p.line, p.phase != "download") {
                println!("  [{}] {l}", p.phase);
            }
        };
        for tool in [Tool::Php, Tool::Nginx] {
            let r = install(&state, tool, None, &say).unwrap_or_else(|e| panic!("{tool:?}: {e}"));
            println!(
                "{tool:?} {}: notes {:?} warnings {:?}",
                r.version, r.notes, r.warnings
            );
            assert!(r.warnings.is_empty(), "{tool:?} warnings: {:?}", r.warnings);
        }
        // a site with a front controller, and a plain file in the sites folder
        let www = root.join("www");
        std::fs::create_dir_all(www.join("demo").join("public")).unwrap();
        std::fs::write(
            www.join("demo/public/index.php"),
            "<?php echo 'demo ', $_SERVER['REQUEST_URI'], ' ', PHP_VERSION;",
        )
        .unwrap();
        std::fs::write(
            www.join("index.php"),
            "<?php echo 'pilotlight-ok ', PHP_VERSION;",
        )
        .unwrap();

        // Apache is not installed: switching back to it must refuse
        let (_, warnings) = crate::ops::sites::set_web_server(&state, "nginx").unwrap();
        println!("switched to nginx, warnings {warnings:?}");
        assert!(crate::ops::sites::set_web_server(&state, "apache").is_err());
        let enabled: Vec<String> = state
            .entries()
            .iter()
            .filter(|e| e.info.enabled)
            .map(|e| e.info.name.clone())
            .collect();
        println!("enabled: {enabled:?}");
        assert!(
            enabled.contains(&"nginx".to_string())
                && enabled.contains(&"php-fcgi".to_string())
                && !enabled.contains(&"apache".to_string())
        );
        // no Sites apply here: that also updates the hosts file; requests use a Host header
        let files: Vec<_> = std::fs::read_dir(crate::sites::nginx::conf_dir(&root))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        println!("nginx site files: {files:?}");
        assert!(files.contains(&"00-pilotlight.demo.test.conf".to_string()));

        let mut failures = Vec::new();
        for name in ["php-fcgi", "nginx"] {
            if let Err(e) = crate::ops::lifecycle::start(&state, name) {
                failures.push(format!("{name} start: {e}"));
                continue;
            }
            let t0 = Instant::now();
            while !matches!(state.supervisor.status(name).state, ServiceState::Running)
                && t0.elapsed() < Duration::from_secs(30)
            {
                std::thread::sleep(Duration::from_millis(200));
            }
            let s = state.supervisor.status(name);
            println!("{name}: {:?} {:?}", s.state, s.last_error);
            if !matches!(s.state, ServiceState::Running) {
                failures.push(format!("{name}: {:?} {:?}", s.state, s.last_error));
            }
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let get = |host: &str, path: &str| -> String {
            match agent
                .get(&format!("http://127.0.0.1:8089{path}"))
                .header("Host", host)
                .call()
            {
                Ok(mut r) => format!(
                    "{} {}",
                    r.status().as_u16(),
                    r.body_mut().read_to_string().unwrap_or_default()
                ),
                Err(e) => format!("ERR {e}"),
            }
        };
        for (host, path, want) in [
            ("localhost", "/index.php", "200 pilotlight-ok "),
            ("demo.test", "/", "200 demo / "),
            ("demo.test", "/posts/42?x=1", "200 demo /posts/42?x=1 "),
            ("demo.test", "/.env", "403"),
        ] {
            let got = get(host, path);
            println!("GET {host}{path} -> {got}");
            if !got.starts_with(want) {
                failures.push(format!("{host}{path}: wanted {want:?}, got {got:?}"));
            }
        }
        let t0 = Instant::now();
        crate::ops::lifecycle::stop_all(&state);
        println!("stop_all in {:?}", t0.elapsed());
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn zip_folder_names_are_checked() {
        assert_eq!(
            folder_from_zip(Path::new("C:\\dl\\mysql-8.4.6-winx64.zip")).unwrap(),
            "mysql-8.4.6-winx64"
        );
        assert!(folder_from_zip(Path::new("C:\\dl\\my sql (1).zip")).is_err());
        assert!(folder_from_zip(Path::new("C:\\dl\\.zip")).is_err());
    }

    #[test]
    fn install_from_zip_checks_the_contents_and_cleans_up() {
        use crate::config::{AppPaths, PilotlightJson};
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let root = create_root(&d.path().join("stack").to_string_lossy()).unwrap();
        let paths = AppPaths::from_home(d.path().join("home"), false);
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let zip_with = |name: &str, entries: &[&str]| {
            let p = d.path().join(name);
            let mut w = ::zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            let o = ::zip::write::SimpleFileOptions::default()
                .compression_method(::zip::CompressionMethod::Stored);
            for e in entries {
                w.start_file(*e, o).unwrap();
                w.write_all(b"x").unwrap();
            }
            w.finish().unwrap();
            p
        };
        let quiet = |_: InstallProgress| {};
        // wrong contents: refused, nothing left in bin\mysql
        let bad = zip_with("mysql-8.4.6-winx64.zip", &["mysql-8.4.6-winx64/README"]);
        assert!(matches!(
            install_from_zip(&state, Tool::Mysql, &bad, &quiet),
            Err(CmdError::Invalid(_))
        ));
        assert_eq!(
            std::fs::read_dir(root.join("bin").join("mysql"))
                .map(|r| r.count())
                .unwrap_or(0),
            0
        );
        // right contents: unpacked under its own name (the fake node.exe will not run: a warning)
        let good = zip_with(
            "node-v22.1.0-win-x64.zip",
            &["node-v22.1.0-win-x64/node.exe"],
        );
        let r = install_from_zip(&state, Tool::Node, &good, &quiet).unwrap();
        assert!(root
            .join("bin\\nodejs\\node-v22.1.0-win-x64\\node.exe")
            .is_file());
        assert_eq!(r.version, "22.1.0");
        assert!(!r.warnings.is_empty());
        // a second time: already there
        assert!(matches!(
            install_from_zip(&state, Tool::Node, &good, &quiet),
            Err(CmdError::Invalid(_))
        ));
        // not a zip tool
        assert!(install_from_zip(&state, Tool::Mailpit, &good, &quiet).is_err());
    }

    #[test]
    fn create_root_makes_the_layout_and_refuses_foreign_folders() {
        let d = tempfile::tempdir().unwrap();
        let r = create_root(&d.path().join("stack").to_string_lossy()).unwrap();
        assert!(config::validate_root(&r) && r.join("www").is_dir() && r.join("data").is_dir());
        // again is fine (it is a stack folder)
        assert!(create_root(&r.to_string_lossy()).is_ok());
        let foreign = d.path().join("docs");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join("a.txt"), "x").unwrap();
        assert!(matches!(
            create_root(&foreign.to_string_lossy()),
            Err(CmdError::Invalid(_))
        ));
        assert!(matches!(
            create_root("relative\\path"),
            Err(CmdError::Invalid(_))
        ));
    }
}
