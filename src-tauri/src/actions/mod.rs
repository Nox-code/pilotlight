//! Actions: named, chainable commands defined in TOML files in `PILOTLIGHT_HOME\actions` (portable:
//! copy the folder or one file to share them). Pilotlight ships built-in actions too; a user file with
//! the same id replaces one.
//!
//! An action has a scope (global, site, service), guards (`when`) that decide where it can run,
//! optional inputs, and steps. Each step's success is decided by Pilotlight, not by the command: the
//! exit code plus any `expect` checks (output contains / lacks, files exist, a URL answers, a
//! port listens). A failed step stops the chain unless it says `on_fail = "continue"`.
//!
//! The field names here are the TOML format, and the same (snake_case) shape goes to the UI.

pub mod guards;
pub mod run;
pub mod store;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Global,
    Site,
    Service,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum OnFail {
    #[default]
    Stop,
    Continue,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

// Every struct here takes `#[serde(default)]` as a whole; the fields that are left out when empty also
// say `default` themselves, which changes nothing (the defaults are derived) but lets ts-rs mark them
// optional in the generated TypeScript.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct ActionDef {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Heading it is listed under ("Laravel", "Database"...).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub scope: Scope,
    /// Service scope: the service it belongs to (empty = every service).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub service: String,
    /// Guards that must all pass for the action to be offered (see [`guards`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<String>,
    /// Asked before running (placeholders allowed).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub confirm: String,
    /// Shown as a button on the site row / service card, not only in lists.
    #[serde(default, skip_serializing_if = "is_default")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Input>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct Input {
    /// Used as `{input.<id>}`.
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// Hint shown in the empty box.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    /// Fixed values to pick from (a select instead of a text box).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// May be left empty.
    #[serde(default, skip_serializing_if = "is_default")]
    pub optional: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// A command line, run by cmd.exe with the stack (and site PHP) first on PATH.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run: String,
    /// Or a PowerShell script from the scripts folder (name without .ps1).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    /// Or a service action: "start mysql", "stop apache", "restart redis".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub service: String,
    /// Or a URL or folder to open.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open: String,
    /// Working folder (default: the site folder, else the stack root).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// Guards checked just before this step; when one fails the step is skipped (not failed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only_if: Vec<String>,
    /// Seconds (0 = 5 minutes).
    #[serde(default, skip_serializing_if = "is_default")]
    pub timeout: u64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub on_fail: OnFail,
    #[serde(default, skip_serializing_if = "is_default")]
    pub expect: Expect,
}

/// How Pilotlight decides whether a step worked. With nothing set: exit code 0.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct Expect {
    /// Exit codes that count as success (empty = just 0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exit: Vec<i32>,
    /// Ignore the exit code entirely.
    #[serde(default, skip_serializing_if = "is_default")]
    pub any_exit: bool,
    /// Every one of these must appear in the output (case-insensitive).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_has: Vec<String>,
    /// None of these may appear in the output (case-insensitive).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_lacks: Vec<String>,
    /// Paths (relative to the step's folder, placeholders allowed) that must exist afterwards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Must answer with a 2xx/3xx status afterwards (retried for `wait` seconds).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Must accept connections on 127.0.0.1 afterwards (retried for `wait` seconds).
    #[serde(default, skip_serializing_if = "is_default")]
    pub port: u16,
    /// Seconds to keep retrying the url/port checks (0 = 10).
    #[serde(default, skip_serializing_if = "is_default")]
    pub wait: u64,
}

