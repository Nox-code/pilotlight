//! Pure parsers for each upstream's release index. Each returns [`Pkg`]s: what to download, how
//! to check it, and how to lay it out under `{root}\bin`. Tested against saved real responses in
//! `testdata/`.

use serde_json::Value;

use crate::php::discover::version_key;
use crate::types::Tool;

/// How a download is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checksum {
    Sha256(String),
    /// A checksum file to fetch first, then [`checksum_from_list`] with this file name.
    Sha256List {
        url: String,
        file: Option<String>,
    },
    /// Nothing published; HTTPS is the only protection. Shown to the user as a note.
    None,
}

/// How a zip's entries map onto the target folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    /// Entries go in as they are.
    Flat,
    /// A single top-level folder (if there is one) is dropped.
    StripTop,
    /// Only entries under this top folder, which is dropped (Apache Lounge's `Apache24/`).
    Subdir(String),
    /// Not a zip: the download is this one file.
    File(String),
    /// The single top folder is dropped and only these folders under it are kept (PostgreSQL:
    /// `bin`, `lib`, `share`, leaving out the 300 MB of pgAdmin in the same zip).
    Pick(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pkg {
    pub tool: Tool,
    /// Plain version (`8.4.27`, `24.11.1`).
    pub version: String,
    pub label: String,
    /// Folder name under [`bin_dir`]; empty for unversioned tools (Mailpit, Composer).
    pub folder: String,
    pub url: String,
    pub checksum: Checksum,
    pub size: Option<u64>,
    pub recommended: bool,
    pub layout: Layout,
    pub note: Option<String>,
    /// A second download needed by this one (Apache: mod_fcgid).
    pub extra: Option<Box<Pkg>>,
}

/// `{root}\bin\<this>` holds the tool's folders. MariaDB shares `mysql` (Laragon does the same),
/// so it shows up as a MySQL version.
pub fn bin_dir(tool: Tool) -> &'static str {
    match tool {
        Tool::Php => "php",
        Tool::Apache => "apache",
        Tool::Nginx => "nginx",
        Tool::Mysql | Tool::Mariadb => "mysql",
        Tool::Postgresql => "postgresql",
        Tool::Mailpit => "mailpit",
        Tool::Cloudflared => "cloudflared",
        Tool::Redis => "redis",
        Tool::Memcached => "memcached",
        Tool::Composer => "composer",
        Tool::Node => "nodejs",
        Tool::Heidisql => "heidisql",
        Tool::Adminer => "adminer",
        Tool::Nvm | Tool::Git | Tool::Vcredist | Tool::Dbeaver => "",
    }
}

