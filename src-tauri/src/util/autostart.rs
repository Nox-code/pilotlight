//! "Launch Pilotlight at login": one value in HKCU\Software\Microsoft\Windows\CurrentVersion\Run
//! (HKCU only, like every other registry write in Pilotlight). The command starts Pilotlight hidden in the
//! tray with [`TRAY_ARG`].

use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::error::CmdError;
use crate::util::win::wide;

/// Command-line flag: start with the window hidden (tray only).
pub const TRAY_ARG: &str = "--tray";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "Pilotlight";

/// The Run value for `exe` (pure).
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\" {TRAY_ARG}", exe.display())
}

/// Current Run value, if any.
pub fn current() -> Option<String> {
    let (sub, name) = (wide(RUN_KEY), wide(VALUE));
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `size` bytes; the key/value names are NUL-terminated.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != 0 {
        return None;
    }
    let chars = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars]))
}

/// Adds (or refreshes) the Run value for `exe`, or removes it. The previous value is written to
/// `backups\run-pilotlight-<ms>.txt` before anything changes.
pub fn set(enabled: bool, exe: &Path, backups: &Path) -> Result<(), CmdError> {
    let previous = current();
    let wanted = enabled.then(|| command_for(exe));
    if previous == wanted {
        return Ok(());
    }
    crate::util::sandbox::guard("changing the Run key")?;
    if let Some(prev) = &previous {
        std::fs::create_dir_all(backups)?;
        std::fs::write(
            backups.join(format!("run-pilotlight-{}.txt", crate::util::fs::now_ms())),
            prev,
        )?;
    }
    let sub = wide(RUN_KEY);
    let name = wide(VALUE);
    let mut key: HKEY = null_mut();
    // SAFETY: standard create/set/close sequence; every buffer outlives its call.
    unsafe {
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null_mut(),
            &mut key,
            null_mut(),
        );
        if rc != 0 {
            return Err(CmdError::win32(format!(
                "opening HKCU\\{RUN_KEY} failed (error {rc})"
            )));
        }
        let rc = match &wanted {
            Some(cmd) => {
                let data = wide(cmd);
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            }
            None => RegDeleteValueW(key, name.as_ptr()),
        };
        RegCloseKey(key);
        if rc != 0 {
            return Err(CmdError::win32(format!(
                "updating the Pilotlight login entry failed (error {rc})"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_the_exe_and_asks_for_the_tray() {
        assert_eq!(
            command_for(Path::new("C:\\dev\\pilotlight target\\pilotlight.exe")),
            "\"C:\\dev\\pilotlight target\\pilotlight.exe\" --tray"
        );
    }
}
