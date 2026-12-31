//! Themes are JSON files: `{ "name", "description", "author", "light", "colors": { role: "#rrggbb" } }`.
//! The built-in ones are embedded (`defaults/themes`); `{PILOTLIGHT_HOME}\themes\*.json` adds more, and
//! a file named like a built-in replaces it. The id is the file name without `.json`.
//!
//! Only `surface`, `card`, `fg`, `accent`, `ok` and `danger` are required: the other roles are
//! mixed from those (see [`complete`]), and `light` follows the surface's brightness.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{CmdError, CmdResult};
use crate::types::{ThemeError, ThemeInfo, ThemesState};

/// Every colour role, as the CSS variables are named (`--color-<role>`).
pub const ROLES: [&str; 19] = [
    "surface",
    "sidebar",
    "card",
    "card-hi",
    "line",
    "fg",
    "muted",
    "faint",
    "accent",
    "accent-dim",
    "warn",
    "warn-dim",
    "ok",
    "ok-dim",
    "danger",
    "danger-dim",
    "info",
    "focus",
    "overlay",
];
pub const REQUIRED: [&str; 6] = ["surface", "card", "fg", "accent", "ok", "danger"];
pub const DEFAULT: &str = "soot";

macro_rules! builtin {
    ($($id:literal),* $(,)?) => { &[$(($id, include_str!(concat!("../defaults/themes/", $id, ".json")))),*] };
}

/// (id, JSON) of the themes Pilotlight ships, in the order Settings shows them.
pub const BUILTIN: &[(&str, &str)] = builtin!(
    "soot",
    "porcelain",
    "raku",
    "cobalt-night",
    "blue-and-white",
    "contrast",
    "monokai",
    "darcula",
    "dracula",
    "nord",
    "gruvbox",
    "solarized-light",
    "vice-sunset",
);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    light: Option<bool>,
    colors: BTreeMap<String, String>,
}

type Rgb = [u8; 3];