impl Step {
    /// "run", "script", "service", "open", or "check" when it only has `expect` checks
    /// (wait for a URL or port, confirm files exist).
    pub fn kind(&self) -> &'static str {
        if !self.script.is_empty() {
            "script"
        } else if !self.service.is_empty() {
            "service"
        } else if !self.open.is_empty() {
            "open"
        } else if !self.run.is_empty() {
            "run"
        } else {
            "check"
        }
    }

    /// A short title for progress lists.
    pub fn title(&self) -> String {
        if !self.label.is_empty() {
            return self.label.clone();
        }
        match self.kind() {
            "script" => format!("Script {}", self.script),
            "service" => capitalise(&self.service),
            "open" => format!("Open {}", self.open),
            "check" if !self.expect.url.is_empty() => format!("Check {} answers", self.expect.url),
            "check" if self.expect.port != 0 => {
                format!("Check port {} is listening", self.expect.port)
            }
            "check" => "Check files exist".into(),
            _ => self.run.clone(),
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Ids are file names: lowercase letters, digits and hyphens (pure).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

/// A file-name id from a label: "Fresh DB + seed" -> "fresh-db-seed" (pure).
pub fn id_from_label(label: &str) -> String {
    let mut out = String::new();
    for c in label.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.truncate(64);
    out.trim_end_matches('-').to_string()
}

/// Service step verbs.
pub const SERVICE_VERBS: &[&str] = &["start", "stop", "restart"];

/// Checks a definition; every problem, with where it is.
pub fn validate(def: &ActionDef) -> Vec<String> {
    let mut errs = Vec::new();
    if def.label.trim().is_empty() {
        errs.push("the action needs a label".into());
    }
    if def.steps.is_empty() {
        errs.push("the action needs at least one step".into());
    }
    if def.scope != Scope::Service && !def.service.is_empty() {
        errs.push("`service` only applies to service-scoped actions".into());
    }
    for g in &def.when {
        if let Err(e) = guards::parse(g) {
            errs.push(format!("when: {e}"));
        }
    }
    let mut ids = Vec::new();
    for (i, input) in def.inputs.iter().enumerate() {
        let at = format!("input {}", i + 1);
        if !valid_id(&input.id.replace('_', "-")) {
            errs.push(format!(
                "{at}: the id must be lowercase letters, digits, - or _"
            ));
        }
        if ids.contains(&&input.id) {
            errs.push(format!("{at}: the id {} is used twice", input.id));
        }
        ids.push(&input.id);
        if input.label.trim().is_empty() {
            errs.push(format!("{at}: it needs a label"));
        }
        if let Some(bad) = input.choices.iter().find(|c| check_input(c).is_err()) {
            errs.push(format!(
                "{at}: the choice {bad:?} has characters cmd.exe treats specially"
            ));
        }
    }
    let input_ids: Vec<&str> = def.inputs.iter().map(|i| i.id.as_str()).collect();
    for (i, step) in def.steps.iter().enumerate() {
        let at = format!("step {}", i + 1);
        let set = [&step.run, &step.script, &step.service, &step.open]
            .iter()
            .filter(|s| !s.trim().is_empty())
            .count();
        let checks_only = step.expect.port != 0
            || !step.expect.url.trim().is_empty()
            || !step.expect.files.is_empty();
        if set > 1 || (set == 0 && !checks_only) {
            errs.push(format!(
                "{at}: set exactly one of run, script, service or open (or only checks)"
            ));
        }
        if !step.service.is_empty() {
            let mut w = step.service.split_whitespace();
            let ok = matches!((w.next(), w.next(), w.next()), (Some(v), Some(_), None) if SERVICE_VERBS.contains(&v));
            if !ok {
                errs.push(format!(
                    "{at}: service must look like \"start mysql\" (start, stop or restart)"
                ));
            }
        }
        if !step.script.is_empty() && !valid_script_name(&step.script) {
            errs.push(format!(
                "{at}: script must be a file name from the scripts folder, without .ps1"
            ));
        }
        for g in &step.only_if {
            if let Err(e) = guards::parse(g) {
                errs.push(format!("{at}: only_if: {e}"));
            }
        }
        for text in [&step.run, &step.open, &step.cwd, &step.expect.url]
            .into_iter()
            .chain(step.expect.files.iter())
        {
            if let Err(e) = check_placeholders(text, &input_ids, def.scope) {
                errs.push(format!("{at}: {e}"));
            }
        }
        let u = step.expect.url.trim();
        if !u.is_empty()
            && !(u.starts_with("http://") || u.starts_with("https://") || u.starts_with('{'))
        {
            errs.push(format!(
                "{at}: expect.url must start with http:// or https://"
            ));
        }
    }
    if let Err(e) = check_placeholders(&def.confirm, &input_ids, def.scope) {
        errs.push(format!("confirm: {e}"));
    }
    errs
}

fn valid_script_name(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\\', '/', ':', '.']) && !s.contains("..")
}

/// Placeholders every scope has.
pub const GLOBAL_VARS: &[&str] = &[
    "root",
    "home",
    "php",
    "php.dir",
    "php.version",
    "date",
    "time",
];
pub const SITE_VARS: &[&str] = &[
    "site.name",
    "site.domain",
    "site.path",
    "site.url",
    "site.public",
];
pub const SERVICE_VARS: &[&str] = &["service.name", "service.port", "service.bin", "service.dir"];

/// `{name}` placeholders in `text`, in order (pure). `{{` is a literal brace.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        if rest[i..].starts_with("{{") {
            rest = &rest[i + 2..];
            continue;
        }
        match rest[i + 1..].find('}') {
            Some(j) => {
                out.push(rest[i + 1..i + 1 + j].to_string());
                rest = &rest[i + 2 + j..];
            }
            None => break,
        }
    }
    out
}

