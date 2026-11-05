//! Small Win32 helpers shared by the thin-IO layers.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

/// UTF-16, NUL-terminated, for `*W` APIs.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `C:\Windows\System32` (the real one, via `GetSystemDirectoryW`), falling back to
/// `%SystemRoot%\System32` and then `C:\Windows\System32`.
pub fn system_dir() -> std::path::PathBuf {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer is valid for `buf.len()` UTF-16 units.
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n > 0 && n < buf.len() {
        return std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    }
    std::env::var_os("SystemRoot").map_or_else(|| std::path::PathBuf::from("C:\\Windows"), std::path::PathBuf::from).join("System32")
}

/// Runs `file params` elevated (UAC prompt, hidden window) and waits up to `timeout` for it to
/// exit. `file` must be an absolute path so nothing is searched for while elevated. Errors:
/// `Cancelled` when the prompt is declined, `Win32` on a non-zero exit code or a timeout.
pub fn run_elevated(file: &std::path::Path, params: &str, timeout: std::time::Duration) -> Result<(), crate::error::CmdError> {
    use crate::error::CmdError;
    use windows_sys::Win32::Foundation::{GetLastError, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    const ERROR_CANCELLED: u32 = 1223;
    const SW_HIDE: i32 = 0;
    if !file.is_absolute() {
        return Err(CmdError::invalid("elevated program must be an absolute path"));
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
        return Err(CmdError::win32(format!("{} did not finish within {}s", file.display(), timeout.as_secs())));
    }
    let mut code: u32 = 0;
    // SAFETY: `h` is a live process handle; `code` is a valid out pointer.
    if unsafe { GetExitCodeProcess(h.as_raw(), &mut code) } != 0 && code != 0 {
        return Err(CmdError::win32(format!("{} exited with code {code}", file.display())));
    }
    Ok(())
}

/// Sets the existing named event `name` (it must already exist; nothing is created).
pub fn signal_event(name: &str) -> std::io::Result<()> {
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let w = wide(name);
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
    let h = OwnedHandle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr()) }).ok_or_else(std::io::Error::last_os_error)?;
    // SAFETY: `h` is a live event handle opened with EVENT_MODIFY_STATE.
    if unsafe { SetEvent(h.as_raw()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// A named mutex held for the life of the process.
pub struct SingleInstance(#[allow(dead_code)] Option<OwnedHandle>);

/// Another process already holds the named mutex.
#[derive(Debug, PartialEq, Eq)]
pub struct AlreadyRunning;

impl SingleInstance {
    /// `Err(AlreadyRunning)` when the mutex already exists. If it cannot be created at all the
    /// guard is skipped (better to run twice than not at all).
    pub fn acquire(name: &str) -> Result<SingleInstance, AlreadyRunning> {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let w = wide(name);
        // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call; null attributes are allowed.
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, w.as_ptr()) };
        // SAFETY: trivially safe; must be read right after CreateMutexW.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = OwnedHandle::new(h);
        if already {
            return Err(AlreadyRunning); // `handle` closes our duplicate here
        }
        Ok(SingleInstance(handle))
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_dir_is_absolute_and_holds_sc_exe() {
        let d = system_dir();
        assert!(d.is_absolute());
        assert!(d.join("sc.exe").is_file());
        assert!(d.join("WindowsPowerShell").join("v1.0").join("powershell.exe").is_file());
    }

    #[test]
    fn signal_event_sets_an_existing_event_and_never_creates_one() {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
        let name = format!("dev.kiln.test.event.{}", std::process::id());
        assert!(signal_event(&name).is_err(), "missing event must be an error");
        let w = wide(&name);
        // SAFETY: manual-reset, initially unset, named event; `w` outlives the call.
        let h = OwnedHandle::new(unsafe { CreateEventW(std::ptr::null(), 1, 0, w.as_ptr()) }).unwrap();
        signal_event(&name).unwrap();
        // SAFETY: `h` is a live event handle.
        assert_eq!(unsafe { WaitForSingleObject(h.as_raw(), 0) }, WAIT_OBJECT_0);
    }

    #[test]
    fn single_instance_mutex_is_exclusive() {
        let name = format!("Local\\dev.kiln.test.{}", std::process::id());
        let first = SingleInstance::acquire(&name);
        assert!(first.is_ok());
        assert!(SingleInstance::acquire(&name).is_err(), "second acquire must fail while the first is held");
        drop(first);
        assert!(SingleInstance::acquire(&name).is_ok());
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
