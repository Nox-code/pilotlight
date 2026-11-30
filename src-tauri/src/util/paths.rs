//! Windows path normalisation and comparison (pure, case-insensitive, slash-agnostic).

/// Trim, strip surrounding quotes, `/` to `\`, collapse repeated separators, strip the
/// trailing `\`, lowercase.
pub fn norm(p: &str) -> String {
    let t = p.trim().trim_matches('"').trim();
    let mut out = String::with_capacity(t.len());
    let mut prev_sep = false;
    for (i, c) in t.chars().enumerate() {
        let c = if c == '/' { '\\' } else { c };
        if c == '\\' {
            // keep a leading `\\` (UNC), collapse the rest
            if prev_sep && i > 1 {
                continue;
            }
            prev_sep = true;
        } else {
            prev_sep = false;
        }
        out.extend(c.to_lowercase());
    }
    while out.ends_with('\\') {
        out.pop();
    }
    out
}

/// True if `path` is strictly beneath `dir` (component boundary, so `bin\mysql-old` is not
/// under `bin\mysql`). The directory itself is NOT under itself; see [`is_under_or_same`].
pub fn is_under(path: &str, dir: &str) -> bool {
    let p = norm(path);
    let d = norm(dir);
    if d.is_empty() || p.len() <= d.len() {
        return false;
    }
    p.starts_with(&d) && p.as_bytes()[d.len()] == b'\\'
}

pub fn is_under_or_same(path: &str, dir: &str) -> bool {
    same_path(path, dir) || is_under(path, dir)
}

pub fn same_path(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_handles_quotes_slashes_case_and_trailing() {
        assert_eq!(norm("  \"C:/Laragon/Bin/PHP/\"  "), "c:\\laragon\\bin\\php");
        assert_eq!(norm("C:\\a\\\\b\\"), "c:\\a\\b");
        assert_eq!(norm(""), "");
        assert_eq!(norm("\\\\server\\share\\x"), "\\\\server\\share\\x");
    }

    #[test]
    fn is_under_respects_component_boundary() {
        let dir = "C:\\laragon\\bin\\mysql";
        assert!(is_under(
            "C:\\laragon\\bin\\mysql\\mysql-8.3.0\\bin\\mysqld.exe",
            dir
        ));
        assert!(is_under("c:/LARAGON/bin/MySQL/x", dir));
        assert!(!is_under("C:\\laragon\\bin\\mysql-old\\x.exe", dir));
        assert!(!is_under("C:\\laragon\\bin\\mysql", dir));
        assert!(!is_under("C:\\laragon\\bin", dir));
        assert!(!is_under("C:\\x", ""));
    }

    #[test]
    fn same_path_ignores_case_and_slashes() {
        assert!(same_path("C:\\Laragon\\bin\\", "c:/laragon/BIN"));
        assert!(!same_path("C:\\a", "C:\\b"));
        assert!(!same_path("", ""));
        assert!(is_under_or_same("C:\\a\\b", "c:/a"));
        assert!(is_under_or_same("C:\\a", "c:/a/"));
    }
}
