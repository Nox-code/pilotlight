//! `{placeholder}` expansion for manifest strings and config templates.
//!
//! Known names: `root version port hostname logs home php_root php_dir`.
//! An unknown name is an error; so is a known name that has no value in this context
//! (for example `{version}` for an unversioned service).

use std::collections::HashMap;

pub type Vars = HashMap<String, String>;

pub const KNOWN: &[&str] = &[
    "root", "version", "port", "hostname", "logs", "home", "php_root", "php_dir",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("unknown placeholder {{{0}}}")]
    Unknown(String),
    #[error("placeholder {{{0}}} cannot be resolved here")]
    Unresolved(String),
}

/// Replaces every `{name}` with its value. A `{` that does not start a `{identifier}` is kept
/// literally.
pub fn expand(tpl: &str, vars: &Vars) -> Result<String, TemplateError> {
    let mut out = String::with_capacity(tpl.len());
    let mut rest = tpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with('}') {
            let name = &after[..name_len];
            match vars.get(name) {
                Some(v) => out.push_str(v),
                None if KNOWN.contains(&name) => {
                    return Err(TemplateError::Unresolved(name.to_string()))
                }
                None => return Err(TemplateError::Unknown(name.to_string())),
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        let mut v = Vars::new();
        v.insert("root".into(), "C:/laragon".into());
        v.insert("port".into(), "3306".into());
        v
    }

    #[test]
    fn expands_known() {
        assert_eq!(
            expand("{root}/bin/x --port={port}", &vars()).unwrap(),
            "C:/laragon/bin/x --port=3306"
        );
        assert_eq!(
            expand("{root}{root}", &vars()).unwrap(),
            "C:/laragonC:/laragon"
        );
        assert_eq!(expand("plain", &vars()).unwrap(), "plain");
        assert_eq!(expand("", &vars()).unwrap(), "");
    }

    #[test]
    fn unknown_placeholder_is_error() {
        assert_eq!(
            expand("{nope}", &vars()),
            Err(TemplateError::Unknown("nope".into()))
        );
    }

    #[test]
    fn known_but_unset_is_error() {
        assert_eq!(
            expand("{root}/{version}", &vars()),
            Err(TemplateError::Unresolved("version".into()))
        );
    }

    #[test]
    fn stray_braces_are_literal() {
        assert_eq!(
            expand("a { b } {} {{root}", &vars()).unwrap(),
            "a { b } {} {C:/laragon"
        );
        assert_eq!(expand("tail {", &vars()).unwrap(), "tail {");
        assert_eq!(expand("{root", &vars()).unwrap(), "{root");
    }
}
