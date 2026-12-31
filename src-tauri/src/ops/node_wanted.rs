//! Which Node version a site asks for (`.nvmrc`, `.node-version`, or `package.json` `engines.node`),
//! and whether an installed version satisfies it. Pure, except for reading the three files.
//!
//! Anything the matcher does not understand (`lts/*`, `*`, hyphen ranges, `x` wildcards) counts as
//! unknown, not wrong: no warning is shown for it.

use std::path::Path;

/// The first file that names a version wins, in this order.
const FILES: &[&str] = &[".nvmrc", ".node-version"];

/// `(source, spec)` for a site folder, e.g. `(".nvmrc", "20")`. `package.json` `engines.node` comes last.
pub fn read_wanted(site: &Path) -> Option<(String, String)> {
    for name in FILES {
        if let Ok(text) = std::fs::read_to_string(site.join(name)) {
            // the first line that says something, without its comment
            let line = text
                .lines()
                .map(|l| l.split('#').next().unwrap_or_default().trim())
                .find(|l| !l.is_empty());
            if let Some(line) = line {
                return Some(((*name).to_string(), line.to_string()));
            }
        }
    }
    let text = std::fs::read_to_string(site.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let spec = json.get("engines")?.get("node")?.as_str()?.trim();
    (!spec.is_empty()).then(|| ("package.json engines".to_string(), spec.to_string()))
}

/// Pads or cuts a version to three numbers.
fn tri(v: &[u64]) -> [u64; 3] {
    [
        v.first().copied().unwrap_or(0),
        v.get(1).copied().unwrap_or(0),
        v.get(2).copied().unwrap_or(0),
    ]
}

/// Whether `version` (e.g. `[20, 19, 1]`) satisfies `spec`. `None` when the spec is not one this
/// matcher handles.
pub fn satisfies(spec: &str, version: &[u64]) -> Option<bool> {
    let spec = spec.trim();
    if spec.is_empty()
        || spec.contains(['*', 'x', 'X', '-'])
        || spec.to_ascii_lowercase().contains("lts")
        || version.is_empty()
    {
        return None;
    }
    let mut unknown = false;
    for alt in spec.split("||") {
        match all_of(alt, version) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => unknown = true,
        }
    }
    (!unknown).then_some(false)
}

/// Every comparator in one `||` alternative must hold. `>= 20` (operator, space, number) is one.
fn all_of(alt: &str, version: &[u64]) -> Option<bool> {
    let mut tokens: Vec<String> = Vec::new();
    let mut pending = String::new();
    for t in alt.split_whitespace() {
        if matches!(t, ">=" | "<=" | ">" | "<" | "=" | "^" | "~") {
            pending.push_str(t);
        } else {
            tokens.push(format!("{pending}{t}"));
            pending.clear();
        }
    }
    if !pending.is_empty() || tokens.is_empty() {
        return None;
    }
    let mut all = true;
    for c in &tokens {
        all &= comparator(c, version)?;
    }
    Some(all)
}

/// The next version after a partial one: `20` -> `21.0.0`, `20.19` -> `20.20.0`.
fn bump_partial(nums: &[u64]) -> [u64; 3] {
    match nums.len() {
        1 => [nums[0] + 1, 0, 0],
        _ => [nums[0], nums[1] + 1, 0],
    }
}

/// One comparator such as `>=20.19`, `^22`, `~22.12.0`, `20` or `v22.12.0` (`None` if malformed).
fn comparator(c: &str, version: &[u64]) -> Option<bool> {
    let ops = [">=", "<=", ">", "<", "=", "^", "~"];
    let op = ops
        .iter()
        .find(|o| c.starts_with(**o))
        .copied()
        .unwrap_or("");
    let rest = c[op.len()..].trim_start_matches('v');
    let nums: Vec<u64> = rest
        .split('.')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.is_empty() || nums.len() > 3 {
        return None;
    }
    let v = tri(version);
    let partial = nums.len() < 3;
    let base = tri(&nums);
    let lt = |a: [u64; 3], b: [u64; 3]| a < b;
    Some(match op {
        "" | "=" if partial => version.len() >= nums.len() && version[..nums.len()] == nums[..],
        "" | "=" => v == base,
        ">=" => v >= base,
        "<=" if partial => lt(v, bump_partial(&nums)),
        "<=" => v <= base,
        ">" if partial => v >= bump_partial(&nums),
        ">" => v > base,
        "<" => lt(v, base),
        "^" => {
            // ^X keeps major X, ^0.Y keeps minor Y, ^0.0.Z keeps patch Z
            let upper = if base[0] > 0 || nums.len() == 1 {
                [base[0] + 1, 0, 0]
            } else if base[1] > 0 || nums.len() == 2 {
                [0, base[1] + 1, 0]
            } else {
                [0, 0, base[2] + 1]
            };
            v >= base && lt(v, upper)
        }
        "~" => {
            let upper = if nums.len() == 1 {
                [base[0] + 1, 0, 0]
            } else {
                [base[0], base[1] + 1, 0]
            };
            v >= base && lt(v, upper)
        }
        _ => return None,
    })
}

/// The version of the Node folder Pilotlight would put first for a site, read from its name
/// (`node-v22.12.0-win-x64`, nvm's `v20.11.0`). A folder without one gives `None`: no check is made.
pub fn installed_version(dir: &Path) -> Option<Vec<u64>> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    name.split('-')
        .find_map(|t| {
            t.strip_prefix('v')
                .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        })
        .and_then(|v| {
            v.split('.')
                .map(|p| p.parse::<u64>().ok())
                .collect::<Option<Vec<_>>>()
        })
}

