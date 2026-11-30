//! Guards: conditions in `when` (is the action offered?) and `only_if` (is this step run?).
//!
//! | guard                | true when                                                     |
//! |----------------------|---------------------------------------------------------------|
//! | `laravel`            | the site is a Laravel app                                      |
//! | `file:<path>`        | the file or folder exists (relative to the site, else root)   |
//! | `env:KEY` / `env:KEY=value` | the site's .env sets KEY (to value, case-insensitive)  |
//! | `service:<name>`     | a service with that name is configured                        |
//! | `running:<name>`     | that service is running                                       |
//! | `ext:<name>`         | the PHP the action uses loads that extension                  |
//! | `php>=8.3`           | that PHP is at least this version                             |
//! | `tool:<name>`        | node, npm, composer or git is available                       |
//!
//! Prefix any guard with `!` to negate it.

/// The tools `tool:` knows.
pub const TOOLS: &[&str] = &["node", "npm", "composer", "git"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Laravel,
    File(String),
    Env(String, Option<String>),
    Service(String),
    Running(String),
    Ext(String),
    PhpAtLeast(Vec<u64>),
    Tool(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub negate: bool,
    pub kind: Kind,
}

fn plain(s: &str, what: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("{what} is missing"));
    }
    Ok(s.to_string())
}

