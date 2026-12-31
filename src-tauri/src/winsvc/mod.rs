//! Windows service helpers: PID -> service name map, and an elevated, explicit-click stop.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
    ENUM_SERVICE_STATUS_PROCESSW, SC_ENUM_PROCESS_INFO, SC_MANAGER_CONNECT,
    SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_QUERY_STATUS, SERVICE_STATUS,
    SERVICE_STOPPED, SERVICE_WIN32,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

use crate::error::CmdError;
use crate::util::win::{wide, OwnedHandle};

const ERROR_CANCELLED: u32 = 1223;
const ERROR_MORE_DATA: u32 = 234;
const SW_HIDE: i32 = 0;

/// `^[A-Za-z0-9_.\- ]+$`, hand-checked (no regex crate).
pub fn is_valid_service_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | ' '))
}

/// Active Win32 services mapped by hosting PID. A PID hosting more than one service (shared
/// svchost) is left out on purpose, so the UI never offers to stop a shared host.
pub fn service_pids() -> HashMap<u32, String> {
    let mut counts: HashMap<u32, Vec<String>> = HashMap::new();
    // SAFETY: plain SCM calls; every handle is closed, the buffer outlives the calls.
    unsafe {
        let scm = OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_ENUMERATE_SERVICE,
        );
        if scm.is_null() {
            return HashMap::new();
        }
        let mut resume: u32 = 0;
        let mut buf: Vec<u64> = vec![0u64; 16 * 1024]; // 128 KiB, 8-byte aligned
        loop {
            let mut needed: u32 = 0;
            let mut returned: u32 = 0;
            let ok = EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * 8) as u32,
                &mut needed,
                &mut returned,
                &mut resume,
                std::ptr::null(),
            );
            let err = if ok == 0 { GetLastError() } else { 0 };
            if ok == 0 && err != ERROR_MORE_DATA {
                break;
            }
            let entries = buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
            for i in 0..returned as usize {
                let e = &*entries.add(i);
                let pid = e.ServiceStatusProcess.dwProcessId;
                if pid != 0 && !e.lpServiceName.is_null() {
                    counts
                        .entry(pid)
                        .or_default()
                        .push(pwstr_to_string(e.lpServiceName));
                }
            }
            if ok != 0 {
                break;
            }
        }
        CloseServiceHandle(scm);
    }
    let hosts: HashMap<u32, String> = counts
        .into_iter()
        .filter_map(|(pid, mut names)| {
            if names.len() == 1 {
                names.pop().map(|n| (pid, n))
            } else {
                None
            }
        })
        .collect();
    with_descendants(hosts, &proc_map())
}

/// How many generations below a service host still count as "that service". MySQL80, for
/// example, listens from a child `mysqld.exe` of the service's own `mysqld.exe`.
const SERVICE_CHILD_DEPTH: usize = 3;

/// Whether `child` may be credited to `parent` (pure). Windows keeps a parent's PID after it exits
/// and hands that PID to a new process, so a child that started before its "parent" belongs to an
/// earlier owner of the PID. The link is refused only when both start times are readable and show
/// that. A hidden start time (0: service hosts often hide theirs without admin rights) cannot
/// prove anything either way, so the link is kept, as it was before this check.
pub fn link_is_genuine(child_start: u64, parent_start: u64) -> bool {
    child_start == 0 || parent_start == 0 || child_start >= parent_start
}

/// Extends a host-PID -> service map to the hosts' descendants (bounded depth). `procs` maps every
/// PID to (parent PID, start time in Unix seconds, 0 = hidden). A process that is itself a host
/// keeps its own entry, and every link on the way up must pass [`link_is_genuine`]. Pure, so it is
/// unit-tested.
pub fn with_descendants(
    hosts: HashMap<u32, String>,
    procs: &HashMap<u32, (u32, u64)>,
) -> HashMap<u32, String> {
    let mut out = hosts.clone();
    for (&pid, &(ppid, _)) in procs {
        if out.contains_key(&pid) || pid == ppid {
            continue;
        }
        let mut child = pid;
        let mut cur = ppid;
        for _ in 0..SERVICE_CHILD_DEPTH {
            // `cur` must be a live process whose start time does not contradict the link.
            let Some(&(cur_parent, cur_start)) = procs.get(&cur) else {
                break;
            };
            let child_start = procs.get(&child).map_or(0, |p| p.1);
            if !link_is_genuine(child_start, cur_start) {
                break;
            }
            if let Some(name) = hosts.get(&cur) {
                out.insert(pid, name.clone());
                break;
            }
            if cur_parent == cur {
                break;
            }
            child = cur;
            cur = cur_parent;
        }
    }
    out
}

