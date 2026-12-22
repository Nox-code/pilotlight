//! Checks the frontend's `invoke('command', { args })` calls against the commands Rust registers, so
//! a renamed command or parameter fails `cargo test` instead of a click. It reads `src/` (api.ts and
//! anything else) and the e2e scripts, and checks that:
//! - every invoked name is in `generate_handler!`;
//! - every argument key is a parameter of that command (camelCase, as Tauri expects);
//! - no parameter that isn't an `Option` is left out;
//! - every registered command is invoked somewhere.
//!
//! Text-based on purpose (no new dependency): a call whose arguments are a variable or use `...`
//! has its name checked but not its keys.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Parameters Tauri fills in itself: never sent from JavaScript.
const INJECTED: &[&str] = &[
    "AppHandle",
    "tauri::AppHandle",
    "State<",
    "tauri::State<",
    "Window",
    "tauri::Window",
    "WebviewWindow",
    "tauri::WebviewWindow",
    "Webview",
    "tauri::Webview",
];

#[derive(Debug, PartialEq)]
struct Param {
    key: String,
    optional: bool,
}

#[derive(Debug, PartialEq)]
struct Call {
    name: String,
    /// `None` when the arguments aren't an object literal we can read.
    keys: Option<Vec<String>>,
    line: usize,
}

/// The command names inside `generate_handler![...]`.
fn registered(lib_rs: &str) -> BTreeSet<String> {
    let start = lib_rs
        .find("generate_handler![")
        .expect("lib.rs has no generate_handler!");
    let body = &lib_rs[start + "generate_handler![".len()..];
    let body = &body[..body.find(']').expect("generate_handler! is not closed")];
    body.lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit("::").next().unwrap_or(s).to_string())
        .collect()
}

fn camel(snake: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in snake.trim_start_matches('_').chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Splits `text` at commas that aren't inside brackets or quotes.
fn split_top(text: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut from, mut quote) = (Vec::new(), 0i32, 0, None);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(_) if c == b'\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                b'\'' | b'"' | b'`' => quote = Some(c),
                b'(' | b'[' | b'{' | b'<' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                // `>` closes a generic, but not `=>` or `->`
                b'>' if i > 0 && !matches!(bytes[i - 1], b'=' | b'-') => depth -= 1,
                b',' if depth == 0 => {
                    parts.push(&text[from..i]);
                    from = i + 1;
                }
                _ => {}
            },
        }
        i += 1;
    }
    parts.push(&text[from..]);
    parts
}

/// The text from the bracket at `open` to its match (exclusive), and the index after the match.
fn balanced(text: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let (o, c) = (
        bytes[open],
        match bytes[open] {
            b'(' => b')',
            b'{' => b'}',
            b'<' => b'>',
            _ => return None,
        },
    );
    let (mut depth, mut quote) = (0i32, None);
    let mut i = open;
    while i < bytes.len() {
        let ch = bytes[i];
        match quote {
            Some(_) if ch == b'\\' => i += 1,
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == b'\'' || ch == b'"' || ch == b'`' => quote = Some(ch),
            None if ch == o => depth += 1,
            None if ch == c && !(c == b'>' && i > 0 && bytes[i - 1] == b'=') => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..i], i + 1));
                }
            }
            None => {}
        }
        i += 1;
    }
    None
}

/// Every `#[tauri::command]` fn in `text`: name -> the parameters JavaScript sends.
fn commands_in(text: &str) -> Vec<(String, Vec<Param>)> {
    // lifetimes (`State<'_, AppState>`) are not quotes; offsets stay the same
    let text = &text.replace('\'', " ");
    let mut out = Vec::new();
    for (at, _) in text.match_indices("#[tauri::command") {
        // only the attribute itself, at the start of a line (not a mention in a comment or string)
        let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        if !text[line_start..at].trim().is_empty() {
            continue;
        }
        let attr_end = at + text[at..].find(']').expect("unclosed attribute") + 1;
        assert_eq!(
            &text[at..attr_end],
            "#[tauri::command]",
            "api_check only knows plain #[tauri::command]; teach it {}",
            &text[at..attr_end]
        );
        let rest = &text[attr_end..];
        let fn_at = attr_end + rest.find("fn ").expect("#[tauri::command] without fn") + 3;
        let open = fn_at + text[fn_at..].find('(').expect("fn without (");
        let name = text[fn_at..open].trim().to_string();
        let (params, _) = balanced(text, open).expect("unbalanced parameters");
        let params = split_top(params)
            .into_iter()
            .filter_map(|p| {
                let (n, ty) = p.trim().split_once(':')?;
                let ty = ty.trim();
                if INJECTED.iter().any(|i| ty == *i || ty.starts_with(i)) {
                    return None;
                }
                Some(Param {
                    key: camel(n.trim().trim_start_matches("mut ")),
                    optional: ty.starts_with("Option<"),
                })
            })
            .collect();
        out.push((name, params));
    }
    out
}

