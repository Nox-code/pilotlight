//! Byte-preserving INI get/set (CRLF and whitespace-only lines survive).
//!
//! `set` only touches the value of the matching line, or inserts one new line; every other
//! byte of the input is returned unchanged.

/// What a single physical line is, for our purposes.
enum Line<'a> {
    Section(&'a str),
    KeyValue { key: &'a str, eq_end: usize },
    Other,
}

fn classify(line: &str) -> Line<'_> {
    let t = line.trim();
    if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
        return Line::Section(t[1..t.len() - 1].trim());
    }
    if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
        return Line::Other;
    }
    match line.find('=') {
        Some(i) => Line::KeyValue {
            key: line[..i].trim(),
            eq_end: i + 1,
        },
        None => Line::Other,
    }
}

fn strip_eol(line: &str) -> (&str, &str) {
    let body_len = line.trim_end_matches(['\r', '\n']).len();
    line.split_at(body_len)
}

/// Value of `key` in `[section]`, trimmed. Section and key names are case-insensitive.
/// With duplicate keys the first one wins.
pub fn get(content: &str, section: &str, key: &str) -> Option<String> {
    let mut in_section = false;
    for line in content.split_inclusive('\n') {
        match classify(line) {
            Line::Section(name) => in_section = name.eq_ignore_ascii_case(section),
            Line::KeyValue { key: k, eq_end } if in_section && k.eq_ignore_ascii_case(key) => {
                let (body, _) = strip_eol(line);
                return Some(body[eq_end..].trim().to_string());
            }
            _ => {}
        }
    }
    None
}

/// Sets `key=value` in `[section]` and returns the new content.
/// - existing key: only the text after `=` on that line changes
/// - missing key: a new line goes after the section's last key (or its header)
/// - missing section: `[section]` and the key are appended
pub fn set(content: &str, section: &str, key: &str, value: &str) -> String {
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<&str> = content.split_inclusive('\n').collect();

    let mut in_section = false;
    let mut header_idx: Option<usize> = None;
    let mut last_key_idx: Option<usize> = None;
    let mut found_idx: Option<(usize, usize)> = None;

    for (i, line) in lines.iter().enumerate() {
        match classify(line) {
            Line::Section(name) => {
                // a repeated section of the same name is ignored: the first one wins
                if header_idx.is_none() && name.eq_ignore_ascii_case(section) {
                    header_idx = Some(i);
                    in_section = true;
                } else {
                    in_section = false;
                }
            }
            Line::KeyValue { key: k, eq_end } if in_section => {
                last_key_idx = Some(i);
                if found_idx.is_none() && k.eq_ignore_ascii_case(key) {
                    found_idx = Some((i, eq_end));
                }
            }
            _ => {}
        }
    }

    let mut out = String::with_capacity(content.len() + key.len() + value.len() + 8);

    if let Some((idx, eq_end)) = found_idx {
        for (i, line) in lines.iter().enumerate() {
            if i == idx {
                let (body, le) = strip_eol(line);
                out.push_str(&body[..eq_end]);
                out.push_str(value);
                out.push_str(le);
            } else {
                out.push_str(line);
            }
        }
        return out;
    }

    if let Some(h) = header_idx {
        let after = last_key_idx.unwrap_or(h);
        for (i, line) in lines.iter().enumerate() {
            out.push_str(line);
            if i == after {
                if line.ends_with('\n') {
                    out.push_str(&format!("{key}={value}{eol}"));
                } else {
                    // last line of the file had no terminator
                    out.push_str(&format!("{eol}{key}={value}"));
                }
            }
        }
        return out;
    }

    out.push_str(content);
    if !content.is_empty() && !content.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(&format!("[{section}]{eol}{key}={value}{eol}"));
    out
}

#[cfg(test)]
pub(crate) mod testdata {
    /// Verbatim copy of the real `C:\laragon\usr\laragon.ini` (CRLF, whitespace-only lines, 722 bytes).
    pub const LARAGON_INI: &str = concat!(
        "[preferences]\r\n",
        "RunAtStartup=0\r\n",
        "AutoVirtualHosts=-1\r\n",
        "RightClickMenu=-1\r\n",
        "Lang=English\r\n",
        "DataDir=C:\\laragon\\data\r\n",
        "FirstRun=0\r\n",
        "DocumentRootList=C:\\laragon\\www|\r\n",
        "\r\n",
        " \r\n",
        " \r\n",
        "[mongodb]\r\n",
        "Version=mongodb-win32-x64-ssl-3.4.2\r\n",
        "Use=-1\r\n",
        "\r\n",
        "[nodejs]\r\n",
        "Version=node-v18\r\n",
        "\r\n",
        "[mysql]\r\n",
        "Version=mysql-8.3.0-winx64\r\n",
        "Use=-1\r\n",
        "\r\n",
        "[memcached]\r\n",
        "Version=memcached-1.6.8-win64-mingw\r\n",
        "\r\n",
        "[php]\r\n",
        "Version=php-8.4.8-nts-Win32-vs17-x64\r\n",
        "QuickSettings=xdebug, max_execution_time, upload_max_filesize, post_max_size, memory_limit\r\n",
        "\r\n",
        "[apache]\r\n",
        "Version=httpd-2.4.54-win64-VS16\r\n",
        "Use=-1\r\n",
        "DocumentRoot=C:\\laragon\\www\r\n",
        "SSLEnabled=-1\r\n",
        "\r\n",
        "[nginx]\r\n",
        "Version=nginx-1.22.0\r\n",
        "Upstream=2\r\n",
        "\r\n",
        "[redis]\r\n",
        "Version=redis-x64-5.0.14.1\r\n",
        "[python]\r\n",
        "Version=python-3.10\r\n",
        "[postgresql]\r\n",
        "Use=-1\r\n",
    );
}