/// PID -> (parent PID, start time) for every process. The parents come from a Toolhelp snapshot
/// (no extra rights); the start time from `GetProcessTimes`, which other users' processes often
/// refuse, so those read as 0 (hidden).
fn proc_map() -> HashMap<u32, (u32, u64)> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut map = HashMap::new();
    // SAFETY: the snapshot handle is owned and closed on drop; the entry struct is sized via dwSize.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let Some(_guard) = OwnedHandle::new(snap) else {
            return map;
        };
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let pid = e.th32ProcessID;
                map.insert(pid, (e.th32ParentProcessID, process_start_secs(pid)));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
    }
    map
}

/// Start time of `pid` in Unix seconds, or 0 when it cannot be read.
fn process_start_secs(pid: u32) -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    /// 100-ns ticks from 1601-01-01 to 1970-01-01.
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    // SAFETY: the handle is owned and closed on drop; the FILETIME out-pointers are valid for the call.
    unsafe {
        let Some(h) = OwnedHandle::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))
        else {
            return 0;
        };
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
        if GetProcessTimes(h.as_raw(), &mut created, &mut exit, &mut kernel, &mut user) == 0 {
            return 0;
        }
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        ticks.saturating_sub(EPOCH_DIFF_100NS) / 10_000_000
    }
}

unsafe fn pwstr_to_string(p: *const u16) -> String {
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

/// Current service state (`SERVICE_STOPPED` etc.), or `None` if it can't be queried.
fn query_state(name: &str) -> Option<u32> {
    // SAFETY: handles are closed on every path.
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return None;
        }
        let svc = OpenServiceW(scm, wide(name).as_ptr(), SERVICE_QUERY_STATUS);
        let mut result = None;
        if !svc.is_null() {
            let mut st: SERVICE_STATUS = std::mem::zeroed();
            if QueryServiceStatus(svc, &mut st) != 0 {
                result = Some(st.dwCurrentState);
            }
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
        result
    }
}

