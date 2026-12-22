//! The environment a NEW process would get, read from the registry (READ ONLY: machine values are
//! never written). Pilotlight's own environment is a snapshot from when it started, so tools installed
//! since (Node through nvm, Git through winget...) are only visible through this.

use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_DWORD,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};

use crate::util::win::wide;

const MACHINE_ENV: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
const USER_ENV: &str = "Environment";

/// Which registry hive to read.
#[derive(Debug, Clone, Copy)]
pub enum Hive {
    User,
    Machine,
}

impl Hive {
    fn raw(self) -> HKEY {
        match self {
            Hive::User => HKEY_CURRENT_USER,
            Hive::Machine => HKEY_LOCAL_MACHINE,
        }
    }
}

/// A string value (REG_SZ or REG_EXPAND_SZ, unexpanded); `None` when missing or unreadable.
pub fn reg_string(hive: Hive, sub: &str, name: &str) -> Option<String> {
    let root = hive.raw();
    let sub = wide(sub);
    let name = wide(name);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size: u32 = 0;
    // SAFETY: sizing call with a null buffer.
    let rc = unsafe {
        RegGetValueW(
            root,
            sub.as_ptr(),
            name.as_ptr(),
            flags,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if rc != 0 {
        return None;
    }
    for _ in 0..4 {
        let mut buf: Vec<u16> = vec![0; (size as usize).div_ceil(2) + 2];
        let mut cap = (buf.len() * 2) as u32;
        // SAFETY: `buf` has `cap` bytes.
        let rc = unsafe {
            RegGetValueW(
                root,
                sub.as_ptr(),
                name.as_ptr(),
                flags,
                null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut cap,
            )
        };
        if rc == 234 {
            size = cap; // ERROR_MORE_DATA: the value grew, retry
            continue;
        }
        if rc != 0 {
            return None;
        }
        let mut chars = (cap as usize) / 2;
        while chars > 0 && buf[chars - 1] == 0 {
            chars -= 1;
        }
        return Some(String::from_utf16_lossy(&buf[..chars]));
    }
    None
}

/// A DWORD value; `None` when missing.
pub fn reg_dword(hive: Hive, sub: &str, name: &str) -> Option<u32> {
    let root = hive.raw();
    let sub = wide(sub);
    let name = wide(name);
    let mut v: u32 = 0;
    let mut size = 4u32;
    // SAFETY: `v` is 4 bytes.
    let rc = unsafe {
        RegGetValueW(
            root,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut v as *mut u32 as *mut _,
            &mut size,
        )
    };
    (rc == 0).then_some(v)
}

/// Expands `%NAME%` references with `lookup` (pure). Unknown names are left as written, like
/// Windows does.
pub fn expand(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A variable as a new process would see it: user value, else machine value, else Pilotlight's own.
pub fn var(name: &str) -> Option<String> {
    let raw = reg_string(Hive::User, USER_ENV, name)
        .or_else(|| reg_string(Hive::Machine, MACHINE_ENV, name))
        .or_else(|| std::env::var(name).ok())?;
    Some(expand(&raw, &|n| {
        if n.eq_ignore_ascii_case(name) {
            None
        } else {
            shallow_var(n)
        }
    }))
}

/// One level only (no recursion), for expanding references inside other values.
fn shallow_var(name: &str) -> Option<String> {
    reg_string(Hive::User, USER_ENV, name)
        .or_else(|| reg_string(Hive::Machine, MACHINE_ENV, name))
        .or_else(|| std::env::var(name).ok())
        .map(|v| expand(&v, &|n| std::env::var(n).ok()))
}

/// The system PATH alone, expanded: Windows searches it before the user's.
pub fn machine_path() -> String {
    let raw = reg_string(Hive::Machine, MACHINE_ENV, "Path").unwrap_or_default();
    expand(&raw, &|n| shallow_var(n))
}

/// Machine PATH then user PATH, expanded: what a new terminal gets. Falls back to Pilotlight's own
/// PATH when the registry cannot be read.
pub fn path() -> String {
    let machine = reg_string(Hive::Machine, MACHINE_ENV, "Path");
    let user = reg_string(Hive::User, USER_ENV, "Path");
    if machine.is_none() && user.is_none() {
        return std::env::var("PATH").unwrap_or_default();
    }
    let joined = [machine, user]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(";");
    expand(&joined, &|n| shallow_var(n))
}

/// First `exe` found on a `;`-separated PATH value (pure apart from `is_file`).
pub fn find_in(path: &str, exe: &str, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    path.split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d.trim_matches('"')).join(exe))
        .find(|p| is_file(p))
}

/// First `exe` on the fresh PATH.
pub fn which(exe: &str) -> Option<PathBuf> {
    find_in(&path(), exe, &|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_known_and_keeps_unknown() {
        let look = |n: &str| match n.to_ascii_uppercase().as_str() {
            "USERPROFILE" => Some("C:\\Users\\me".to_string()),
            "NVM_SYMLINK" => Some("C:\\nvm4w\\nodejs".to_string()),
            _ => None,
        };
        assert_eq!(
            expand("%USERPROFILE%\\bin;%NVM_SYMLINK%", &look),
            "C:\\Users\\me\\bin;C:\\nvm4w\\nodejs"
        );
        assert_eq!(expand("%NOPE%\\x", &look), "%NOPE%\\x");
        assert_eq!(expand("100% sure", &look), "100% sure");
        assert_eq!(expand("a%%b", &look), "a%%b");
        assert_eq!(expand("", &look), "");
    }

    #[test]
    fn finds_first_match_in_order() {
        let p = "C:\\a; ;\"C:\\b\";C:\\c";
        let hit = find_in(p, "node.exe", &|f| {
            f.starts_with("C:\\b") || f.starts_with("C:\\c")
        });
        assert_eq!(hit, Some(PathBuf::from("C:\\b\\node.exe")));
        assert_eq!(find_in(p, "node.exe", &|_| false), None);
    }
}