fn check_placeholders(text: &str, inputs: &[&str], scope: Scope) -> Result<(), String> {
    for p in placeholders(text) {
        let known = GLOBAL_VARS.contains(&p.as_str())
            || (scope == Scope::Site && SITE_VARS.contains(&p.as_str()))
            || (scope == Scope::Service && SERVICE_VARS.contains(&p.as_str()))
            || p.strip_prefix("input.")
                .is_some_and(|id| inputs.contains(&id));
        if !known {
            return Err(format!("unknown placeholder {{{p}}}"));
        }
    }
    Ok(())
}

/// Replaces placeholders with `lookup` (pure). Unknown ones are left as typed; `{{` -> `{`.
pub fn expand(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        if rest[i..].starts_with("{{") {
            out.push('{');
            rest = &rest[i + 2..];
            continue;
        }
        match rest[i + 1..].find('}') {
            Some(j) => {
                let name = &rest[i + 1..i + 1 + j];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[i..i + 2 + j]),
                }
                rest = &rest[i + 2 + j..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// A typed input value is pasted into a cmd.exe line, so characters cmd treats specially are
/// refused (pure).
pub fn check_input(v: &str) -> Result<(), String> {
    match v.chars().find(|c| "\"&|<>^%!\r\n`".contains(*c)) {
        Some(c) => Err(format!("{c:?} is not allowed in a value")),
        None => Ok(()),
    }
}

/// TOML text of a definition.
pub fn to_toml(def: &ActionDef) -> Result<String, String> {
    toml::to_string(def).map_err(|e| e.to_string())
}

/// A definition from TOML text (no validation beyond the shape).
pub fn from_toml(text: &str) -> Result<ActionDef, String> {
    toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
label = "Fresh database"
group = "Laravel"
scope = "site"
when = ["laravel"]
confirm = "Wipe {site.domain}?"

[[inputs]]
id = "seeder"
label = "Seeder"
optional = true

[[steps]]
service = "start mysql"
only_if = ["env:DB_CONNECTION=mysql"]
expect = { port = 3306 }

[[steps]]
run = "php artisan migrate:fresh --seed --force"
expect = { output_lacks = ["SQLSTATE"] }
"#;

    #[test]
    fn parses_validates_and_round_trips() {
        let def = from_toml(SAMPLE).unwrap();
        assert_eq!(def.scope, Scope::Site);
        assert_eq!(def.steps.len(), 2);
        assert_eq!(def.steps[0].kind(), "service");
        assert_eq!(def.steps[0].expect.port, 3306);
        assert!(validate(&def).is_empty(), "{:?}", validate(&def));
        let text = to_toml(&def).unwrap();
        assert!(
            !text.contains("timeout") && !text.contains("any_exit"),
            "defaults are left out:\n{text}"
        );
        assert_eq!(from_toml(&text).unwrap(), def);
    }

    #[test]
    fn rejects_unknown_fields_and_bad_steps() {
        assert!(from_toml("label = \"x\"\nnope = 1\n[[steps]]\nrun = \"a\"").is_err());
        let mut def = from_toml(SAMPLE).unwrap();
        def.steps[1].script = "x".into();
        def.steps.push(Step {
            service: "launch mysql".into(),
            ..Default::default()
        });
        def.steps.push(Step {
            run: "echo {site.nope} {input.missing}".into(),
            ..Default::default()
        });
        def.scope = Scope::Global;
        let errs = validate(&def).join("\n");
        assert!(errs.contains("step 2: set exactly one"), "{errs}");
        assert!(errs.contains("step 3: service must"), "{errs}");
        assert!(errs.contains("unknown placeholder {site.nope}"), "{errs}");
        assert!(
            errs.contains("confirm: unknown placeholder {site.domain}"),
            "site vars need site scope: {errs}"
        );
    }

    #[test]
    fn placeholder_expansion() {
        let look = |n: &str| match n {
            "site.path" => Some("C:\\www\\a".to_string()),
            "input.x" => Some("Post".to_string()),
            _ => None,
        };
        assert_eq!(
            expand(
                "cd \"{site.path}\" && make {input.x} {other} {{literal}",
                &look
            ),
            "cd \"C:\\www\\a\" && make Post {other} {literal}"
        );
        assert_eq!(placeholders("a {b} {{c} {d.e}"), ["b", "d.e"]);
        assert_eq!(expand("open {", &look), "open {");
    }

    #[test]
    fn input_values_cannot_break_out_of_the_command() {
        assert!(check_input("Blog Post").is_ok());
        assert!(check_input("x & del *").is_err());
        assert!(check_input("a\"b").is_err());
        assert!(check_input("%PATH%").is_err());
    }

    #[test]
    fn ids() {
        assert_eq!(id_from_label("Fresh DB + seed!"), "fresh-db-seed");
        assert!(valid_id("fresh-db") && !valid_id("Fresh") && !valid_id("-a") && !valid_id(""));
    }
}
