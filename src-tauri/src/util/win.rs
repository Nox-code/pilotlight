//! Small Win32 helpers shared by the thin-IO layers.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

/// Process creation flag that starts a console program without a console window. Only
/// [`crate::util::cmd`] and [`crate::services::job`] set it.
pub const CREATE_NO_WINDOW: u32 = windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// UTF-16, NUL-terminated, for `*W` APIs.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `C:\Windows\System32` (the real one, via `GetSystemDirectoryW`), falling back to
/// `%SystemRoot%\System32` and then `C:\Windows\System32`.
pub fn system_dir() -> std::path::PathBuf {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer is valid for `buf.len()` UTF-16 units.
    let n = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    } as usize;
    if n > 0 && n < buf.len() {
        return std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    }
    std::env::var_os("SystemRoot")
        .map_or_else(
            || std::path::PathBuf::from("C:\\Windows"),
            std::path::PathBuf::from,
        )
        .join("System32")
}

/// Runs `file params` elevated (UAC prompt, hidden window) and waits up to `timeout` for it to
/// exit. `file` must be an absolute path so nothing is searched for while elevated. Errors:
/// `Cancelled` when the prompt is declined, `Win32` on a non-zero exit code or a timeout.
pub fn run_elevated(
    file: &std::path::Path,
    params: &str,
    timeout: std::time::Duration,
) -> Result<(), crate::error::CmdError> {
    use crate::error::CmdError;
    use windows_sys::Win32::Foundation::{GetLastError, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    const ERROR_CANCELLED: u32 = 1223;
    const SW_HIDE: i32 = 0;
    crate::util::sandbox::guard("running a program as administrator")?;
    if !file.is_absolute() {
        return Err(CmdError::invalid(
            "elevated program must be an absolute path",
        ));
    }
    let verb = wide("runas");
    let file_w = wide(&file.to_string_lossy());
    let params_w = wide(params);
    // SAFETY: `info` is zeroed then filled; the wide buffers outlive the call.
    let process = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file_w.as_ptr();
        info.lpParameters = params_w.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            return Err(if err == ERROR_CANCELLED {
                CmdError::Cancelled("elevation was declined".into())
            } else {
                CmdError::win32(format!("ShellExecuteExW failed (error {err})"))
            });
        }
        OwnedHandle::new(info.hProcess)
    };
    let Some(h) = process else { return Ok(()) };
    let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    // SAFETY: `h` is a live process handle.
    if unsafe { WaitForSingleObject(h.as_raw(), ms) } != WAIT_OBJECT_0 {
        return Err(CmdError::win32(format!(
            "{} did not finish within {}s",
            file.display(),
            timeout.as_secs()
        )));
    }
    let mut code: u32 = 0;
    // SAFETY: `h` is a live process handle; `code` is a valid out pointer.
    if unsafe { GetExitCodeProcess(h.as_raw(), &mut code) } != 0 && code != 0 {
        return Err(CmdError::win32(format!(
            "{} exited with code {code}",
            file.display()
        )));
    }
    Ok(())
}

/// Sets the existing named event `name` (it must already exist; nothing is created).
pub fn signal_event(name: &str) -> std::io::Result<()> {
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let w = wide(name);
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
    let h = OwnedHandle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr()) })
        .ok_or_else(std::io::Error::last_os_error)?;
    // SAFETY: `h` is a live event handle opened with EVENT_MODIFY_STATE.
    if unsafe { SetEvent(h.as_raw()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// A Win32 handle closed on drop. Null and `INVALID_HANDLE_VALUE` are never closed.
pub struct OwnedHandle(HANDLE);

// SAFETY: kernel handles are process-wide values and may be used from any thread.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    /// Takes ownership of `h`. Returns `None` for a null or invalid handle.
    pub fn new(h: HANDLE) -> Option<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(h))
        }
    }

    pub fn as_raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by us and valid (checked in `new`).
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// The Windows "Open" dialog for one file matching `pattern` (like `*.zip`). `None` when the
/// user cancels. Blocks until the dialog closes, so call it off the UI thread.
pub fn pick_file(title: &str, filter_name: &str, pattern: &str) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    // filter: "Name\0*.zip\0\0"
    let mut filter: Vec<u16> = filter_name.encode_utf16().collect();
    filter.push(0);
    filter.extend(pattern.encode_utf16());
    filter.extend([0, 0]);
    let title = wide(title);
    let mut buf = vec![0u16; 4096];
    // SAFETY: all-zero is a valid OPENFILENAMEW; the fields set below point at live buffers.
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    // SAFETY: `ofn` is fully initialised and its buffers outlive the call.
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &buf[..len],
    )))
}

