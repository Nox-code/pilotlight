//! The download catalog: which versions each tool offers (cached for an hour).

use super::*;

pub(super) type Cache = HashMap<Tool, (Instant, Vec<Pkg>)>;
pub(super) static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
pub(super) const CACHE_FOR: Duration = Duration::from_secs(60 * 60);

pub(super) fn fetch(tool: Tool) -> CmdResult<Vec<Pkg>> {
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
pub(super) fn postgres_catalog(json: &str) -> CmdResult<Vec<Pkg>> {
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

pub(super) fn catalog_for(tool: Tool, refresh: bool) -> CmdResult<Vec<Pkg>> {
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
pub(super) fn target(root: &Path, p: &Pkg) -> PathBuf {
    let dir = root.join("bin").join(catalog::bin_dir(p.tool));
    match &p.layout {
        Layout::File(name) => dir.join(name),
        _ if p.folder.is_empty() => dir,
        _ => dir.join(&p.folder),
    }
}

/// Marker file proving an unversioned tool is installed.
pub(super) fn installed_marker(root: &Path, p: &Pkg) -> PathBuf {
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