/// Every `invoke('name', ...)` / `invoke<T>("name", { ... })` in `text`.
fn calls_in(text: &str) -> Vec<Call> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for (at, _) in text.match_indices("invoke") {
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
            continue;
        }
        let mut i = at + "invoke".len();
        if bytes.get(i) == Some(&b'<') {
            let Some((_, after)) = balanced(text, i) else {
                continue;
            };
            i = after;
        }
        if bytes.get(i) != Some(&b'(') {
            continue;
        }
        let Some((args, _)) = balanced(text, i) else {
            continue;
        };
        let parts = split_top(args);
        let first = parts[0].trim();
        let Some(q) = first.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
            continue; // the name is a variable
        };
        let name = first.trim_matches(q).to_string();
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let keys = match parts.get(1).map(|s| s.trim()) {
            None | Some("") => Some(Vec::new()),
            Some(obj) if obj.starts_with('{') => {
                balanced(obj, 0).and_then(|(inner, end)| {
                    if end != obj.len() {
                        return None; // `{...} as X` or similar
                    }
                    let mut keys = Vec::new();
                    for entry in split_top(inner).into_iter().map(str::trim) {
                        if entry.is_empty() {
                            continue;
                        }
                        if entry.starts_with("...") {
                            return None;
                        }
                        let key = entry.split(':').next().unwrap_or(entry).trim();
                        keys.push(key.trim_matches(|c| c == '\'' || c == '"').to_string());
                    }
                    Some(keys)
                })
            }
            Some(_) => None,
        };
        let line = text[..at].matches('\n').count() + 1;
        out.push(Call { name, keys, line });
    }
    out
}

fn files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !matches!(name.as_str(), "node_modules" | "out" | "bindings") {
                files(&p, exts, out);
            }
        } else if exts.iter().any(|x| name.ends_with(x)) {
            out.push(p);
        }
    }
}

/// What's wrong, one line per problem (pure).
fn problems(
    registered: &BTreeSet<String>,
    commands: &BTreeMap<String, Vec<Param>>,
    calls: &[(String, Call)],
) -> Vec<String> {
    let mut out = Vec::new();
    for name in registered {
        if !commands.contains_key(name) {
            out.push(format!(
                "{name} is registered but no #[tauri::command] fn has that name"
            ));
        }
        if !calls.iter().any(|(_, c)| &c.name == name) {
            out.push(format!("{name} is registered but nothing invokes it"));
        }
    }
    for (file, c) in calls {
        let at = format!("{file}:{}: invoke('{}')", c.line, c.name);
        if !registered.contains(&c.name) {
            out.push(format!("{at}: no such command"));
            continue;
        }
        let (Some(keys), Some(params)) = (&c.keys, commands.get(&c.name)) else {
            continue;
        };
        for k in keys {
            if !params.iter().any(|p| &p.key == k) {
                let known: Vec<&str> = params.iter().map(|p| p.key.as_str()).collect();
                out.push(format!("{at}: unknown argument `{k}` (it takes {known:?})"));
            }
        }
        for p in params.iter().filter(|p| !p.optional) {
            if !keys.contains(&p.key) {
                out.push(format!("{at}: missing argument `{}`", p.key));
            }
        }
    }
    out
}