/// Stops a Windows service by running `sc.exe stop "<name>"` elevated (UAC prompt), then waits up
/// to `timeout` for `SERVICE_STOPPED`. Only ever called from an explicit user click.
pub fn stop_elevated(name: &str, timeout: Duration) -> Result<(), CmdError> {
    if !is_valid_service_name(name) {
        return Err(CmdError::invalid(format!("invalid service name: {name:?}")));
    }
    let start = Instant::now();
    let verb = wide("runas");
    // absolute path: never let ShellExecute search the current directory / PATH while elevating
    let file = wide(
        &crate::util::win::system_dir()
            .join("sc.exe")
            .to_string_lossy(),
    );
    let params = wide(&format!("stop \"{name}\""));

    // SAFETY: `info` is fully initialised (zeroed + set fields); the wide buffers outlive the call.
    let process = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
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

    if let Some(h) = &process {
        let remaining = timeout
            .saturating_sub(start.elapsed())
            .as_millis()
            .min(u32::MAX as u128) as u32;
        // SAFETY: valid process handle owned by `h`.
        let w = unsafe { WaitForSingleObject(h.as_raw(), remaining) };
        let _ = w == WAIT_OBJECT_0; // sc.exe exit code is not needed; the service state decides.
    }

    while start.elapsed() < timeout {
        match query_state(name) {
            Some(s) if s == SERVICE_STOPPED => return Ok(()),
            None => return Ok(()), // gone / not queryable: nothing is running under that name
            _ => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    if query_state(name) == Some(SERVICE_STOPPED) {
        return Ok(());
    }
    Err(CmdError::win32(format!(
        "service {name} did not stop within {}s",
        timeout.as_secs()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_service_names() {
        assert!(is_valid_service_name("MySQL80"));
        assert!(is_valid_service_name("My SQL-8.0_x"));
        assert!(!is_valid_service_name(""));
        assert!(!is_valid_service_name("a\"b"));
        assert!(!is_valid_service_name("a&b"));
        assert!(!is_valid_service_name("a/b"));
        assert!(!is_valid_service_name("é"));
    }

    #[test]
    fn stop_elevated_rejects_bad_name_before_any_side_effect() {
        let e = stop_elevated("x\" & calc", Duration::from_secs(1)).unwrap_err();
        assert!(matches!(e, CmdError::Invalid(_)));
    }

    /// (parent, start) for a process started at `start` (0 = hidden).
    fn proc(parent: u32, start: u64) -> (u32, u64) {
        (parent, start)
    }

    #[test]
    fn descendants_of_a_service_host_inherit_its_name() {
        // Real shape seen on the dev machine: services.exe(1548) -> mysqld(8300, MySQL80) -> mysqld(9724, owns :3306).
        // All start times readable and in order (host 1000, children later).
        let hosts = HashMap::from([(8300, "MySQL80".to_string()), (700, "Other".to_string())]);
        let procs = HashMap::from([
            (8300, proc(1548, 1_000)),
            (9724, proc(8300, 1_100)),
            (9999, proc(9724, 1_200)), // grandchild
            (1, proc(2, 1_000)),
            (2, proc(3, 1_000)),
            (3, proc(4, 1_000)),
            (4, proc(8300, 1_100)),   // too deep (4 generations)
            (500, proc(1548, 1_100)), // sibling of the host, not a child
            (700, proc(8300, 1_100)), // a host under a host keeps its own name
            (1548, proc(0, 500)),
            (0, proc(0, 0)), // self-parent loop must terminate
        ]);
        let m = with_descendants(hosts, &procs);
        assert_eq!(m.get(&9724).map(String::as_str), Some("MySQL80"));
        assert_eq!(m.get(&9999).map(String::as_str), Some("MySQL80"));
        assert_eq!(m.get(&700).map(String::as_str), Some("Other"));
        assert_eq!(m.get(&1), None);
        assert_eq!(m.get(&500), None);
        assert_eq!(m.get(&1548), None);
    }

    #[test]
    fn a_child_older_than_its_parent_is_a_reused_pid() {
        // Host 8300 (MySQL80) started at 1000. PID 7000 is a leftover child of an old parent PID
        // 8300 that exited; the PID was then reused by a process started at 2000 (the host's
        // real child, 9724, started at 1100 by the same host, is fine).
        let hosts = HashMap::from([(8300, "MySQL80".to_string())]);
        let procs = HashMap::from([
            (8300, proc(1548, 1_000)),
            (9724, proc(8300, 1_100)), // genuine child
            (7000, proc(8300, 500)),   // started before the host existed: not its child
            (7100, proc(7000, 1_500)), // child of the impostor, so not MySQL's either
        ]);
        let m = with_descendants(hosts, &procs);
        assert_eq!(m.get(&9724).map(String::as_str), Some("MySQL80"));
        assert_eq!(m.get(&7000), None);
        assert_eq!(m.get(&7100), None);
    }

    #[test]
    fn a_hidden_start_time_keeps_the_link_as_before() {
        // Service hosts and their children often hide start times without admin rights.
        let hosts = HashMap::from([(8300, "MySQL80".to_string())]);
        let procs = HashMap::from([
            (8300, proc(1548, 1_000)),
            (9724, proc(8300, 0)), // child start hidden
        ]);
        assert_eq!(
            with_descendants(hosts.clone(), &procs)
                .get(&9724)
                .map(String::as_str),
            Some("MySQL80")
        );
        let procs = HashMap::from([
            (8300, proc(1548, 0)), // host start hidden
            (9724, proc(8300, 900)),
        ]);
        assert_eq!(
            with_descendants(hosts, &procs)
                .get(&9724)
                .map(String::as_str),
            Some("MySQL80")
        );
    }

    #[test]
    fn a_parent_missing_from_the_snapshot_breaks_the_chain() {
        let hosts = HashMap::from([(8300, "MySQL80".to_string())]);
        let procs = HashMap::from([(9724, proc(8300, 1_100))]); // 8300 not listed
        let m = with_descendants(hosts, &procs);
        assert_eq!(m.get(&9724), None);
    }

    #[test]
    fn link_rule_only_refuses_known_contradictions() {
        assert!(link_is_genuine(1_000, 1_000));
        assert!(link_is_genuine(2_000, 1_000));
        assert!(!link_is_genuine(500, 1_000));
        assert!(link_is_genuine(0, 1_000));
        assert!(link_is_genuine(500, 0));
        assert!(link_is_genuine(0, 0));
    }

    #[test]
    fn service_pids_is_readonly_and_does_not_panic() {
        let _ = service_pids();
    }
}