fn file_name(url: &str) -> String {
    url.rsplit('/').next().unwrap_or(url).to_string()
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn size_mb(s: &str) -> Option<u64> {
    let n: f64 = s.trim().trim_end_matches("MB").trim().parse().ok()?;
    Some((n * 1024.0 * 1024.0) as u64)
}

// ---- PHP: downloads.php.net/~windows/releases/releases.json ------------------------------

pub const PHP_INDEX: &str = "https://downloads.php.net/~windows/releases/releases.json";
const PHP_BASE: &str = "https://downloads.php.net/~windows/releases/";

/// Latest NTS x64 build of each minor, newest first. Minors older than 8.1 are left out (end of
/// life, and Laravel needs 8.2+). The newest minor is the recommended one.
pub fn php_releases(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("PHP release list: {e}"))?;
    let obj = v.as_object().ok_or("PHP release list is not an object")?;
    let mut out = Vec::new();
    for (minor, rel) in obj {
        if version_key(minor) < vec![8, 1] {
            continue;
        }
        let Some(build) = rel.as_object().and_then(|o| {
            o.iter()
                .find(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
                .map(|(_, b)| b)
        }) else {
            continue;
        };
        let (Some(path), Some(sha)) = (
            build["zip"]["path"].as_str(),
            build["zip"]["sha256"].as_str(),
        ) else {
            continue;
        };
        if !is_hex(sha, 64) {
            continue;
        }
        let folder = path.trim_end_matches(".zip").to_string();
        let version = crate::php::discover::parse_version(&folder);
        out.push(Pkg {
            tool: Tool::Php,
            label: format!("PHP {version}"),
            version,
            folder,
            url: format!("{PHP_BASE}{path}"),
            checksum: Checksum::Sha256(sha.to_ascii_lowercase()),
            size: build["zip"]["size"].as_str().and_then(size_mb),
            recommended: false,
            layout: Layout::Flat,
            note: None,
            extra: None,
        });
    }
    out.sort_by_key(|p| std::cmp::Reverse(version_key(&p.version)));
    if let Some(first) = out.first_mut() {
        first.recommended = true;
    }
    Ok(out)
}

// ---- Node: nodejs.org/dist/index.json -----------------------------------------------------

pub const NODE_INDEX: &str = "https://nodejs.org/dist/index.json";

/// The newest release of each major that has a Windows x64 zip: every LTS line still listed
/// (newest four) plus the newest Current. The newest LTS is recommended.
pub fn node_releases(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Node release list: {e}"))?;
    let list = v.as_array().ok_or("Node release list is not an array")?;
    let mut seen_major = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    let mut lts_count = 0;
    let mut current_taken = false;
    for r in list {
        let Some(tag) = r["version"].as_str() else {
            continue;
        };
        let version = tag.trim_start_matches('v').to_string();
        if version.contains('-') {
            continue; // nightlies, alphas, rcs
        }
        let has_zip = r["files"]
            .as_array()
            .is_some_and(|f| f.iter().any(|x| x == "win-x64-zip"));
        let major = version.split('.').next().unwrap_or("").to_string();
        if !has_zip || !seen_major.insert(major.clone()) {
            continue;
        }
        let lts = r["lts"].as_str().map(str::to_string);
        let keep = match &lts {
            Some(_) if lts_count < 4 => {
                lts_count += 1;
                true
            }
            None if !current_taken && lts_count == 0 => {
                current_taken = true;
                true
            }
            _ => false,
        };
        if !keep {
            continue;
        }
        let folder = format!("node-{tag}-win-x64");
        out.push(Pkg {
            tool: Tool::Node,
            label: match &lts {
                Some(name) => format!("Node {version} LTS ({name})"),
                None => format!("Node {version} (Current)"),
            },
            version,
            url: format!("https://nodejs.org/dist/{tag}/{folder}.zip"),
            checksum: Checksum::Sha256List {
                url: format!("https://nodejs.org/dist/{tag}/SHASUMS256.txt"),
                file: Some(format!("{folder}.zip")),
            },
            folder,
            size: None,
            recommended: false,
            layout: Layout::StripTop,
            note: r["npm"].as_str().map(|n| format!("npm {n}")),
            extra: None,
        });
    }
    if let Some(p) = out.iter_mut().find(|p| p.label.contains("LTS")) {
        p.recommended = true;
    }
    Ok(out)
}

// ---- Mailpit: GitHub latest release ------------------------------------------------------

pub const MAILPIT_INDEX: &str = "https://api.github.com/repos/axllent/mailpit/releases/latest";

pub fn mailpit_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Mailpit release: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("Mailpit release has no tag")?;
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == "mailpit-windows-amd64.zip"))
        .ok_or("Mailpit release has no Windows x64 zip")?;
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("Mailpit asset has no URL")?;
    let checksum = match asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
    {
        Some(h) if is_hex(h, 64) => Checksum::Sha256(h.to_ascii_lowercase()),
        _ => Checksum::None,
    };
    let version = tag.trim_start_matches('v').to_string();
    Ok(vec![Pkg {
        tool: Tool::Mailpit,
        label: format!("Mailpit {version}"),
        version,
        folder: String::new(),
        url: url.to_string(),
        checksum,
        size: asset["size"].as_u64(),
        recommended: true,
        layout: Layout::Flat,
        note: None,
        extra: None,
    }])
}

// ---- cloudflared: GitHub latest release ---------------------------------------------------

pub const CLOUDFLARED_INDEX: &str =
    "https://api.github.com/repos/cloudflare/cloudflared/releases/latest";
const CLOUDFLARED_ASSET: &str = "cloudflared-windows-amd64.exe";

/// The Windows x64 exe, checked against GitHub's asset digest and the SHA-256 list in the
/// release notes (both when both are there, and they must agree).
pub fn cloudflared_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("cloudflared release: {e}"))?;
    let tag = v["tag_name"]
        .as_str()
        .ok_or("cloudflared release has no tag")?;
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == CLOUDFLARED_ASSET))
        .ok_or("cloudflared release has no Windows x64 exe")?;
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("cloudflared asset has no URL")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| is_hex(h, 64))
        .map(str::to_ascii_lowercase);
    let listed = v["body"].as_str().unwrap_or("").lines().find_map(|l| {
        let (name, hash) = l.trim().split_once(':')?;
        (name.trim() == CLOUDFLARED_ASSET)
            .then(|| hash.trim())
            .filter(|h| is_hex(h, 64))
            .map(str::to_ascii_lowercase)
    });
    let checksum = match (digest, listed) {
        (Some(a), Some(b)) if a != b => {
            return Err(
                "cloudflared's release notes and GitHub disagree on the exe's SHA-256".into(),
            )
        }
        (Some(h), _) | (None, Some(h)) => Checksum::Sha256(h),
        (None, None) => Checksum::None,
    };
    let version = tag.trim_start_matches('v').to_string();
    Ok(vec![Pkg {
        tool: Tool::Cloudflared,
        label: format!("cloudflared {version}"),
        version,
        folder: String::new(),
        url: url.to_string(),
        checksum,
        size: asset["size"].as_u64(),
        recommended: true,
        layout: Layout::File("cloudflared.exe".into()),
        note: None,
        extra: None,
    }])
}

/// GitHub's own SHA-256 of a release asset (`digest: "sha256:..."`), if it has one.
fn asset_digest(asset: &Value) -> Option<String> {
    asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| is_hex(h, 64))
        .map(str::to_ascii_lowercase)
}

// ---- Redis: redis-windows/redis-windows (MSYS2 builds of upstream Redis) -----------------

pub const REDIS_INDEX: &str =
    "https://api.github.com/repos/redis-windows/redis-windows/releases/latest";

