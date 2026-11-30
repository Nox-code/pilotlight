//! HKCU\Environment\Path read/write (type preserving) and the WM_SETTINGCHANGE broadcast.
//! HKCU only: there is deliberately no HKLM code in Pilotlight.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use crate::error::CmdError;
use crate::util::win::wide;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_MORE_DATA: u32 = 234;
const HWND_BROADCAST: HWND = 0xFFFF as HWND;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegKind {
    Sz,
    ExpandSz,
}

impl RegKind {
    fn raw(self) -> u32 {
        match self {
            RegKind::Sz => REG_SZ,
            RegKind::ExpandSz => REG_EXPAND_SZ,
        }
    }
}

/// Reads the unexpanded user Path and its registry type. A missing value reads as
/// `("", ExpandSz)`.
pub fn read_user_path() -> Result<(String, RegKind), CmdError> {
    let sub = wide("Environment");
    let name = wide("Path");
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size: u32 = 0;
    let mut ty: u32 = 0;
    // SAFETY: sizing call with a null buffer.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            flags,
            &mut ty,
            null_mut(),
            &mut size,
        )
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok((String::new(), RegKind::ExpandSz));
    }
    if rc != 0 {
        return Err(CmdError::win32(format!(
            "reading HKCU\\Environment\\Path failed (error {rc})"
        )));
    }
    let mut buf: Vec<u16> = vec![0; (size as usize).div_ceil(2) + 2];
    loop {
        let mut cap = (buf.len() * 2) as u32;
        // SAFETY: `buf` has `cap` bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                name.as_ptr(),
                flags,
                &mut ty,
                buf.as_mut_ptr() as *mut _,
                &mut cap,
            )
        };
        if rc == ERROR_MORE_DATA {
            buf = vec![0; (cap as usize).div_ceil(2) + 2];
            continue;
        }
        if rc != 0 {
            return Err(CmdError::win32(format!(
                "reading HKCU\\Environment\\Path failed (error {rc})"
            )));
        }
        let mut chars = (cap as usize) / 2;
        while chars > 0 && buf[chars - 1] == 0 {
            chars -= 1;
        }
        let kind = if ty == REG_SZ {
            RegKind::Sz
        } else {
            RegKind::ExpandSz
        };
        return Ok((String::from_utf16_lossy(&buf[..chars]), kind));
    }
}

/// Writes the user Path with the given registry type.
pub fn write_user_path(value: &str, kind: RegKind) -> Result<(), CmdError> {
    crate::util::sandbox::guard("changing the user Path")?;
    let sub = wide("Environment");
    let name = wide("Path");
    let data = wide(value); // includes the terminating NUL
    let mut key: HKEY = null_mut();
    // SAFETY: standard open/set/close sequence; `data` outlives the call.
    unsafe {
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut key);
        if rc != 0 {
            return Err(CmdError::win32(format!(
                "opening HKCU\\Environment failed (error {rc})"
            )));
        }
        let rc = RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            kind.raw(),
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        RegCloseKey(key);
        if rc != 0 {
            return Err(CmdError::win32(format!(
                "writing HKCU\\Environment\\Path failed (error {rc})"
            )));
        }
    }
    Ok(())
}

/// Tells running apps (Explorer, new terminals) that the environment changed.
pub fn broadcast_environment_change() {
    let param = wide("Environment");
    let mut result: usize = 0;
    // SAFETY: `param` outlives the call; SMTO_ABORTIFHUNG + 5 s timeout bound the wait.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
}
