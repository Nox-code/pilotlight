//! Editing a new site's `.env`.

/// A value for a .env line: bare when that is safe, else single-quoted (literal in phpdotenv),
/// else double-quoted with `\` and `"` escaped. Pure.
pub fn env_quote(v: &str) -> String {
    if v.chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-.@+:/,".contains(c))
    {
        return v.to_string();
    }
    if !v.contains('\'') {
        return format!("'{v}'");
    }
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Sets `key=value` in .env text, replacing a commented-out `# key=...` line when there is no
/// live one (Laravel's .env.example ships the MySQL settings commented out). Pure.
pub fn set_env_uncomment(text: &str, key: &str, value: &str) -> String {
    let live = text.lines().any(|l| {
        let t = l.trim_start();
        !t.starts_with('#') && t.split_once('=').is_some_and(|(k, _)| k.trim() == key)
    });
    if live {
        return crate::ops::artisan::set_env_value(text, key, value);
    }
    let mut done = false;
    let out: String = text
        .split_inclusive('\n')
        .map(|l| {
            let body = l.trim_start().strip_prefix('#').map(str::trim_start);
            if !done
                && body
                    .and_then(|b| b.split_once('='))
                    .is_some_and(|(k, _)| k.trim() == key)
            {
                done = true;
                let ending = if l.ends_with("\r\n") {
                    "\r\n"
                } else if l.ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                format!("{key}={value}{ending}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if done {
        out
    } else {
        crate::ops::artisan::set_env_value(text, key, value)
    }
}