/// Moves a file or folder to the Recycle Bin (no dialogs). Fails when something in it is open,
/// such as a running exe, and then leaves it where it was.
pub fn recycle(path: &std::path::Path) -> Result<(), crate::error::CmdError> {
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };
    if !path.is_absolute() || !path.exists() {
        return Err(crate::error::CmdError::NotFound(format!(
            "{} does not exist",
            path.display()
        )));
    }
    // the e2e stacks share the template's folders: the sandbox never deletes
    crate::util::sandbox::guard("moving files to the Recycle Bin")?;
    // pFrom is a list of paths, each NUL-terminated, ending with an extra NUL
    let mut from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    from.extend([0, 0]);
    // SAFETY: all-zero is a valid SHFILEOPSTRUCTW; pFrom points at a live double-NUL buffer.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
    // SAFETY: `op` is fully initialised and `from` outlives the call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted != 0 || path.exists() {
        return Err(crate::error::CmdError::win32(format!(
            "cannot move {} to the Recycle Bin (error {rc:#x}); something in it may be open",
            path.display()
        )));
    }
    Ok(())
}

/// Limits `path` to the current Windows user and SYSTEM, dropping what it inherits from its folder.
pub fn only_this_user(path: &std::path::Path) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, SetFileSecurityW, TokenUser, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let failed = std::io::Error::last_os_error;

    let mut raw: HANDLE = std::ptr::null_mut();
    // SAFETY: `raw` is a valid out pointer; the handle is closed by OwnedHandle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(failed());
    }
    let token = OwnedHandle::new(raw).ok_or_else(failed)?;
    // u64s, so the TOKEN_USER at its start is aligned; a SID is at most 68 bytes
    let mut buf = [0u64; 32];
    let mut len = 0u32;
    // SAFETY: the buffer is writable for the size given.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            &mut len,
        )
    };
    if ok == 0 {
        return Err(failed());
    }
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: the call above filled `buf` with a TOKEN_USER whose SID lies in `buf` too. The string
    // is NUL-terminated and freed once, after it is copied.
    let sid = unsafe {
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(failed());
        }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        sid
    };
    let sddl = wide(&format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)"));
    let file = wide(&path.to_string_lossy());
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: both strings are NUL-terminated; the descriptor is freed once, after its only use.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(failed());
        }
        let ok = SetFileSecurityW(
            file.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        let e = failed();
        LocalFree(descriptor.cast());
        if ok == 0 {
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_private_file_lists_only_this_user_and_system() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.json");
        std::fs::write(&f, "x").unwrap();
        super::only_this_user(&f).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "x");
        let out = crate::util::cmd::background(super::system_dir().join("icacls.exe"))
            .arg(&f)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        // one entry each, full control, none inherited from the folder
        assert_eq!(text.matches(":(F)").count(), 2, "{text}");
        assert!(!text.contains("(I)"), "{text}");
    }

    use super::*;

    #[test]
    fn system_dir_is_absolute_and_holds_sc_exe() {
        let d = system_dir();
        assert!(d.is_absolute());
        assert!(d.join("sc.exe").is_file());
        assert!(d
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe")
            .is_file());
    }

    #[test]
    fn signal_event_sets_an_existing_event_and_never_creates_one() {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
        let name = format!("dev.pilotlight.test.event.{}", std::process::id());
        assert!(
            signal_event(&name).is_err(),
            "missing event must be an error"
        );
        let w = wide(&name);
        // SAFETY: manual-reset, initially unset, named event; `w` outlives the call.
        let h =
            OwnedHandle::new(unsafe { CreateEventW(std::ptr::null(), 1, 0, w.as_ptr()) }).unwrap();
        signal_event(&name).unwrap();
        // SAFETY: `h` is a live event handle.
        assert_eq!(unsafe { WaitForSingleObject(h.as_raw(), 0) }, WAIT_OBJECT_0);
    }

    #[test]
    fn wide_is_nul_terminated() {
        assert_eq!(wide("ab"), vec![97, 98, 0]);
        assert_eq!(wide(""), vec![0]);
    }

    #[test]
    fn owned_handle_rejects_null() {
        assert!(OwnedHandle::new(std::ptr::null_mut()).is_none());
    }
}