/// The `Hash : X` line before a `Path : ...\<asset>` line in redis-windows' release notes (pure).
fn redis_listed_hash(body: &str, asset: &str) -> Option<String> {
    let mut last = None;
    for l in body.lines() {
        let Some((key, val)) = l.split_once(':') else {
            continue;
        };
        match key.trim() {
            "Hash" => last = Some(val.trim().to_ascii_lowercase()).filter(|h| is_hex(h, 64)),
            "Path" if val.trim().rsplit(['\\', '/']).next() == Some(asset) => return last,
            _ => {}
        }
    }
    None
}

/// The plain MSYS2 zip (not the Windows-service one), checked against GitHub's digest and the
/// hash list in the release notes (they must agree).
pub fn redis_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Redis release: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("Redis release has no tag")?;
    let asset = v["assets"]
        .as_array()
        .and_then(|a| {
            a.iter().find(|x| {
                x["name"].as_str().is_some_and(|n| {
                    n.starts_with("Redis-") && n.ends_with("-Windows-x64-msys2.zip")
                })
            })
        })
        .ok_or("Redis release has no Windows x64 MSYS2 zip")?;
    let name = asset["name"].as_str().unwrap_or_default();
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("Redis asset has no URL")?;
    let checksum = match (
        asset_digest(asset),
        redis_listed_hash(v["body"].as_str().unwrap_or(""), name),
    ) {
        (Some(a), Some(b)) if a != b => {
            return Err("the Redis release notes and GitHub disagree on the zip's SHA-256".into())
        }
        (Some(h), _) | (None, Some(h)) => Checksum::Sha256(h),
        (None, None) => Checksum::None,
    };
    let version = tag.trim_start_matches('v').to_string();
    Ok(vec![Pkg {
        tool: Tool::Redis,
        label: format!("Redis {version}"),
        folder: format!("redis-{version}"),
        version,
        url: url.to_string(),
        checksum,
        size: asset["size"].as_u64(),
        recommended: true,
        layout: Layout::StripTop,
        note: Some("Windows build from redis-windows/redis-windows".into()),
        extra: None,
    }])
}

// ---- Memcached: jefyt/memcached-windows ---------------------------------------------------

pub const MEMCACHED_INDEX: &str =
    "https://api.github.com/repos/jefyt/memcached-windows/releases/latest";

/// `memcached-<v>-win64-mingw.zip` (statically linked; only its `bin` folder is kept), checked
/// against GitHub's digest.
pub fn memcached_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Memcached release: {e}"))?;
    let (asset, version) = v["assets"]
        .as_array()
        .and_then(|a| {
            a.iter().find_map(|x| {
                let ver = x["name"]
                    .as_str()?
                    .strip_prefix("memcached-")?
                    .strip_suffix("-win64-mingw.zip")?;
                ver.chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
                    .then(|| (x, ver.to_string()))
            })
        })
        .ok_or("Memcached release has no win64 zip")?;
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("Memcached asset has no URL")?;
    let checksum = asset_digest(asset).map_or(Checksum::None, Checksum::Sha256);
    Ok(vec![Pkg {
        tool: Tool::Memcached,
        label: format!("Memcached {version}"),
        folder: format!("memcached-{version}"),
        layout: Layout::Subdir(format!("memcached-{version}-win64-mingw/bin")),
        version,
        url: url.to_string(),
        checksum,
        size: asset["size"].as_u64(),
        recommended: true,
        note: Some("Windows build from jefyt/memcached-windows".into()),
        extra: None,
    }])
}

// ---- Database tools: HeidiSQL and Adminer (GitHub releases, GitHub's digests) ----------------

pub const HEIDISQL_INDEX: &str = "https://api.github.com/repos/HeidiSQL/HeidiSQL/releases/latest";

/// `HeidiSQL_<v>_64_Portable.zip`, unpacked into `bin\heidisql` (Laragon's spot, where Pilotlight
/// already looks for it). Portable: its settings stay in that folder.
pub fn heidisql_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("HeidiSQL release: {e}"))?;
    let (asset, version) = v["assets"]
        .as_array()
        .and_then(|a| {
            a.iter().find_map(|x| {
                let ver = x["name"]
                    .as_str()?
                    .strip_prefix("HeidiSQL_")?
                    .strip_suffix("_64_Portable.zip")?;
                ver.chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
                    .then(|| (x, ver.to_string()))
            })
        })
        .ok_or("HeidiSQL release has no 64-bit portable zip")?;
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("HeidiSQL asset has no URL")?;
    Ok(vec![Pkg {
        tool: Tool::Heidisql,
        label: format!("HeidiSQL {version}"),
        folder: String::new(),
        layout: Layout::StripTop,
        version,
        url: url.to_string(),
        checksum: asset_digest(asset).map_or(Checksum::None, Checksum::Sha256),
        size: asset["size"].as_u64(),
        recommended: true,
        note: Some("Portable build: its saved sessions stay in bin\\heidisql".into()),
        extra: None,
    }])
}

pub const ADMINER_INDEX: &str = "https://api.github.com/repos/vrana/adminer/releases/latest";