/// Parses one guard (pure).
pub fn parse(text: &str) -> Result<Guard, String> {
    let t = text.trim();
    let (negate, t) = match t.strip_prefix('!') {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let kind = if t == "laravel" {
        Kind::Laravel
    } else if let Some(v) = t.strip_prefix("php>=") {
        let parts: Vec<u64> = v
            .trim()
            .split('.')
            .map(|p| p.parse::<u64>())
            .collect::<Result<_, _>>()
            .map_err(|_| format!("{text}: write a version like php>=8.3"))?;
        Kind::PhpAtLeast(parts)
    } else if let Some((k, v)) = t.split_once(':') {
        match k {
            "file" => {
                let p = plain(v, "the path")?;
                if p.contains("..") {
                    return Err(format!("{text}: the path may not contain .."));
                }
                Kind::File(p)
            }
            "env" => match v.split_once('=') {
                Some((key, val)) => {
                    Kind::Env(plain(key, "the .env key")?, Some(val.trim().to_string()))
                }
                None => Kind::Env(plain(v, "the .env key")?, None),
            },
            "service" => Kind::Service(plain(v, "the service name")?),
            "running" => Kind::Running(plain(v, "the service name")?),
            "ext" => Kind::Ext(plain(v, "the extension name")?.to_ascii_lowercase()),
            "tool" => {
                let tool = plain(v, "the tool")?;
                if !TOOLS.contains(&tool.as_str()) {
                    return Err(format!("{text}: the tools are {}", TOOLS.join(", ")));
                }
                Kind::Tool(tool)
            }
            _ => return Err(format!("unknown guard {text:?}")),
        }
    } else {
        return Err(format!("unknown guard {text:?}"));
    };
    Ok(Guard { negate, kind })
}

/// What guards are checked against. Implemented over the real stack in `run`, and by fakes in
/// tests.
pub trait Facts {
    /// `None`: no site (global or service action).
    fn laravel(&self) -> Option<bool>;
    fn exists(&self, rel: &str) -> bool;
    /// `None`: no site, or no .env.
    fn env(&self, key: &str) -> Option<String>;
    fn service(&self, name: &str) -> bool;
    fn running(&self, name: &str) -> bool;
    fn ext(&self, name: &str) -> bool;
    fn php_version(&self) -> Option<Vec<u64>>;
    fn tool(&self, name: &str) -> bool;
}

fn ver(v: &[u64]) -> String {
    v.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

/// Whether the guard holds; `Err` carries a reason a person can act on.
pub fn check(g: &Guard, f: &dyn Facts) -> Result<(), String> {
    let (holds, yes, no) = match &g.kind {
        Kind::Laravel => {
            let l = f.laravel().unwrap_or(false);
            (
                l,
                "it is a Laravel app".to_string(),
                "it is not a Laravel app".to_string(),
            )
        }
        Kind::File(p) => (
            f.exists(p),
            format!("{p} exists"),
            format!("{p} does not exist"),
        ),
        Kind::Env(k, None) => {
            let v = f.env(k).filter(|v| !v.is_empty());
            (
                v.is_some(),
                format!(".env sets {k}"),
                format!(".env does not set {k}"),
            )
        }
        Kind::Env(k, Some(want)) => {
            let v = f.env(k);
            let holds = v.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(want));
            (
                holds,
                format!("{k} is {want}"),
                format!(
                    "{k} is {}",
                    v.map_or("not set".into(), |v| if v.is_empty() {
                        "empty".into()
                    } else {
                        v
                    })
                ),
            )
        }
        Kind::Service(n) => (
            f.service(n),
            format!("{n} is configured"),
            format!("no {n} service is configured"),
        ),
        Kind::Running(n) => (
            f.running(n),
            format!("{n} is running"),
            format!("{n} is not running"),
        ),
        Kind::Ext(n) => (
            f.ext(n),
            format!("PHP loads {n}"),
            format!("PHP does not load the {n} extension"),
        ),
        Kind::PhpAtLeast(min) => {
            let v = f.php_version();
            let holds = v.as_ref().is_some_and(|v| v.as_slice() >= min.as_slice());
            let have = v.map_or("no PHP".to_string(), |v| format!("PHP {}", ver(&v)));
            (
                holds,
                format!("{have} is {} or newer", ver(min)),
                format!("needs PHP {} or newer ({have})", ver(min)),
            )
        }
        Kind::Tool(t) => (
            f.tool(t),
            format!("{t} is available"),
            format!("{t} was not found"),
        ),
    };
    match (holds, g.negate) {
        (true, false) | (false, true) => Ok(()),
        (true, true) => Err(yes),
        (false, false) => Err(no),
    }
}

/// The first guard in `list` that fails, as a reason (unparseable guards fail too).
pub fn first_failure(list: &[String], f: &dyn Facts) -> Option<String> {
    list.iter().find_map(|text| match parse(text) {
        Ok(g) => check(&g, f).err(),
        Err(e) => Some(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Facts for Fake {
        fn laravel(&self) -> Option<bool> {
            Some(true)
        }
        fn exists(&self, rel: &str) -> bool {
            rel == "package.json"
        }
        fn env(&self, key: &str) -> Option<String> {
            (key == "DB_CONNECTION").then(|| "mysql".into())
        }
        fn service(&self, name: &str) -> bool {
            name == "mysql"
        }
        fn running(&self, _: &str) -> bool {
            false
        }
        fn ext(&self, name: &str) -> bool {
            name == "pdo_mysql"
        }
        fn php_version(&self) -> Option<Vec<u64>> {
            Some(vec![8, 3, 6])
        }
        fn tool(&self, name: &str) -> bool {
            name == "npm"
        }
    }

    fn ok(s: &str) -> bool {
        check(&parse(s).unwrap(), &Fake).is_ok()
    }

    #[test]
    fn parses_every_kind() {
        assert_eq!(
            parse("!running:mysql").unwrap(),
            Guard {
                negate: true,
                kind: Kind::Running("mysql".into())
            }
        );
        assert_eq!(
            parse("env:DB_CONNECTION=mysql").unwrap().kind,
            Kind::Env("DB_CONNECTION".into(), Some("mysql".into()))
        );
        assert_eq!(
            parse("php>=8.3").unwrap().kind,
            Kind::PhpAtLeast(vec![8, 3])
        );
        assert!(parse("tool:docker").is_err());
        assert!(parse("file:../x").is_err());
        assert!(parse("php>=eight").is_err());
        assert!(parse("weird").is_err());
        assert!(parse("file:").is_err());
    }

    #[test]
    fn checks_against_facts() {
        assert!(ok("laravel") && ok("file:package.json") && !ok("file:composer.lock"));
        assert!(
            ok("env:DB_CONNECTION=MySQL") && !ok("env:DB_CONNECTION=sqlite") && !ok("env:APP_KEY")
        );
        assert!(ok("service:mysql") && !ok("running:mysql") && ok("!running:mysql"));
        assert!(ok("ext:pdo_mysql") && !ok("ext:redis"));
        assert!(ok("php>=8.2") && ok("php>=8.3") && !ok("php>=8.4"));
        assert!(ok("tool:npm") && !ok("tool:node"));
        assert_eq!(
            check(&parse("php>=8.4").unwrap(), &Fake).unwrap_err(),
            "needs PHP 8.4 or newer (PHP 8.3.6)"
        );
        assert_eq!(
            first_failure(&["laravel".into(), "running:mysql".into()], &Fake).as_deref(),
            Some("mysql is not running")
        );
        assert_eq!(first_failure(&[], &Fake), None);
    }
}