/// What the Sites page shows for a site: the version it asks for, the Node it would get, and
/// whether they agree (`None` when either side is unknown).
pub fn hint(state: &crate::state::AppState, site: &Path) -> Option<crate::types::SiteNode> {
    let (source, wanted) = read_wanted(site)?;
    let node = crate::install::node_dir(state);
    let installed = node.as_deref().and_then(installed_version);
    let ok = installed.as_deref().and_then(|v| satisfies(&wanted, v));
    Some(crate::types::SiteNode {
        wanted,
        source,
        installed: installed.map(|v| v.iter().map(u64::to_string).collect::<Vec<_>>().join(".")),
        ok,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_partial_versions() {
        assert_eq!(satisfies("22", &[22, 12, 0]), Some(true));
        assert_eq!(satisfies("22", &[23, 0, 0]), Some(false));
        assert_eq!(satisfies("22.12", &[22, 12, 9]), Some(true));
        assert_eq!(satisfies("22.12", &[22, 13, 0]), Some(false));
        assert_eq!(satisfies("v22.12.0", &[22, 12, 0]), Some(true));
        assert_eq!(satisfies("22.12.0", &[22, 12, 1]), Some(false));
    }

    #[test]
    fn comparison_ranges() {
        assert_eq!(satisfies(">=20.19", &[20, 18, 1]), Some(false));
        assert_eq!(satisfies(">=20.19", &[20, 19, 0]), Some(true));
        assert_eq!(
            satisfies(">= 20", &[20, 0, 0]),
            Some(true),
            "operator and number may be spaced"
        );
        assert_eq!(satisfies(">20", &[20, 9, 9]), Some(false));
        assert_eq!(satisfies(">20", &[21, 0, 0]), Some(true));
        assert_eq!(satisfies("<22", &[21, 9, 9]), Some(true));
        assert_eq!(satisfies("<=22", &[22, 9, 9]), Some(true));
        assert_eq!(satisfies(">=20 <23", &[22, 1, 0]), Some(true));
        assert_eq!(satisfies(">=20 <23", &[23, 0, 0]), Some(false));
    }

    #[test]
    fn caret_and_tilde() {
        assert_eq!(satisfies("^18", &[20, 0, 0]), Some(false));
        assert_eq!(satisfies("^18", &[18, 5, 0]), Some(true));
        assert_eq!(satisfies("^20.19.0", &[20, 19, 5]), Some(true));
        assert_eq!(satisfies("^20.19.0", &[21, 0, 0]), Some(false));
        assert_eq!(satisfies("^0.2.3", &[0, 2, 9]), Some(true));
        assert_eq!(satisfies("^0.2.3", &[0, 3, 0]), Some(false));
        assert_eq!(satisfies("~22.12", &[22, 12, 9]), Some(true));
        assert_eq!(satisfies("~22.12", &[22, 13, 0]), Some(false));
        assert_eq!(satisfies("~22", &[22, 99, 0]), Some(true));
    }

    #[test]
    fn alternatives() {
        assert_eq!(satisfies("18 || 20", &[20, 1, 0]), Some(true));
        assert_eq!(satisfies("18 || 20", &[22, 0, 0]), Some(false));
        assert_eq!(satisfies("18 || >=22", &[22, 0, 0]), Some(true));
    }

    #[test]
    fn unknown_specs_are_not_judged() {
        for spec in [
            "lts/*", "lts/iron", "*", "20.x", "18 - 20", "", "latest", "node", ">=abc",
        ] {
            assert_eq!(
                satisfies(spec, &[20, 0, 0]),
                None,
                "{spec:?} must be unknown"
            );
        }
    }

    #[test]
    fn reads_the_first_file_that_names_a_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        assert_eq!(read_wanted(p), None);
        std::fs::write(p.join("package.json"), r#"{"engines":{"node":">=20.19"}}"#).unwrap();
        assert_eq!(
            read_wanted(p),
            Some(("package.json engines".into(), ">=20.19".into()))
        );
        std::fs::write(p.join(".node-version"), "18.20.4\n").unwrap();
        assert_eq!(
            read_wanted(p),
            Some((".node-version".into(), "18.20.4".into()))
        );
        std::fs::write(p.join(".nvmrc"), "\n  v22  \n").unwrap();
        assert_eq!(read_wanted(p), Some((".nvmrc".into(), "v22".into())));
    }

    #[test]
    fn a_blank_or_comment_nvmrc_falls_through() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::write(p.join(".nvmrc"), "# only a comment\n").unwrap();
        std::fs::write(p.join("package.json"), r#"{"engines":{"node":"20"}}"#).unwrap();
        assert_eq!(
            read_wanted(p),
            Some(("package.json engines".into(), "20".into()))
        );
        std::fs::write(p.join(".nvmrc"), "# LTS\n22.12 # for Vite\n").unwrap();
        assert_eq!(read_wanted(p), Some((".nvmrc".into(), "22.12".into())));
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn reads_the_version_from_the_folder_name() {
        assert_eq!(
            installed_version(Path::new(r"C:\x\node-v22.12.0-win-x64")),
            Some(vec![22, 12, 0])
        );
        assert_eq!(
            installed_version(Path::new(r"C:\nvm\v20.11.1")),
            Some(vec![20, 11, 1])
        );
        assert_eq!(
            installed_version(Path::new(r"C:\Program Files\nodejs")),
            None
        );
    }
}