/// `adminer-<v>.php` (every driver, every language), saved as `bin\adminer\adminer.php`; Pilotlight
/// writes the `index.php` next to it.
pub fn adminer_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Adminer release: {e}"))?;
    let (asset, version) = v["assets"]
        .as_array()
        .and_then(|a| {
            a.iter().find_map(|x| {
                let ver = x["name"]
                    .as_str()?
                    .strip_prefix("adminer-")?
                    .strip_suffix(".php")?;
                ver.chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
                    .then(|| (x, ver.to_string()))
            })
        })
        .ok_or("Adminer release has no adminer-<version>.php")?;
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or("Adminer asset has no URL")?;
    Ok(vec![Pkg {
        tool: Tool::Adminer,
        label: format!("Adminer {version}"),
        folder: String::new(),
        layout: Layout::File("adminer.php".into()),
        version,
        url: url.to_string(),
        checksum: asset_digest(asset).map_or(Checksum::None, Checksum::Sha256),
        size: asset["size"].as_u64(),
        recommended: true,
        note: Some(
            "One PHP file for MySQL and PostgreSQL, served at adminer.<tld> to this PC only".into(),
        ),
        extra: None,
    }])
}

// ---- Composer: getcomposer.org/versions ---------------------------------------------------

pub const COMPOSER_INDEX: &str = "https://getcomposer.org/versions";

pub fn composer_release(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Composer versions: {e}"))?;
    let version = v["stable"][0]["version"]
        .as_str()
        .ok_or("Composer versions has no stable release")?
        .to_string();
    Ok(vec![Pkg {
        tool: Tool::Composer,
        label: format!("Composer {version}"),
        version,
        folder: String::new(),
        url: "https://getcomposer.org/download/latest-stable/composer.phar".into(),
        checksum: Checksum::Sha256List {
            url: "https://getcomposer.org/download/latest-stable/composer.phar.sha256".into(),
            file: None,
        },
        size: None,
        recommended: true,
        layout: Layout::File("composer.phar".into()),
        note: Some("Needs PHP".into()),
        extra: None,
    }])
}

// ---- MariaDB: downloads.mariadb.org REST API ---------------------------------------------

pub const MARIADB_MAJORS: &str = "https://downloads.mariadb.org/rest-api/mariadb/";

pub fn mariadb_latest_url(major: &str) -> String {
    format!("https://downloads.mariadb.org/rest-api/mariadb/{major}/latest/")
}

/// Stable long-term-support majors, newest first (at most three).
pub fn mariadb_majors(json: &str) -> Result<Vec<String>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("MariaDB releases: {e}"))?;
    let list = v["major_releases"]
        .as_array()
        .ok_or("MariaDB releases has no major_releases")?;
    let mut out: Vec<String> = list
        .iter()
        .filter(|r| {
            r["release_status"] == "Stable" && r["release_support_type"] == "Long Term Support"
        })
        .filter_map(|r| r["release_id"].as_str().map(str::to_string))
        .collect();
    out.sort_by_key(|m| std::cmp::Reverse(version_key(m)));
    out.truncate(3);
    Ok(out)
}

/// The Windows x64 zip of a `/<major>/latest/` response.
pub fn mariadb_release(json: &str) -> Result<Option<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("MariaDB release: {e}"))?;
    let Some(releases) = v["releases"].as_object() else {
        return Ok(None);
    };
    for (id, rel) in releases {
        let Some(files) = rel["files"].as_array() else {
            continue;
        };
        let Some(f) = files.iter().find(|f| {
            f["file_name"]
                .as_str()
                .is_some_and(|n| n.ends_with("-winx64.zip"))
        }) else {
            continue;
        };
        let name = f["file_name"].as_str().unwrap_or_default();
        let sha = f["checksum"]["sha256sum"].as_str().unwrap_or_default();
        let Some(url) = f["file_download_url"].as_str() else {
            continue;
        };
        let url = match url.strip_prefix("http://") {
            Some(rest) => format!("https://{rest}"),
            None => url.to_string(),
        };
        return Ok(Some(Pkg {
            tool: Tool::Mariadb,
            label: format!("MariaDB {id}"),
            version: id.clone(),
            folder: name.trim_end_matches(".zip").to_string(),
            url,
            checksum: if is_hex(sha, 64) {
                Checksum::Sha256(sha.to_ascii_lowercase())
            } else {
                Checksum::None
            },
            size: None,
            recommended: false,
            layout: Layout::StripTop,
            note: Some("LTS".into()),
            extra: None,
        }));
    }
    Ok(None)
}

// ---- PostgreSQL: postgresql.org/versions.json + EnterpriseDB's binaries zips ---------------

pub const POSTGRES_INDEX: &str = "https://www.postgresql.org/versions.json";
const EDB_BASE: &str = "https://get.enterprisedb.com/postgresql/";

/// EnterpriseDB's binaries zip for a version and build number (EDB re-publishes a version as
/// `-2`, `-3` when it rebuilds it). Pure.
pub fn postgres_zip_url(version: &str, build: u32) -> String {
    format!("{EDB_BASE}postgresql-{version}-{build}-windows-x64-binaries.zip")
}

