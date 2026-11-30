//! Laragon's `etc\apache2\fcgid.conf`: a specialization of the generic hook rewrite.

use std::path::{Path, PathBuf};

use crate::error::CmdError;
use crate::php::hooks::{self, Rewritten};

/// `{root}\etc\apache2\fcgid.conf`.
pub fn fcgid_path(root: &Path) -> PathBuf {
    root.join("etc").join("apache2").join("fcgid.conf")
}

fn php_root(root: &str) -> String {
    format!("{}/bin/php", root.trim_end_matches(['/', '\\']))
}

/// Replaces the PHP folder after `{root}/bin/php/` (both slash forms, any case).
pub fn rewrite(content: &str, root: &str, folder: &str) -> Result<Rewritten, CmdError> {
    hooks::rewrite(content, &php_root(root), folder)
}

/// The PHP folder fcgid.conf currently points at.
pub fn current(content: &str, root: &str) -> Option<String> {
    hooks::current(content, &php_root(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real `C:\laragon\etc\apache2\fcgid.conf` (CRLF as Laragon documents it).
    fn fixture() -> String {
        r#"LoadModule fcgid_module "C:/laragon/etc/apache2/modules/mod_fcgid-2.3.10-win64-VS16.so"

<IfModule fcgid_module>
FcgidInitialEnv PATH "C:/laragon/bin/php/php-8.4.8-nts-Win32-vs17-x64;C:/Windows/system32;C:/Windows;C:/Windows/System32/Wbem;"
FcgidInitialEnv SystemRoot "C:/Windows"
FcgidInitialEnv SystemDrive "C:"
FcgidInitialEnv TEMP "C:/Windows/Temp"
FcgidInitialEnv TMP "C:/Windows/Temp"
FcgidInitialEnv windir "C:/Windows"

# 10 hrs: in case you have long running scripts, increase FcgidIOTimeout
FcgidIOTimeout 36000
FcgidConnectTimeout 16
FcgidMaxRequestsPerProcess 0
FcgidMaxProcesses 50
FcgidMaxRequestLen 81310720
# Location php.ini:
FcgidInitialEnv PHPRC "C:/laragon/bin/php/php-8.4.8-nts-Win32-vs17-x64"
FcgidInitialEnv PHP_FCGI_MAX_REQUESTS 0

<Files ~ "\.php$>"
AddHandler fcgid-script .php
Options +ExecCGI
FcgidWrapper "C:/laragon/bin/php/php-8.4.8-nts-Win32-vs17-x64/php-cgi.exe" .php
</Files>
</IfModule>
"#
        .replace('\n', "\r\n")
    }

    #[test]
    fn replaces_all_three_and_only_those() {
        let src = fixture();
        let r = rewrite(&src, "C:\\laragon", "php-8.3.6-nts-Win32-vs16-x64").unwrap();
        assert_eq!(r.replaced, 3);
        assert_eq!(
            r.content.matches("\r\n").count(),
            src.matches("\r\n").count()
        );
        assert_eq!(
            r.content.replace(
                "php-8.3.6-nts-Win32-vs16-x64",
                "php-8.4.8-nts-Win32-vs17-x64"
            ),
            src
        );
        assert!(r.content.contains(
            "FcgidWrapper \"C:/laragon/bin/php/php-8.3.6-nts-Win32-vs16-x64/php-cgi.exe\" .php"
        ));
        assert!(r.content.contains(
            "PATH \"C:/laragon/bin/php/php-8.3.6-nts-Win32-vs16-x64;C:/Windows/system32"
        ));
        assert_eq!(
            current(&r.content, "C:\\laragon").as_deref(),
            Some("php-8.3.6-nts-Win32-vs16-x64")
        );
    }

    #[test]
    fn idempotent_and_current_before() {
        let src = fixture();
        assert_eq!(
            current(&src, "C:/laragon/").as_deref(),
            Some("php-8.4.8-nts-Win32-vs17-x64")
        );
        let once = rewrite(&src, "C:\\laragon", "php-8.3.6").unwrap();
        let twice = rewrite(&once.content, "C:\\laragon", "php-8.3.6").unwrap();
        assert_eq!(once.content, twice.content);
        assert_eq!(twice.replaced, 3);
        let same = rewrite(&src, "C:\\laragon", "php-8.4.8-nts-Win32-vs17-x64").unwrap();
        assert_eq!(same.content, src);
    }

    #[test]
    fn zero_matches_errors() {
        assert!(rewrite(
            "FcgidWrapper \"D:/other/bin/php/x/php-cgi.exe\"",
            "C:\\laragon",
            "php-8.4"
        )
        .is_err());
    }

    #[test]
    fn path_helper() {
        assert!(fcgid_path(Path::new("C:\\laragon")).ends_with("etc\\apache2\\fcgid.conf"));
    }
}
