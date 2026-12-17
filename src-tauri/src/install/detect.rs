//! What is there: version folders under `{root}\bin`, what a new terminal would run (fresh PATH
//! from the registry), nvm, Git and the Visual C++ runtime.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::env::fresh::{self, Hive};
use crate::php::discover::{parse_version, version_key};
use crate::types::{PathTool, Tool, ToolHealth, ToolStatus};
use crate::util::paths::is_under_or_same;

/// Subfolders of `dir` that contain `exe` (relative path), newest version first.
pub fn version_folders(dir: &Path, exe: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().join(exe).is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort_by(|a, b| {
        version_key(&parse_version(b))
            .cmp(&version_key(&parse_version(a)))
            .then_with(|| b.cmp(a))
    });
    v
}

/// `nvm` / `pilotlight` / `path`: where an exe found on PATH comes from.
pub fn source_of(exe: &Path, root: &Path, nvm_dirs: &[String]) -> String {
    let p = exe.to_string_lossy();
    if nvm_dirs
        .iter()
        .any(|d| !d.is_empty() && is_under_or_same(&p, d))
    {
        "nvm".into()
    } else if !root.as_os_str().is_empty() && is_under_or_same(&p, &root.to_string_lossy()) {
        "pilotlight".into()
    } else {
        "path".into()
    }
}

/// `v22.12.0` / `PHP 8.4.8 (cli) ...` / `git version 2.47.1.windows.1` -> the version (pure).
pub fn version_from_output(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.contains('.'))
        .map(|w| {
            // `2.47.1.windows.1` -> `2.47.1`
            w.split('.')
                .take_while(|p| p.chars().all(|c| c.is_ascii_digit()))
                .collect::<Vec<_>>()
                .join(".")
        })
}

fn run_version(exe: &Path, arg: &str) -> Option<String> {
    let (code, line) = crate::install::post::probe(exe, &[arg], Duration::from_secs(10))?;
    (code == 0).then(|| version_from_output(&line)).flatten()
}

/// The nvm-windows folders: `NVM_HOME` (nvm itself) and `NVM_SYMLINK` (the active Node).
pub fn nvm_dirs() -> Vec<String> {
    ["NVM_HOME", "NVM_SYMLINK"]
        .iter()
        .filter_map(|v| fresh::var(v))
        .filter(|s| !s.trim().is_empty())
        .collect()
}

/// `node.exe` a new terminal would run, if any.
pub fn system_node() -> Option<PathBuf> {
    fresh::which("node.exe")
}

/// Visual C++ 2015-2022+ x64 runtime version (`14.51.36247`), from the registry.
pub fn vc_runtime() -> Option<String> {
    for sub in [
        "SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64",
        "SOFTWARE\\WOW6432Node\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64",
    ] {
        if fresh::reg_dword(Hive::Machine, sub, "Installed") == Some(1) {
            if let Some(v) = fresh::reg_string(Hive::Machine, sub, "Version") {
                return Some(
                    v.trim_start_matches('v')
                        .trim_end_matches(".00")
                        .to_string(),
                );
            }
        }
    }
    None
}

/// The runtime newest Apache Lounge (VS18) builds need.
pub const VC_MIN: &[u64] = &[14, 50];

pub fn winget_available() -> bool {
    fresh::var("LOCALAPPDATA").is_some_and(|l| {
        Path::new(&l)
            .join("Microsoft")
            .join("WindowsApps")
            .join("winget.exe")
            .exists()
    })
}

fn on_path(exe: &str, version_arg: Option<&str>, root: &Path, nvm: &[String]) -> Option<PathTool> {
    let p = fresh::which(exe)?;
    Some(PathTool {
        version: version_arg.and_then(|a| run_version(&p, a)),
        source: source_of(&p, root, nvm),
        path: p.to_string_lossy().into_owned(),
    })
}

fn status(tool: Tool, label: &str, purpose: &str, install: &str) -> ToolStatus {
    ToolStatus {
        tool,
        label: label.into(),
        purpose: purpose.into(),
        health: ToolHealth::Missing,
        installed: Vec::new(),
        selected: None,
        removable: Vec::new(),
        on_path: None,
        note: None,
        install: install.into(),
        can_add_to_path: false,
    }
}

/// DBeaver Community where winget (per user or machine-wide) or its own installer puts it.
pub fn dbeaver_exe() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for var in ["LOCALAPPDATA", "ProgramFiles"] {
        if let Some(d) = fresh::var(var) {
            dirs.push(Path::new(&d).join("DBeaver"));
            dirs.push(Path::new(&d).join("Programs").join("DBeaver"));
        }
    }
    dirs.into_iter()
        .map(|d| d.join("dbeaver.exe"))
        .find(|p| p.is_file())
}