/// The newest three supported majors with their latest minor, newest first, pointing at build
/// 1 (the installer looks for later builds). Recommended: the newest major past its `.0`
/// release, since drivers, extensions and hosting catch up with a new major over its first
/// months. Pure.
pub fn postgres_releases(json: &str) -> Result<Vec<Pkg>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("PostgreSQL versions: {e}"))?;
    let list = v.as_array().ok_or("PostgreSQL versions is not a list")?;
    let mut majors: Vec<(String, String)> = list
        .iter()
        .filter(|r| r["supported"] == true)
        .filter_map(|r| {
            let major = r["major"].as_str()?;
            let minor = match &r["latestMinor"] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            // EDB's Windows zips exist from 10 on; older majors are long out of support anyway
            (major.parse::<u32>().is_ok_and(|m| m >= 10)
                && minor.bytes().all(|b| b.is_ascii_digit()))
            .then(|| (major.to_string(), minor))
        })
        .collect();
    majors.sort_by_key(|(m, _)| std::cmp::Reverse(m.parse::<u32>().unwrap_or(0)));
    majors.truncate(3);
    let mut out: Vec<Pkg> = majors
        .into_iter()
        .map(|(major, minor)| {
            let version = format!("{major}.{minor}");
            Pkg {
                tool: Tool::Postgresql,
                label: format!("PostgreSQL {version}"),
                folder: format!("postgresql-{version}"),
                url: postgres_zip_url(&version, 1),
                checksum: Checksum::None,
                size: None,
                recommended: false,
                layout: Layout::Pick(vec!["bin".into(), "lib".into(), "share".into()]),
                note: Some(if minor == "0" {
                    "EnterpriseDB build; a new major, just released".into()
                } else {
                    "EnterpriseDB build; Pilotlight keeps the server and its command-line tools"
                        .into()
                }),
                extra: None,
                version,
            }
        })
        .collect();
    let pick = out
        .iter()
        .position(|p| !p.version.ends_with(".0"))
        .unwrap_or(0);
    if let Some(p) = out.get_mut(pick) {
        p.recommended = true;
    }
    Ok(out)
}

// ---- Apache: apachelounge.com/download ----------------------------------------------------

pub const APACHE_PAGE: &str = "https://www.apachelounge.com/download/";
const APACHE_BASE: &str = "https://www.apachelounge.com";

fn hrefs(html: &str) -> impl Iterator<Item = &str> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
}

/// The Win64 httpd zip (with its checksum file) and the matching mod_fcgid zip.
pub fn apache_release(html: &str) -> Result<Option<Pkg>, String> {
    let lower_ends = |h: &str, s: &str| h.to_ascii_lowercase().ends_with(s);
    let Some(httpd) = hrefs(html).find(|h| {
        h.contains("/binaries/httpd-2.4")
            && h.to_ascii_lowercase().contains("-win64-")
            && lower_ends(h, ".zip")
    }) else {
        return Ok(None);
    };
    let Some(fcgid) = hrefs(html).find(|h| {
        h.contains("mod_fcgid")
            && h.to_ascii_lowercase().contains("-win64-")
            && lower_ends(h, ".zip")
    }) else {
        return Err("Apache Lounge page lists Apache but no mod_fcgid for Win64".into());
    };
    let abs = |h: &str| {
        if h.starts_with("http") {
            h.to_string()
        } else {
            format!("{APACHE_BASE}{h}")
        }
    };
    let name = file_name(httpd);
    let folder = name
        .trim_end_matches(".zip")
        .trim_end_matches(".ZIP")
        .to_string();
    let version = folder
        .trim_start_matches("httpd-")
        .split('-')
        .next()
        .unwrap_or("")
        .to_string();
    let fcgid_name = file_name(fcgid);
    Ok(Some(Pkg {
        tool: Tool::Apache,
        label: format!("Apache {version}"),
        version,
        url: abs(httpd),
        checksum: Checksum::Sha256List {
            url: format!("{}.txt", abs(httpd)),
            file: Some(name.clone()),
        },
        folder,
        size: None,
        recommended: true,
        layout: Layout::Subdir("Apache24".into()),
        note: Some("Apache Lounge build, with mod_fcgid".into()),
        extra: Some(Box::new(Pkg {
            tool: Tool::Apache,
            label: fcgid_name.trim_end_matches(".zip").to_string(),
            version: String::new(),
            folder: String::new(),
            url: abs(fcgid),
            checksum: Checksum::None,
            size: None,
            recommended: false,
            layout: Layout::StripTop,
            note: None,
            extra: None,
        })),
    }))
}

// ---- Nginx: nginx.org/en/download.html ----------------------------------------------------

pub const NGINX_PAGE: &str = "https://nginx.org/en/download.html";