#[test]
fn every_invoke_matches_a_registered_command_and_its_arguments() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = crate_dir.parent().expect("src-tauri has a parent");
    let read =
        |p: &Path| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));

    let registered = registered(&read(&crate_dir.join("src").join("lib.rs")));
    let mut rs = Vec::new();
    files(&crate_dir.join("src"), &[".rs"], &mut rs);
    let mut commands = BTreeMap::new();
    for p in rs.iter().filter(|p| !p.ends_with("api_check.rs")) {
        for (name, params) in commands_in(&read(p)) {
            commands.insert(name, params);
        }
    }

    let mut js = Vec::new();
    files(&repo.join("src"), &[".ts", ".svelte"], &mut js);
    files(&repo.join("e2e"), &[".mjs"], &mut js);
    let calls: Vec<(String, Call)> = js
        .iter()
        .flat_map(|p| {
            let rel = p.strip_prefix(repo).unwrap_or(p).display().to_string();
            calls_in(&read(p))
                .into_iter()
                .map(move |c| (rel.clone(), c))
        })
        .collect();
    assert!(
        registered.len() > 100 && calls.len() > 100,
        "the scan found too little"
    );

    let found = problems(&registered, &commands, &calls);
    assert!(
        found.is_empty(),
        "frontend and commands disagree:\n{}",
        found.join("\n")
    );
}

#[test]
fn reads_calls_and_signatures() {
    let js = "x: (a: string) => invoke<Record<string, X[]>>('drop_db', { engine, name: n, opts: { a, b } }),\n\
              y: () => invoke('list'),\n  k.invoke(\"start\", args);\n  // event / invoke result\n\
              z: () => invoke<T>('spread', { ...rest }),";
    let calls = calls_in(js);
    let names: Vec<_> = calls
        .iter()
        .map(|c| (c.name.as_str(), c.keys.clone(), c.line))
        .collect();
    assert_eq!(
        names,
        [
            (
                "drop_db",
                Some(vec!["engine".into(), "name".into(), "opts".into()]),
                1
            ),
            ("list", Some(vec![]), 2),
            ("start", None, 3),
            ("spread", None, 5),
        ]
    );

    let rs = "#[tauri::command]\npub async fn drop_db(\n    app: AppHandle,\n    engine: DbEngine,\n    \
              backup_first: Option<bool>,\n    pairs: Vec<(String, u32)>,\n) -> CmdResult<()> {}\n\
              #[tauri::command]\npub fn ping(state: tauri::State<'_, AppState>) {}";
    let cmds = commands_in(rs);
    assert_eq!(cmds[0].0, "drop_db");
    assert_eq!(
        cmds[0].1,
        [
            Param {
                key: "engine".into(),
                optional: false
            },
            Param {
                key: "backupFirst".into(),
                optional: true
            },
            Param {
                key: "pairs".into(),
                optional: false
            },
        ]
    );
    assert_eq!(cmds[1], ("ping".into(), vec![]));

    let reg = registered("x.invoke_handler(tauri::generate_handler![\n  commands::drop_db, // note\n  commands::ping,\n])");
    assert_eq!(reg.into_iter().collect::<Vec<_>>(), ["drop_db", "ping"]);
}

#[test]
fn reports_unknown_names_keys_and_missing_arguments() {
    let registered: BTreeSet<String> = ["a".into(), "b".into()].into();
    let commands: BTreeMap<String, Vec<Param>> = [
        (
            "a".into(),
            vec![Param {
                key: "siteName".into(),
                optional: false,
            }],
        ),
        (
            "b".into(),
            vec![Param {
                key: "x".into(),
                optional: true,
            }],
        ),
    ]
    .into();
    let call = |name: &str, keys: &[&str]| {
        (
            "api.ts".to_string(),
            Call {
                name: name.into(),
                keys: Some(keys.iter().map(|k| k.to_string()).collect()),
                line: 7,
            },
        )
    };
    let found = problems(
        &registered,
        &commands,
        &[call("a", &["site_name"]), call("b", &[]), call("gone", &[])],
    );
    assert_eq!(
        found,
        [
            "api.ts:7: invoke('a'): unknown argument `site_name` (it takes [\"siteName\"])",
            "api.ts:7: invoke('a'): missing argument `siteName`",
            "api.ts:7: invoke('gone'): no such command",
        ]
    );
}