#[cfg(test)]
mod tests {
    use super::testdata::LARAGON_INI as INI;
    use super::*;

    #[test]
    fn get_is_case_insensitive() {
        assert_eq!(
            get(INI, "php", "Version").as_deref(),
            Some("php-8.4.8-nts-Win32-vs17-x64")
        );
        assert_eq!(
            get(INI, "PHP", "version").as_deref(),
            Some("php-8.4.8-nts-Win32-vs17-x64")
        );
        assert_eq!(
            get(INI, "apache", "Version").as_deref(),
            Some("httpd-2.4.54-win64-VS16")
        );
        assert_eq!(
            get(INI, "redis", "Version").as_deref(),
            Some("redis-x64-5.0.14.1")
        );
        assert_eq!(
            get(INI, "preferences", "DataDir").as_deref(),
            Some("C:\\laragon\\data")
        );
        assert_eq!(get(INI, "mysql", "Nope"), None);
        assert_eq!(get(INI, "mailpit", "Version"), None);
        // a key of another section must not leak
        assert_eq!(get(INI, "postgresql", "Version"), None);
    }

    #[test]
    fn fixture_has_real_size() {
        assert_eq!(INI.len(), 722);
    }

    #[test]
    fn set_existing_changes_only_that_line() {
        let out = set(INI, "php", "Version", "php-8.3.6-nts-Win32-vs16-x64");
        let expected = INI.replace(
            "Version=php-8.4.8-nts-Win32-vs17-x64",
            "Version=php-8.3.6-nts-Win32-vs16-x64",
        );
        assert_eq!(out, expected);
        assert_eq!(
            get(&out, "php", "version").as_deref(),
            Some("php-8.3.6-nts-Win32-vs16-x64")
        );
        assert!(out.contains(" \r\n \r\n[mongodb]"));
    }

    #[test]
    fn set_same_value_is_identity() {
        assert_eq!(set(INI, "mysql", "Version", "mysql-8.3.0-winx64"), INI);
    }

    #[test]
    fn set_missing_key_inserts_after_last_key_of_section() {
        let out = set(INI, "mysql", "Port", "3307");
        let expected = INI.replace(
            "Version=mysql-8.3.0-winx64\r\nUse=-1\r\n",
            "Version=mysql-8.3.0-winx64\r\nUse=-1\r\nPort=3307\r\n",
        );
        assert_eq!(out, expected);
        // section whose last line is the file's last line
        let out = set(INI, "postgresql", "Version", "pg-16");
        assert!(out.ends_with("[postgresql]\r\nUse=-1\r\nVersion=pg-16\r\n"));
        assert_eq!(&out[..INI.len()], INI);
    }

    #[test]
    fn set_missing_section_appends() {
        let out = set(INI, "mailpit", "Version", "v1");
        assert_eq!(out, format!("{INI}[mailpit]\r\nVersion=v1\r\n"));
    }

    #[test]
    fn set_handles_missing_trailing_newline_and_lf_files() {
        let out = set("[a]\nx=1", "a", "y", "2");
        assert_eq!(out, "[a]\nx=1\ny=2");
        let out = set("[a]\nx=1", "b", "y", "2");
        assert_eq!(out, "[a]\nx=1\n[b]\ny=2\n");
        let out = set("", "b", "y", "2");
        assert_eq!(out, "[b]\ny=2\n");
        let out = set("[a]\r\n[b]\r\nz=1\r\n", "a", "k", "v");
        assert_eq!(out, "[a]\r\nk=v\r\n[b]\r\nz=1\r\n");
    }

    #[test]
    fn set_keeps_key_prefix_spacing() {
        let out = set("[a]\r\nkey = old \r\n", "a", "KEY", "new");
        assert_eq!(out, "[a]\r\nkey =new\r\n");
    }
}