/// The Windows zip of the stable line (recommended) and of mainline. nginx.org signs its files
/// with PGP but publishes no checksums, so these rely on HTTPS.
pub fn nginx_releases(html: &str) -> Result<Vec<Pkg>, String> {
    let section = |title: &str| -> Option<&str> {
        let start = html.find(title)?;
        let rest = &html[start + title.len()..];
        let end = ["Mainline version", "Stable version", "Legacy versions"]
            .iter()
            .filter_map(|t| rest.find(t))
            .min()
            .unwrap_or(rest.len());
        Some(&rest[..end])
    };
    let mut out = Vec::new();
    for (title, recommended, note) in [
        ("Stable version", true, "stable"),
        ("Mainline version", false, "mainline"),
    ] {
        let Some(sec) = section(title) else { continue };
        let Some(href) = hrefs(sec).find(|h| h.contains("/download/nginx-") && h.ends_with(".zip"))
        else {
            continue;
        };
        let name = file_name(href);
        let folder = name.trim_end_matches(".zip").to_string();
        let version = folder.trim_start_matches("nginx-").to_string();
        out.push(Pkg {
            tool: Tool::Nginx,
            label: format!("Nginx {version}"),
            version,
            url: if href.starts_with("http") {
                href.to_string()
            } else {
                format!("https://nginx.org{href}")
            },
            folder,
            checksum: Checksum::None,
            size: None,
            recommended,
            layout: Layout::StripTop,
            note: Some(note.into()),
            extra: None,
        });
    }
    if out.is_empty() {
        return Err("nginx.org's download page listed no Windows zip".into());
    }
    Ok(out)
}

// ---- checksum files -----------------------------------------------------------------------

