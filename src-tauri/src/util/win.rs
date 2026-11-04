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
