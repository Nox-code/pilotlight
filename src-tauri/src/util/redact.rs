//! Hides what looks like a secret in text that leaves Pilotlight for an AI agent. The same rules as
//! `redact` in `src/lib/aiCopy.ts`; both are tested against `src/lib/redact-cases.json`. Paths are
//! left alone here (the UI's version also takes the user name out): a local agent needs them.

use std::sync::LazyLock;

use regex::{Captures, Regex};

pub const HIDDEN: &str = "[hidden]";

const WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "secret",
    "token",
    "apikey",
    "appkey",
    "accesskey",
    "privatekey",
    "credential",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

static KEY_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?s)-----BEGIN ([A-Z ]*PRIVATE KEY)-----(?: \[hidden\]|.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z))",
    )
});
/// The rest of a key whose beginning is above the part of the log that was read.
static KEY_TAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r"\A(?:[A-Za-z0-9+/=]+\r?\n)*-----END [A-Z ]*PRIVATE KEY-----"));
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(PDO->__construct|PDO::connect|createPdoConnection|mysqli?(?:_connect|->__construct|->real_connect)|password_(?:hash|verify)|->(?:attempt|login|authenticate))\((.*)\)",
    )
});
static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r"'[^']*'"));
static DSN: LazyLock<Regex> = LazyLock::new(|| re(r"^'(?:mysql|pgsql|sqlite|sqlsrv):"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?i)\b((?:set-)?cookie|(?:proxy-)?authorization)(\\*["']?\s*(?:=>|=|:)\s*)([^>\s].*)"#)
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(bearer|basic)\s+[\w.~+/=-]{8,}"));
static URL_LOGIN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)([a-z][a-z0-9+.-]*://[^\s:/@]*):[^\s@/]+@"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)([\w-]*(?:password|passwd|passphrase|pwd|secret|token|api[_-]?key|app[_-]?key|access[_-]?key|private[_-]?key|credential)[\w-]*)",
        r#"(\\*["']?\]?\s*)(=>|=|:)(\s*)(\\*"[^"\n]*"|\\*'[^'\n]*'|[^\s"',;&)}\]]+)"#
    ))
});
static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?i)^\\*["']?(?:(?:yes|no|true|false|null|none|empty)\b|\[hidden(?:\]|$))"#)
});
static QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r#"^\\*["']"#));
static BY_SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"base64:[A-Za-z0-9+/]{40,}=*",
        r"|\beyJ[\w-]+\.[\w-]+\.[\w-]*",
        r#"|\$2[abxy]\$\d\d\$[./A-Za-z0-9]{53}|\$argon2\w*\$[^\s'",)]+"#,
        r"|\b(?:sk|pk|rk)[-_][\w-]{16,}|\bgh[pousr]_\w{20,}|\bgithub_pat_\w{20,}",
        r"|\bAKIA[0-9A-Z]{16}\b|\bxox[abprs]-[\w-]{10,}",
    ))
});

/// A name that says its value is a secret. `max_tokens` counts tokens, so it isn't one.
fn secret_name(name: &str) -> bool {
    let n = name
        .to_ascii_lowercase()
        .replace(['_', '-'], "")
        .replace("tokens", "");
    WORDS.iter().any(|w| n.contains(w))
}

/// `text` with passwords, tokens and keys replaced by [`HIDDEN`].
pub fn secrets(text: &str) -> String {
    let t = KEY_BLOCK.replace_all(text, |c: &Captures| {
        format!("-----BEGIN {}----- {HIDDEN}", &c[1])
    });
    let t = KEY_TAIL.replace(&t, HIDDEN);
    let t = CALL.replace_all(&t, |c: &Captures| {
        // the DSN says which server and database were tried; the login after it is what must go
        let args = QUOTED.replace_all(&c[2], |q: &Captures| {
            if DSN.is_match(&q[0]) {
                q[0].to_string()
            } else {
                format!("'{HIDDEN}'")
            }
        });
        format!("{}({args})", &c[1])
    });
    let t = HEADER.replace_all(&t, |c: &Captures| format!("{}{}{HIDDEN}", &c[1], &c[2]));
    let t = SCHEME.replace_all(&t, |c: &Captures| format!("{} {HIDDEN}", &c[1]));
    let t = URL_LOGIN.replace_all(&t, |c: &Captures| format!("{}:{HIDDEN}@", &c[1]));
    let t = NAMED.replace_all(&t, |c: &Captures| {
        let (sep, value) = (&c[3], &c[5]);
        // `Token::find()` and a lone `=>` are code, not a name with its value
        let code = (sep == ":" && value.starts_with(':')) || (sep == "=" && value.starts_with('>'));
        if code || PLAIN.is_match(value) || !secret_name(&c[1]) {
            return c[0].to_string();
        }
        let quote = QUOTE.find(value).map_or("", |m| m.as_str());
        format!("{}{}{sep}{}{quote}{HIDDEN}{quote}", &c[1], &c[2], &c[4])
    });
    BY_SHAPE.replace_all(&t, HIDDEN).into_owned()
}

/// [`secrets`] on every string inside `v`.
pub fn json(v: &mut serde_json::Value) {
    use serde_json::Value;
    match v {
        Value::String(s) => *s = secrets(s),
        Value::Array(a) => a.iter_mut().for_each(json),
        Value::Object(o) => o.values_mut().for_each(json),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Cases {
        hide: Vec<(String, String)>,
        keep: Vec<String>,
    }

    #[test]
    fn the_cases_shared_with_the_ui() {
        let c: Cases =
            serde_json::from_str(include_str!("../../../src/lib/redact-cases.json")).unwrap();
        assert!(c.hide.len() > 10 && c.keep.len() > 5);
        for (from, to) in &c.hide {
            assert_eq!(&secrets(from), to);
            assert_eq!(&secrets(to), to, "hiding twice changes nothing");
        }
        for line in &c.keep {
            assert_eq!(&secrets(line), line);
        }
    }

    #[test]
    fn a_key_cut_off_at_the_top_is_hidden_too() {
        let t = "MIIEabcd\nefgh==\n-----END RSA PRIVATE KEY-----\nnext";
        assert_eq!(secrets(t), "[hidden]\nnext");
    }

    #[test]
    fn json_hides_inside_values() {
        let mut v = serde_json::json!({ "a": ["DB_PASSWORD=x"], "n": 1 });
        json(&mut v);
        assert_eq!(
            v,
            serde_json::json!({ "a": ["DB_PASSWORD=[hidden]"], "n": 1 })
        );
    }
}