/// The SHA-256 for `file` in a checksum file. Understands `SHASUMS256.txt` (`<hex>  <file>`),
/// a bare `<hex>` file (Composer), and Apache Lounge's `SHA256-Checksum for: <file>:` blocks.
pub fn checksum_from_list(text: &str, file: Option<&str>) -> Option<String> {
    let text = text.trim_start_matches('\u{feff}');
    if let Some(f) = file {
        let tag = format!("SHA256-Checksum for: {f}:");
        if let Some(i) = text.find(&tag) {
            return text[i + tag.len()..]
                .split_whitespace()
                .next()
                .filter(|h| is_hex(h, 64))
                .map(str::to_ascii_lowercase);
        }
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            if let (Some(h), Some(name)) = (parts.next(), parts.next()) {
                if is_hex(h, 64) && name.trim_start_matches('*') == f {
                    return Some(h.to_ascii_lowercase());
                }
            }
        }
        return None;
    }
    text.split_whitespace()
        .next()
        .filter(|h| is_hex(h, 64))
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHP: &str = include_str!("testdata/php-releases.json");
    const NODE: &str = include_str!("testdata/node-index.json");
    const MAILPIT: &str = include_str!("testdata/mailpit-latest.json");
    const COMPOSER: &str = include_str!("testdata/composer-versions.json");
    const MDB_MAJORS: &str = include_str!("testdata/mariadb-majors.json");
    const MDB_118: &str = include_str!("testdata/mariadb-11.8-latest.json");
    const APACHE: &str = include_str!("testdata/apachelounge.html");
    const APACHE_TXT: &str = include_str!("testdata/httpd.zip.txt");

    #[test]
    fn php_latest_nts_per_minor_newest_first() {
        let p = php_releases(PHP).unwrap();
        let v: Vec<_> = p.iter().map(|p| p.version.as_str()).collect();
        assert_eq!(v, ["8.5.12", "8.4.27", "8.3.36", "8.2.35", "8.1.34"]);
        let p84 = &p[1];
        assert_eq!(p84.folder, "php-8.4.27-1-nts-Win32-vs17-x64");
        assert_eq!(
            p84.url,
            "https://downloads.php.net/~windows/releases/php-8.4.27-1-nts-Win32-vs17-x64.zip"
        );
        assert_eq!(
            p84.checksum,
            Checksum::Sha256(
                "dbae154a0a89791f36c3d48e68bae797878333e7d6cb5721e74617de59b63ab7".into()
            )
        );
        assert_eq!(p84.layout, Layout::Flat);
        assert!(p[0].recommended && !p84.recommended);
        assert!(p84.size.unwrap() > 30_000_000);
        // the folder name round-trips through discovery's version parsing
        assert_eq!(crate::php::discover::parse_version(&p84.folder), "8.4.27");
    }

    #[test]
    fn node_lts_lines_plus_current() {
        let p = node_releases(NODE).unwrap();
        assert!(!p.is_empty());
        assert!(p.iter().all(|x| !x.version.contains('-')), "no prereleases");
        let lts: Vec<_> = p.iter().filter(|x| x.label.contains("LTS")).collect();
        assert!(!lts.is_empty() && lts.len() <= 4);
        let rec: Vec<_> = p.iter().filter(|x| x.recommended).collect();
        assert_eq!(rec.len(), 1);
        assert!(rec[0].label.contains("LTS"));
        let first = &p[0];
        assert_eq!(
            first.url,
            format!(
                "https://nodejs.org/dist/v{0}/node-v{0}-win-x64.zip",
                first.version
            )
        );
        assert_eq!(first.folder, format!("node-v{}-win-x64", first.version));
        assert!(
            matches!(&first.checksum, Checksum::Sha256List { file: Some(f), .. } if f == &format!("{}.zip", first.folder))
        );
        let majors: std::collections::BTreeSet<_> = p
            .iter()
            .map(|x| x.version.split('.').next().unwrap().to_string())
            .collect();
        assert_eq!(majors.len(), p.len(), "one per major");
    }

    #[test]
    fn redis_msys2_zip_with_both_checksums() {
        let json = include_str!("testdata/redis-latest.json");
        let p = redis_release(json).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            (p[0].version.as_str(), p[0].folder.as_str()),
            ("8.10.3", "redis-8.10.3")
        );
        assert!(
            p[0].url.ends_with("/Redis-8.10.3-Windows-x64-msys2.zip"),
            "{}",
            p[0].url
        );
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "af16df340525b431e9ec8dabfd625d5e7a233f82805b5418819904ea909c447f".into()
            )
        );
        assert_eq!(p[0].layout, Layout::StripTop);
        // the notes' hash list alone is enough; a disagreement refuses
        let notes_only = json.replace("\"sha256:af16df", "\"sha1:af16df");
        assert!(matches!(
            redis_release(&notes_only).unwrap()[0].checksum,
            Checksum::Sha256(_)
        ));
        let tampered = json.replace("Hash      : AF16DF", "Hash      : 0016DF");
        assert!(redis_release(&tampered).is_err());
        // the with-Service zip's hash is not taken for the plain one
        assert_eq!(
            redis_listed_hash("Hash : AA\nPath : x\\a.zip\n", "a.zip"),
            None,
            "not a SHA-256"
        );
    }

    #[test]
    fn memcached_zip_keeps_only_its_bin_folder() {
        let p = memcached_release(include_str!("testdata/memcached-latest.json")).unwrap();
        assert_eq!(
            (p[0].version.as_str(), p[0].folder.as_str()),
            ("1.6.8", "memcached-1.6.8")
        );
        assert!(
            p[0].url.ends_with("/memcached-1.6.8-win64-mingw.zip"),
            "{}",
            p[0].url
        );
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "48ec62cef718f0d73698414b783c0e4a69821013553ca00afe0eed324eb5994b".into()
            )
        );
        assert_eq!(
            p[0].layout,
            Layout::Subdir("memcached-1.6.8-win64-mingw/bin".into())
        );
    }

    #[test]
    fn heidisql_portable_zip_with_digest() {
        let p = heidisql_release(include_str!("testdata/heidisql-latest.json")).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].version, "12.22");
        assert!(p[0].url.ends_with("/v12.22/HeidiSQL_12.22_64_Portable.zip"));
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "7b36821fa3e16cc37b511d41747efa4c8b980d1e3fa937e52c5931bcc4ee79b4".into()
            )
        );
        assert_eq!(
            (p[0].folder.as_str(), &p[0].layout),
            ("", &Layout::StripTop)
        );
        assert!(
            heidisql_release(r#"{"assets":[{"name":"HeidiSQL_12.22.0.7382_Setup.exe"}]}"#).is_err()
        );
    }

    #[test]
    fn adminer_full_php_file_with_digest() {
        let p = adminer_release(include_str!("testdata/adminer-latest.json")).unwrap();
        assert_eq!(p[0].version, "6.3.1");
        // the build with every driver, not -en, -mysql or editor
        assert!(p[0].url.ends_with("/v6.3.1/adminer-6.3.1.php"));
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "a9aed04e4e68c4e46283804a69ee70cad4fbf23203b46470b760868b2fd9bd76".into()
            )
        );
        assert_eq!(p[0].layout, Layout::File("adminer.php".into()));
        let no_digest = r#"{"assets":[{"name":"adminer-6.3.1.php","browser_download_url":"https://x/adminer-6.3.1.php"}]}"#;
        assert_eq!(
            adminer_release(no_digest).unwrap()[0].checksum,
            Checksum::None
        );
    }

    #[test]
    fn cloudflared_exe_with_both_checksums() {
        let json = include_str!("testdata/cloudflared-latest.json");
        let p = cloudflared_release(json).unwrap();
        assert_eq!(p[0].version, "2026.11.1");
        assert!(p[0]
            .url
            .ends_with("/2026.11.1/cloudflared-windows-amd64.exe"));
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "341deda3db5ec498a0482254d6c38c0b7cf01a30c37bb5dd95d2216d08955e35".into()
            )
        );
        assert_eq!(p[0].layout, Layout::File("cloudflared.exe".into()));
        // the notes alone are enough; a mismatch is refused
        let notes_only = json.replace("sha256:341deda3", "md5:341deda3");
        assert!(matches!(
            cloudflared_release(&notes_only).unwrap()[0].checksum,
            Checksum::Sha256(_)
        ));
        let tampered = json.replace(
            "cloudflared-windows-amd64.exe: 341deda3",
            "cloudflared-windows-amd64.exe: 000deda3",
        );
        assert!(cloudflared_release(&tampered).is_err());
    }

    #[test]
    fn mailpit_windows_zip_with_digest() {
        let p = mailpit_release(MAILPIT).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].version, "1.33.1");
        assert!(p[0].url.ends_with("/v1.33.1/mailpit-windows-amd64.zip"));
        assert_eq!(
            p[0].checksum,
            Checksum::Sha256(
                "0bcf8f1e7c21005b30c206064ff2f37dac602ef66774e558379d326f5673d652".into()
            )
        );
        assert_eq!(p[0].folder, "");
    }

    #[test]
    fn composer_latest_stable() {
        let p = composer_release(COMPOSER).unwrap();
        assert_eq!(p[0].version, "2.11.2");
        assert_eq!(p[0].layout, Layout::File("composer.phar".into()));
    }

    #[test]
    fn mariadb_lts_majors_and_zip() {
        let m = mariadb_majors(MDB_MAJORS).unwrap();
        assert_eq!(m, ["12.3", "11.8", "11.4"]);
        let p = mariadb_release(MDB_118).unwrap().unwrap();
        assert_eq!(p.version, "11.8.9");
        assert_eq!(p.folder, "mariadb-11.8.9-winx64");
        assert!(p.url.starts_with("https://"), "{}", p.url);
        assert_eq!(
            p.checksum,
            Checksum::Sha256(
                "830c46727d9278eae212ae3eca44eeb9e71b2a68704e95f344a64fba7b1963f5".into()
            )
        );
        assert_eq!(p.layout, Layout::StripTop);
    }

    #[test]
    fn apache_win64_with_fcgid() {
        let p = apache_release(APACHE).unwrap().unwrap();
        assert_eq!(p.version, "2.4.71");
        assert_eq!(p.folder, "httpd-2.4.71-261112-Win64-VS18");
        assert_eq!(p.url, "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip");
        assert_eq!(p.layout, Layout::Subdir("Apache24".into()));
        let Checksum::Sha256List { url, file } = &p.checksum else {
            panic!()
        };
        assert!(url.ends_with(".zip.txt"));
        assert_eq!(
            checksum_from_list(APACHE_TXT, file.as_deref()).unwrap(),
            "44961a929dff16b767b3adbcea55760a942a00239b2891dc55806be34029e1fc"
        );
        let fcgid = p.extra.unwrap();
        assert_eq!(
            fcgid.url,
            "https://www.apachelounge.com/download/VS18/modules/mod_fcgid-2.3.10-win64-VS18.zip"
        );
    }

    #[test]
    fn nginx_stable_and_mainline() {
        let p = nginx_releases(include_str!("testdata/nginx-download.html")).unwrap();
        let v: Vec<_> = p
            .iter()
            .map(|x| (x.version.as_str(), x.recommended))
            .collect();
        assert_eq!(v, [("1.30.6", true), ("1.31.8", false)]);
        assert_eq!(p[0].url, "https://nginx.org/download/nginx-1.30.6.zip");
        assert_eq!(p[0].folder, "nginx-1.30.6");
        assert_eq!(p[0].layout, Layout::StripTop);
        assert!(nginx_releases("<html></html>").is_err());
    }

    #[test]
    fn postgres_newest_three_majors_past_dot_zero_recommended() {
        let p = postgres_releases(include_str!("testdata/postgresql-versions.json")).unwrap();
        let v: Vec<_> = p
            .iter()
            .map(|x| (x.version.as_str(), x.recommended))
            .collect();
        assert_eq!(v, [("19.0", false), ("18.7", true), ("17.12", false)]);
        assert_eq!(p[1].folder, "postgresql-18.7");
        assert_eq!(
            p[1].url,
            "https://get.enterprisedb.com/postgresql/postgresql-18.7-1-windows-x64-binaries.zip"
        );
        assert_eq!(
            p[1].layout,
            Layout::Pick(vec!["bin".into(), "lib".into(), "share".into()])
        );
        assert_eq!(p[1].checksum, Checksum::None);
        // a lone .0 is still recommended; unsupported and pre-10 majors are left out
        let one = r#"[{"major":"19","latestMinor":"0","supported":true},{"major":"9.6","latestMinor":"24","supported":true},{"major":"14","latestMinor":"9","supported":false}]"#;
        let p = postgres_releases(one).unwrap();
        assert_eq!(p.len(), 1);
        assert!(p[0].recommended);
        assert_eq!(
            postgres_zip_url("18.7", 2),
            "https://get.enterprisedb.com/postgresql/postgresql-18.7-2-windows-x64-binaries.zip"
        );
    }

    #[test]
    fn checksum_lists() {
        let shasums = "aaaa  other.zip\n5355ae6d7c49eddcfde7d34ac3486820600a831bf81dc3bdca5c8db6a9bb0e76  node-v24.11.1-win-x64.zip\n";
        assert_eq!(
            checksum_from_list(shasums, Some("node-v24.11.1-win-x64.zip")).unwrap(),
            "5355ae6d7c49eddcfde7d34ac3486820600a831bf81dc3bdca5c8db6a9bb0e76"
        );
        assert_eq!(checksum_from_list(shasums, Some("missing.zip")), None);
        assert_eq!(
            checksum_from_list(
                "DD158C0AFD41D15FAC89E1B4E47B5D42911FE316C3687CD5EDAC98319B25D028\n",
                None
            )
            .unwrap(),
            "dd158c0afd41d15fac89e1b4e47b5d42911fe316c3687cd5edac98319b25d028"
        );
        assert_eq!(checksum_from_list("not a hash", None), None);
    }
}