/// The Pilotlight-managed Node folder in use under `source` (`auto`, `system`, `pilotlight`), or `None`
/// when processes should use whatever PATH has (pure apart from the listing).
pub fn node_effective(
    root: &Path,
    selected: Option<&str>,
    source: &str,
    system: bool,
) -> Option<PathBuf> {
    let dir = root.join("bin").join("nodejs");
    let folders = version_folders(&dir, "node.exe");
    let pick = selected
        .filter(|s| folders.iter().any(|f| f == s))
        .map(str::to_string)
        .or_else(|| folders.first().cloned());
    match source {
        "system" => None,
        "pilotlight" => pick.map(|f| dir.join(f)),
        _ if system => None,
        _ => pick.map(|f| dir.join(f)),
    }
}

pub struct Ctx<'a> {
    pub root: &'a Path,
    pub root_valid: bool,
    pub versions: &'a std::collections::BTreeMap<String, String>,
    pub node_source: &'a str,
    pub winget: bool,
    /// `apache` or `nginx`: decides which of the two is required.
    pub web_server: &'a str,
}

/// Every row of the Setup page.
pub fn tools(c: &Ctx) -> Vec<ToolStatus> {
    let bin = c.root.join("bin");
    let nvm = nvm_dirs();
    let sel = |k: &str| c.versions.get(k).cloned();
    let dl = if c.root_valid { "download" } else { "none" };
    let wg = if c.winget { "winget" } else { "none" };
    let mut out = Vec::new();

    // PHP
    let mut s = status(Tool::Php, "PHP", "Runs your sites and the php command", dl);
    s.installed = version_folders(&bin.join("php"), "php.exe");
    s.selected = sel("php").filter(|f| s.installed.contains(f));
    s.on_path = on_path("php.exe", Some("-v"), c.root, &nvm);
    if !s.installed.is_empty() {
        s.health = ToolHealth::Ok;
        match &s.selected {
            None => {
                s.health = ToolHealth::Warn;
                s.note = Some("No version is selected yet: switch to one on the PHP page.".into());
            }
            Some(f) if !bin.join("php").join(f).join("php.ini").is_file() => {
                s.health = ToolHealth::Warn;
                s.note = Some("The selected PHP has no php.ini, so it runs without extensions. Create one on the PHP page.".into());
            }
            _ => {}
        }
        s.can_add_to_path = s.selected.is_some() && s.on_path.is_none();
        if let (Some(p), Some(_)) = (&s.on_path, &s.selected) {
            if p.source != "pilotlight" {
                s.note.get_or_insert(format!("A new terminal runs another PHP ({}). Switching versions on the PHP page puts Pilotlight's first.", p.path));
            }
        }
    }
    out.push(s);

    // Apache and Nginx: the one serving the sites is required, the other optional
    let nginx_serves = c.web_server == "nginx";
    let mut s = status(Tool::Apache, "Apache", "Web server for your sites", dl);
    s.installed = version_folders(&bin.join("apache"), "bin\\httpd.exe");
    s.selected = sel("apache").filter(|f| s.installed.contains(f));
    if !s.installed.is_empty() {
        s.health = ToolHealth::Ok;
    } else if nginx_serves {
        s.health = ToolHealth::Optional;
    }
    if nginx_serves {
        s.note = Some("Not in use: the Sites page is set to Nginx.".into());
    }
    out.push(s);

    let mut s = status(
        Tool::Nginx,
        "Nginx",
        "Alternative web server (PHP runs as FastCGI)",
        dl,
    );
    s.installed = version_folders(&bin.join("nginx"), "nginx.exe");
    s.selected = sel("nginx").filter(|f| s.installed.contains(f));
    s.health = match (s.installed.is_empty(), nginx_serves) {
        (false, _) => ToolHealth::Ok,
        (true, true) => ToolHealth::Missing,
        (true, false) => ToolHealth::Optional,
    };
    s.note = Some(
        if nginx_serves {
            "Serves your sites (switch on the Sites page)."
        } else if s.installed.is_empty() {
            "Install it, then switch to it on the Sites page."
        } else {
            "Installed. Switch to it on the Sites page."
        }
        .into(),
    );
    out.push(s);

    // MySQL / MariaDB share bin\mysql
    let mut s = status(Tool::Mysql, "MySQL / MariaDB", "Database server", dl);
    s.installed = version_folders(&bin.join("mysql"), "bin\\mysqld.exe");
    s.selected = sel("mysql").filter(|f| s.installed.contains(f));
    s.on_path = on_path("mysql.exe", None, c.root, &nvm);
    if !s.installed.is_empty() {
        s.health = ToolHealth::Ok;
        s.can_add_to_path = s.on_path.is_none();
    }
    out.push(s);

    // PostgreSQL (optional; installing turns its service on)
    let mut s = status(
        Tool::Postgresql,
        "PostgreSQL",
        "Database server (Laravel's pgsql connection)",
        dl,
    );
    s.installed = version_folders(&bin.join("postgresql"), "bin\\postgres.exe");
    s.selected = sel("postgresql").filter(|f| s.installed.contains(f));
    s.on_path = on_path("psql.exe", None, c.root, &nvm);
    if s.installed.is_empty() {
        s.health = ToolHealth::Optional;
    } else {
        s.health = ToolHealth::Ok;
        s.can_add_to_path = s.on_path.is_none();
        let current = s
            .selected
            .clone()
            .or_else(|| s.installed.first().cloned())
            .unwrap_or_default();
        if !bin
            .join("postgresql")
            .join(&current)
            .join(crate::install::post::PG_CONF)
            .is_file()
        {
            s.health = ToolHealth::Warn;
            s.note = Some(format!("{current} has no postgresql.conf from Pilotlight, so its service cannot start. Install a version from here to get one set up."));
        }
    }
    out.push(s);

    // Mailpit
    let mut s = status(
        Tool::Mailpit,
        "Mailpit",
        "Catches the mail your sites send",
        dl,
    );
    if bin.join("mailpit").join("mailpit.exe").is_file() {
        s.installed = vec!["mailpit".into()];
        s.health = ToolHealth::Ok;
    }
    out.push(s);

    // cloudflared (optional: sharing sites)
    let mut s = status(
        Tool::Cloudflared,
        "cloudflared",
        "Shares a site on the internet (Cloudflare quick tunnel, no account)",
        dl,
    );
    s.health = ToolHealth::Optional;
    if bin.join("cloudflared").join("cloudflared.exe").is_file() {
        s.installed = vec!["cloudflared.exe".into()];
        s.health = ToolHealth::Ok;
    } else if let Some(p) = crate::env::fresh::which("cloudflared.exe") {
        s.health = ToolHealth::Ok;
        s.on_path = Some(PathTool {
            version: run_version(&p, "--version"),
            source: "system".into(),
            path: p.to_string_lossy().into_owned(),
        });
        s.note = Some("Found on PATH; Pilotlight uses that one.".into());
    }
    out.push(s);

    // Redis and Memcached (optional caches; installing turns their service on)
    for (tool, label, purpose, key, exe) in [
        (
            Tool::Redis,
            "Redis",
            "Cache, queue and session store",
            "redis",
            "redis-server.exe",
        ),
        (
            Tool::Memcached,
            "Memcached",
            "Cache server",
            "memcached",
            "memcached.exe",
        ),
    ] {
        let mut s = status(tool, label, purpose, dl);
        s.installed = version_folders(&bin.join(key), exe);
        s.selected = sel(key).filter(|f| s.installed.contains(f));
        s.health = if s.installed.is_empty() {
            ToolHealth::Optional
        } else {
            ToolHealth::Ok
        };
        out.push(s);
    }

    // Database tools (optional): HeidiSQL and Adminer into bin, DBeaver through winget
    let mut s = status(
        Tool::Heidisql,
        "HeidiSQL",
        "Desktop database client (MySQL / MariaDB)",
        dl,
    );
    s.health = ToolHealth::Optional;
    if bin.join("heidisql").join("heidisql.exe").is_file() {
        s.installed = vec!["heidisql.exe".into()];
        s.health = ToolHealth::Ok;
    }
    out.push(s);

    let mut s = status(
        Tool::Adminer,
        "Adminer",
        "Database manager in the browser (MySQL and PostgreSQL), for this PC only",
        dl,
    );
    s.health = ToolHealth::Optional;
    let adminer = bin.join("adminer");
    match (
        adminer.join("adminer.php").is_file(),
        adminer.join("index.php").is_file(),
    ) {
        (true, true) => {
            s.installed = vec!["adminer.php".into()];
            s.health = ToolHealth::Ok;
        }
        (true, false) => {
            s.installed = vec!["adminer.php".into()];
            s.health = ToolHealth::Warn;
            s.note = Some("Pilotlight's index.php is missing from bin\\adminer, so it is not served. Install it again.".into());
        }
        _ => {}
    }
    out.push(s);

    let mut s = status(
        Tool::Dbeaver,
        "DBeaver",
        "Desktop database client for MySQL, PostgreSQL and more",
        wg,
    );
    s.health = ToolHealth::Optional;
    if let Some(p) = dbeaver_exe() {
        s.health = ToolHealth::Ok;
        s.on_path = Some(PathTool {
            path: p.to_string_lossy().into_owned(),
            version: None,
            source: "system".into(),
        });
    }
    out.push(s);

    // Composer
    let mut s = status(Tool::Composer, "Composer", "PHP package manager", dl);
    let phar = bin.join("composer").join("composer.phar");
    s.on_path = on_path("composer.bat", None, c.root, &nvm)
        .or_else(|| on_path("composer.exe", None, c.root, &nvm));
    if phar.is_file() {
        s.installed = vec!["composer.phar".into()];
        s.health = ToolHealth::Ok;
        s.can_add_to_path = s.on_path.is_none();
    } else if s.on_path.is_some() {
        s.health = ToolHealth::Ok;
        s.note = Some("Found on PATH; Pilotlight uses that one.".into());
    }
    out.push(s);

    // Node: system (PATH / nvm) or Pilotlight-managed
    let mut s = status(Tool::Node, "Node.js", "Vite, npm and front-end builds", dl);
    s.installed = version_folders(&bin.join("nodejs"), "node.exe");
    s.on_path = on_path("node.exe", Some("-v"), c.root, &nvm);
    let system = s.on_path.as_ref().is_some_and(|p| p.source != "pilotlight");
    s.selected = sel("node")
        .filter(|f| s.installed.contains(f))
        .or_else(|| s.installed.first().cloned());
    let eff = node_effective(c.root, sel("node").as_deref(), c.node_source, system);
    match (&s.on_path, &eff) {
        (_, Some(d)) => {
            s.health = ToolHealth::Ok;
            s.note = Some(format!(
                "Pilotlight uses its own Node {} for terminals and site processes.",
                parse_version(&d.file_name().unwrap_or_default().to_string_lossy())
            ));
            s.can_add_to_path = s.on_path.is_none();
        }
        (Some(p), None) => {
            s.health = ToolHealth::Ok;
            let from = if p.source == "nvm" {
                "nvm's active Node"
            } else {
                "Node from PATH"
            };
            s.note = Some(format!(
                "Pilotlight uses {from}{}.",
                p.version
                    .as_ref()
                    .map(|v| format!(" ({v})"))
                    .unwrap_or_default()
            ));
        }
        (None, None) if c.node_source == "system" => {
            s.health = ToolHealth::Missing;
            s.note = Some("Set to use the system Node, but no node.exe is on PATH.".into());
        }
        (None, None) => {}
    }
    out.push(s);

    // nvm (optional, winget)
    let mut s = status(
        Tool::Nvm,
        "nvm for Windows",
        "Switches Node versions system-wide",
        wg,
    );
    s.health = ToolHealth::Optional;
    if let Some(home) = fresh::var("NVM_HOME").filter(|h| Path::new(h).join("nvm.exe").is_file()) {
        let exe = Path::new(&home).join("nvm.exe");
        s.health = ToolHealth::Ok;
        s.on_path = Some(PathTool {
            version: run_version(&exe, "version"),
            source: "nvm".into(),
            path: exe.to_string_lossy().into_owned(),
        });
        if out
            .iter()
            .find(|t| t.tool == Tool::Node)
            .is_some_and(|n| n.on_path.is_none())
        {
            s.health = ToolHealth::Warn;
            s.note = Some(
                "nvm has no active Node: run `nvm install lts` then `nvm use lts` in a terminal."
                    .into(),
            );
        }
    }
    out.push(s);

    // Git (optional, winget; Laragon ships one in bin\git)
    let mut s = status(
        Tool::Git,
        "Git",
        "Version control; Composer and starter kits use it",
        wg,
    );
    s.health = ToolHealth::Optional;
    s.on_path = on_path("git.exe", Some("--version"), c.root, &nvm);
    let bundled = bin.join("git").join("cmd").join("git.exe");
    if s.on_path.is_some() || bundled.is_file() {
        s.health = ToolHealth::Ok;
        if s.on_path.is_none() {
            s.note =
                Some("Using the copy in bin\\git (Pilotlight terminals have it on PATH).".into());
        }
    }
    out.push(s);

    // Visual C++ runtime
    let mut s = status(
        Tool::Vcredist,
        "Visual C++ runtime",
        "PHP, Apache and MySQL need it",
        wg,
    );
    match vc_runtime() {
        Some(v) => {
            s.on_path = Some(PathTool {
                path: String::new(),
                version: Some(v.clone()),
                source: "system".into(),
            });
            s.health = if version_key(&v) >= VC_MIN.to_vec() {
                ToolHealth::Ok
            } else {
                ToolHealth::Warn
            };
            if s.health == ToolHealth::Warn {
                s.note = Some(format!("Version {v} is older than the latest Apache and PHP builds need (14.50+). Update it."));
            }
        }
        None => s.note = Some("Not found: PHP and Apache will not start without it.".into()),
    }
    out.push(s);
    for s in &mut out {
        if super::remove::layout(s.tool).is_some() {
            s.removable = super::remove::removable(s.selected.as_deref(), &s.installed);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_tool_output() {
        assert_eq!(version_from_output("v22.12.0").as_deref(), Some("22.12.0"));
        assert_eq!(
            version_from_output("PHP 8.4.8 (cli) (built: Jun  3 2025)").as_deref(),
            Some("8.4.8")
        );
        assert_eq!(
            version_from_output("git version 2.47.1.windows.1").as_deref(),
            Some("2.47.1")
        );
        assert_eq!(version_from_output("1.2.2").as_deref(), Some("1.2.2"));
        assert_eq!(version_from_output("nothing here"), None);
    }

    #[test]
    fn sources_of_path_hits() {
        let root = Path::new("C:\\pilotlight");
        let nvm = vec![
            "C:\\nvm4w\\nodejs".to_string(),
            "C:\\Users\\me\\AppData\\Roaming\\nvm".to_string(),
        ];
        assert_eq!(
            source_of(Path::new("C:\\nvm4w\\nodejs\\node.exe"), root, &nvm),
            "nvm"
        );
        assert_eq!(
            source_of(
                Path::new("C:\\pilotlight\\bin\\nodejs\\node-v24\\node.exe"),
                root,
                &nvm
            ),
            "pilotlight"
        );
        assert_eq!(
            source_of(Path::new("C:\\Program Files\\nodejs\\node.exe"), root, &nvm),
            "path"
        );
        assert_eq!(
            source_of(
                Path::new("C:\\Program Files\\nodejs\\node.exe"),
                Path::new(""),
                &[]
            ),
            "path"
        );
    }

    #[test]
    fn version_folders_sort_numerically() {
        let d = tempfile::tempdir().unwrap();
        for n in [
            "node-v9.11.2-win-x64",
            "node-v20.19.0-win-x64",
            "node-v22.1.0-win-x64",
            ".node-v99.pilotlight-tmp",
        ] {
            std::fs::create_dir_all(d.path().join(n)).unwrap();
            std::fs::write(d.path().join(n).join("node.exe"), b"").unwrap();
        }
        std::fs::create_dir_all(d.path().join("empty")).unwrap();
        assert_eq!(
            version_folders(d.path(), "node.exe"),
            [
                "node-v22.1.0-win-x64",
                "node-v20.19.0-win-x64",
                "node-v9.11.2-win-x64"
            ]
        );
    }

    #[test]
    fn node_source_rules() {
        let d = tempfile::tempdir().unwrap();
        let nodejs = d.path().join("bin").join("nodejs");
        for n in ["node-v20.19.0-win-x64", "node-v22.1.0-win-x64"] {
            std::fs::create_dir_all(nodejs.join(n)).unwrap();
            std::fs::write(nodejs.join(n).join("node.exe"), b"").unwrap();
        }
        let newest = Some(nodejs.join("node-v22.1.0-win-x64"));
        assert_eq!(
            node_effective(d.path(), None, "auto", false),
            newest,
            "auto, no system node: Pilotlight's newest"
        );
        assert_eq!(
            node_effective(d.path(), None, "auto", true),
            None,
            "auto with a system node: PATH wins"
        );
        assert_eq!(node_effective(d.path(), None, "system", false), None);
        assert_eq!(
            node_effective(d.path(), Some("node-v20.19.0-win-x64"), "pilotlight", true),
            Some(nodejs.join("node-v20.19.0-win-x64"))
        );
        assert_eq!(
            node_effective(d.path(), Some("gone"), "pilotlight", true),
            newest,
            "a missing selection falls back to the newest"
        );
        assert_eq!(
            node_effective(&d.path().join("nope"), None, "pilotlight", false),
            None
        );
    }
}