/// `#rrggbb` or `#rgb` (pure).
fn rgb(s: &str) -> Option<Rgb> {
    let h = s.trim().strip_prefix('#')?;
    let h: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_string(),
        _ => return None,
    };
    let v = u32::from_str_radix(&h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// `t` of the way from `base` to `c` (pure).
fn mix(c: Rgb, base: Rgb, t: f32) -> Rgb {
    let m = |i: usize| {
        (base[i] as f32 + (c[i] as f32 - base[i] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [m(0), m(1), m(2)]
}

/// Relative luminance (WCAG), 0 for black to 1 for white.
fn luminance(c: Rgb) -> f32 {
    let ch = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The smallest share of `fg` over `surface`, from `least` up, that reads at 4.5:1 on every colour
/// in `on`. 1.0 (plain `fg`) when none does.
fn quietest(fg: Rgb, surface: Rgb, least: f32, on: &[Rgb]) -> f32 {
    let mut t = least;
    while t < 1.0 && on.iter().any(|b| contrast(mix(fg, surface, t), *b) < 4.5) {
        t += 0.02;
    }
    t.min(1.0)
}

/// Every role filled in (pure): given colours are normalised to `#rrggbb`, missing ones mixed
/// from the required ones. Errors name a missing, unknown or malformed role.
pub fn complete(colors: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut have: BTreeMap<&str, Rgb> = BTreeMap::new();
    for (k, v) in colors {
        let role = ROLES
            .iter()
            .find(|r| **r == k)
            .ok_or_else(|| format!("unknown colour \"{k}\" (known: {})", ROLES.join(", ")))?;
        have.insert(
            role,
            rgb(v).ok_or_else(|| format!("colour \"{k}\" is \"{v}\"; use #rrggbb"))?,
        );
    }
    if let Some(r) = REQUIRED.iter().find(|r| !have.contains_key(*r)) {
        return Err(format!(
            "colour \"{r}\" is missing (required: {})",
            REQUIRED.join(", ")
        ));
    }
    let (surface, card, fg) = (have["surface"], have["card"], have["fg"]);
    let backgrounds: [(&str, Rgb); 3] = [
        ("sidebar", mix(card, surface, 0.5)),
        ("card-hi", mix(fg, card, 0.07)),
        ("line", mix(fg, card, 0.14)),
    ];
    for (k, v) in backgrounds {
        have.entry(k).or_insert(v);
    }
    // text as quiet as it can be while it still reads on every background; muted stays a step above
    let on = [surface, have["sidebar"], card, have["card-hi"]];
    let faint = quietest(fg, surface, 0.5, &on);
    let muted = quietest(fg, surface, (faint + 0.14).clamp(0.68, 1.0), &on);
    let derived: [(&str, Rgb); 10] = [
        ("muted", mix(fg, surface, muted)),
        ("faint", mix(fg, surface, faint)),
        ("accent-dim", mix(have["accent"], surface, 0.18)),
        ("warn", have["accent"]),
        ("warn-dim", mix(have["accent"], surface, 0.18)),
        ("ok-dim", mix(have["ok"], surface, 0.18)),
        ("danger-dim", mix(have["danger"], surface, 0.18)),
        ("info", have["accent"]),
        ("focus", have["accent"]),
        ("overlay", surface),
    ];
    for (k, v) in derived {
        have.entry(k).or_insert(v);
    }
    Ok(have
        .into_iter()
        .map(|(k, v)| (k.to_string(), hex(v)))
        .collect())
}

/// A theme id: lowercase letters, digits and dashes, 1..=40 characters (pure).
pub fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
}

/// Parses one theme file's text (pure).
pub fn parse(id: &str, text: &str) -> Result<ThemeInfo, String> {
    if !valid_id(id) {
        return Err(format!("the file name \"{id}\" must be lowercase letters, digits and dashes (it is the theme's id)"));
    }
    let f: ThemeFile =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let name = f.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("\"name\" must be 1 to 40 characters".into());
    }
    let colors = complete(&f.colors)?;
    let light = f
        .light
        .unwrap_or_else(|| luminance(rgb(&colors["surface"]).unwrap_or([0; 3])) > 0.4);
    Ok(ThemeInfo {
        id: id.to_string(),
        name: name.to_string(),
        description: f.description.trim().to_string(),
        author: f.author.trim().to_string(),
        light,
        colors,
        builtin: false,
        path: None,
        replaces_builtin: false,
    })
}

fn builtin_themes() -> Vec<ThemeInfo> {
    BUILTIN
        .iter()
        .filter_map(|(id, text)| {
            parse(id, text)
                .ok()
                .map(|t| ThemeInfo { builtin: true, ..t })
        })
        .collect()
}

/// Every theme: the built-ins (a user file with the same id in their place), then the user's
/// own by name; files that do not parse are listed as errors.
pub fn list(dir: &Path) -> ThemesState {
    let mut themes = builtin_themes();
    let mut errors = Vec::new();
    let mut own = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    for p in files {
        let id = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parsed = std::fs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|t| parse(&id, &t));
        match parsed {
            Ok(mut t) => {
                t.path = Some(p.to_string_lossy().into_owned());
                if let Some(slot) = themes.iter_mut().find(|b| b.id == t.id) {
                    t.replaces_builtin = true;
                    *slot = t;
                } else {
                    own.push(t);
                }
            }
            Err(error) => errors.push(ThemeError {
                file: p.to_string_lossy().into_owned(),
                error,
            }),
        }
    }
    own.sort_by_key(|t| t.name.to_lowercase());
    themes.extend(own);
    ThemesState {
        themes,
        errors,
        dir: dir.to_string_lossy().into_owned(),
    }
}

/// The theme `id`, else the default.
pub fn find(dir: &Path, id: &str) -> ThemeInfo {
    let mut all = list(dir).themes;
    let i = all
        .iter()
        .position(|t| t.id == id)
        .or_else(|| all.iter().position(|t| t.id == DEFAULT))
        .unwrap_or(0);
    all.swap_remove(i)
}

/// `(is_light, surface colour)` for the window's title bar and background.
pub fn look(dir: &Path, id: &str) -> (bool, (u8, u8, u8)) {
    let t = find(dir, id);
    let [r, g, b] = rgb(&t.colors["surface"]).unwrap_or([0x13, 0x11, 0x10]);
    (t.light, (r, g, b))
}

fn slug(s: &str) -> String {
    let s: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() {
        "theme".into()
    } else {
        s.chars().take(40).collect()
    }
}

fn free_id(dir: &Path, base: &str) -> String {
    let mut id = base.to_string();
    let mut n = 2;
    while dir.join(format!("{id}.json")).exists() || BUILTIN.iter().any(|b| b.0 == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Copies a theme file someone shared into the themes folder (checked first). The id comes
/// from its file name; an existing theme is never overwritten. Returns the new id.
pub fn import(dir: &Path, src: &Path) -> CmdResult<String> {
    let text = std::fs::read_to_string(src)
        .map_err(|e| CmdError::Io(format!("cannot read {}: {e}", src.display())))?;
    let base = slug(
        &src.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let id = free_id(dir, &base);
    parse(&id, &text).map_err(|e| {
        CmdError::invalid(format!("{} is not a Pilotlight theme: {e}", src.display()))
    })?;
    std::fs::create_dir_all(dir)?;
    crate::util::fs::write_atomic(&dir.join(format!("{id}.json")), text.as_bytes())?;
    Ok(id)
}

/// Writes a copy of theme `id` (every colour spelled out) into the themes folder, to edit or
/// share. Returns the new file's path.
pub fn copy(dir: &Path, id: &str) -> CmdResult<PathBuf> {
    let t = list(dir)
        .themes
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| CmdError::not_found(format!("no theme {id}")))?;
    let new = free_id(dir, &format!("{}-copy", t.id));
    // written by hand so the keys stay in reading order (name first, colours by role)
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    let name: String = format!("{} (copy)", t.name).chars().take(40).collect();
    let colors: Vec<String> = ROLES
        .iter()
        .map(|r| format!("    {}: {}", q(r), q(&t.colors[*r])))
        .collect();
    let text = format!(
        "{{\n  \"name\": {},\n  \"description\": {},\n  \"author\": {},\n  \"light\": {},\n  \"colors\": {{\n{}\n  }}\n}}\n",
        q(&name),
        q(&t.description),
        q(&t.author),
        t.light,
        colors.join(",\n")
    );
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{new}.json"));
    crate::util::fs::write_atomic(&path, text.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_parses_with_every_role() {
        let all = builtin_themes();
        assert_eq!(all.len(), BUILTIN.len(), "a built-in theme does not parse");
        for t in &all {
            assert_eq!(t.colors.len(), ROLES.len(), "{}", t.id);
        }
        assert!(all.iter().find(|t| t.id == "porcelain").unwrap().light);
        assert!(!all.iter().find(|t| t.id == "monokai").unwrap().light);
        assert_eq!(all[0].id, DEFAULT);
    }

    #[test]
    fn a_minimal_theme_gets_the_rest_mixed_in() {
        let t = parse("mini", r##"{"name":"Mini","colors":{"surface":"#000","card":"#111111","fg":"#ffffff","accent":"#ff8800","ok":"#00ff00","danger":"#FF0000"}}"##).unwrap();
        assert_eq!(t.colors["surface"], "#000000");
        assert_eq!(t.colors["danger"], "#ff0000");
        assert_eq!(t.colors["info"], "#ff8800");
        assert_eq!(t.colors["accent-dim"], "#2e1800");
        assert_eq!(t.colors["muted"], "#adadad");
        assert!(!t.light);
        assert!(parse("light", r##"{"name":"L","colors":{"surface":"#fafafa","card":"#ffffff","fg":"#111","accent":"#05a","ok":"#070","danger":"#a00"}}"##).unwrap().light);
    }

    #[test]
    fn bad_files_say_what_is_wrong() {
        let ok = r##""surface":"#000","card":"#111","fg":"#fff","accent":"#f80","ok":"#0f0","danger":"#f00""##;
        let e = |id: &str, j: &str| parse(id, j).unwrap_err();
        assert!(
            e("x", r##"{"name":"X","colors":{"surface":"#000"}}"##).contains("\"card\" is missing")
        );
        assert!(e(
            "x",
            &format!(r##"{{"name":"X","colors":{{{ok},"acent":"#fff"}}}}"##)
        )
        .contains("unknown colour \"acent\""));
        assert!(e(
            "x",
            &format!(r##"{{"name":"X","colors":{{{ok},"info":"blue"}}}}"##)
        )
        .contains("use #rrggbb"));
        assert!(e(
            "Bad Name",
            &format!(r##"{{"name":"X","colors":{{{ok}}}}}"##)
        )
        .contains("file name"));
        assert!(e("x", &format!(r##"{{"name":"","colors":{{{ok}}}}}"##)).contains("name"));
        assert!(e("x", &format!(r##"{{"name":"X","colour":{{{ok}}}}}"##)).contains("unknown field"));
    }

    #[test]
    fn user_files_add_and_replace_and_errors_are_listed() {
        let d = tempfile::tempdir().unwrap();
        let mini = r##"{"name":"Zed","colors":{"surface":"#000","card":"#111","fg":"#fff","accent":"#f80","ok":"#0f0","danger":"#f00"}}"##;
        std::fs::write(d.path().join("zed.json"), mini).unwrap();
        std::fs::write(d.path().join("soot.json"), mini.replace("Zed", "My soot")).unwrap();
        std::fs::write(d.path().join("broken.json"), "{").unwrap();
        let s = list(d.path());
        assert_eq!(s.themes.len(), BUILTIN.len() + 1);
        assert_eq!(s.themes[0].name, "My soot");
        assert!(s.themes[0].replaces_builtin && !s.themes[0].builtin);
        assert_eq!(s.themes.last().unwrap().id, "zed");
        assert_eq!(s.errors.len(), 1);
        assert_eq!(find(d.path(), "nope").id, "soot");
        assert_eq!(look(d.path(), "zed"), (false, (0, 0, 0)));

        // import refuses a non-theme, never overwrites, and copy spells every colour out
        let src = d.path().join("shared").join("My Theme.json");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, mini).unwrap();
        assert_eq!(import(d.path(), &src).unwrap(), "my-theme");
        assert_eq!(import(d.path(), &src).unwrap(), "my-theme-2");
        std::fs::write(&src, "{}").unwrap();
        assert!(import(d.path(), &src).is_err());
        let p = copy(d.path(), "monokai").unwrap();
        assert!(p.ends_with("monokai-copy.json"));
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .starts_with("{\n  \"name\": \"Monokai (copy)\",\n  \"description\""),
            "name first, for people editing it"
        );
        let back = parse("monokai-copy", &std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(back.colors, find(d.path(), "monokai").colors);
        assert_eq!(back.name, "Monokai (copy)");
    }
}

#[cfg(test)]
mod derived_contrast_tests {
    use super::*;

    /// Every built-in palette cut down to the required roles, light ones included: derived text must
    /// read on every background, and faint must stay quieter than muted.
    #[test]
    fn derived_text_reads_on_every_background() {
        for t in builtin_themes() {
            let given: BTreeMap<String, String> = REQUIRED
                .iter()
                .map(|r| ((*r).to_string(), t.colors[*r].clone()))
                .collect();
            let full = complete(&given).expect("required roles are given");
            let c = |role: &str| rgb(&full[role]).unwrap();
            for text in ["faint", "muted"] {
                for on in ["surface", "sidebar", "card", "card-hi"] {
                    let r = contrast(c(text), c(on));
                    assert!(r >= 4.5, "{}: {text} on {on} is {r:.2}:1", t.id);
                }
            }
            assert!(
                contrast(c("muted"), c("surface")) > contrast(c("faint"), c("surface")),
                "{}: muted and faint look the same",
                t.id
            );
        }
    }
}
