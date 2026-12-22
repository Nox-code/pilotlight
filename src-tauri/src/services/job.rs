//! Windows Job Objects: every service (and script) runs inside one, so the whole process tree
//! can be listed and killed. By default it dies with Pilotlight (`KILL_ON_JOB_CLOSE`); with the
//! "leave services running" setting that flag is cleared so services outlive Pilotlight, and the next
//! Pilotlight adopts them into a fresh job ([`Job::adopt`]).

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenThread, ResumeThread, CREATE_SUSPENDED, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    THREAD_SUSPEND_RESUME,
};

use crate::util::win::{OwnedHandle, CREATE_NO_WINDOW};

pub struct Job {
    handle: OwnedHandle,
}

impl Job {
    /// A new job whose processes are killed when the last handle to it closes.
    pub fn new_kill_on_close() -> io::Result<Job> {
        Self::new(true)
    }

    /// A new job; `kill_on_close` decides whether its processes die with the last handle (Pilotlight).
    pub fn new(kill_on_close: bool) -> io::Result<Job> {
        // SAFETY: null attributes and name are allowed; the result is checked.
        let h = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        let handle = OwnedHandle::new(h).ok_or_else(io::Error::last_os_error)?;
        let job = Job { handle };
        job.set_kill_on_close(kill_on_close)?;
        Ok(job)
    }

    /// Turns `KILL_ON_JOB_CLOSE` on or off for a live job.
    pub fn set_kill_on_close(&self, on: bool) -> io::Result<()> {
        // SAFETY: zeroed is a valid initial value for this plain-data struct.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        info.BasicLimitInformation.LimitFlags = if on {
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        } else {
            0
        };
        // SAFETY: `info` is valid for the stated size for the duration of the call.
        let ok = unsafe {
            SetInformationJobObject(
                self.handle.as_raw(),
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// A new job holding already-running processes (a service left running by an earlier Pilotlight).
    /// `pids` should be the whole tree: later children join automatically, earlier ones do not.
    /// Fails if any of them cannot be assigned (e.g. it belongs to another user).
    pub fn adopt(pids: &[u32], kill_on_close: bool) -> io::Result<Job> {
        let job = Self::new(kill_on_close)?;
        for &pid in pids {
            // SAFETY: plain open; the handle is checked and owned.
            let h = OwnedHandle::new(unsafe {
                OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid)
            });
            let Some(h) = h else {
                let e = io::Error::last_os_error();
                // gone between the scan and now: nothing to adopt
                if e.raw_os_error() == Some(87) {
                    continue;
                }
                return Err(e);
            };
            // SAFETY: both handles are valid.
            if unsafe { AssignProcessToJobObject(job.handle.as_raw(), h.as_raw()) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(job)
    }

    /// Adds a running process to the job.
    fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are valid; the child handle lives as long as `child`.
        let ok =
            unsafe { AssignProcessToJobObject(self.handle.as_raw(), child.as_raw_handle() as _) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Kills every process in the job. Safe to call repeatedly.
    pub fn terminate(&self) {
        // SAFETY: valid job handle. Failure (e.g. already empty) is not interesting.
        unsafe {
            TerminateJobObject(self.handle.as_raw(), 1);
        }
    }

    /// PIDs of all processes currently in the job (root and descendants).
    pub fn pids(&self) -> Vec<u32> {
        let mut cap = 64usize;
        loop {
            // Layout: { u32 NumberOfAssignedProcesses; u32 NumberOfProcessIdsInList; usize ids[] }
            // which is exactly one usize of header followed by `cap` usize slots.
            let mut buf = vec![0usize; 1 + cap];
            // SAFETY: the buffer is valid for `buf.len() * size_of::<usize>()` bytes.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.handle.as_raw(),
                    JobObjectBasicProcessIdList,
                    buf.as_mut_ptr() as *mut _,
                    (buf.len() * size_of::<usize>()) as u32,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                // ERROR_MORE_DATA: grow and retry; anything else: report nothing.
                // SAFETY: trivially safe.
                if unsafe { GetLastError() } == 234 && cap < 1 << 20 {
                    cap *= 4;
                    continue;
                }
                return Vec::new();
            }
            let header = buf[0] as u64;
            let listed = (header >> 32) as usize;
            return buf[1..1 + listed.min(cap)]
                .iter()
                .map(|&p| p as u32)
                .collect();
        }
    }
}

/// Spawns `cmd` suspended and windowless, puts it in a fresh job, then resumes it, so no
/// child it starts can escape the job.
pub fn spawn_in_job(cmd: &mut Command) -> io::Result<(Child, Job)> {
    spawn_in_job_with(cmd, true)
}

/// [`spawn_in_job`] with an explicit `KILL_ON_JOB_CLOSE` choice.
pub fn spawn_in_job_with(cmd: &mut Command, kill_on_close: bool) -> io::Result<(Child, Job)> {
    let job = Job::new(kill_on_close)?;
    let child = job.spawn(cmd)?;
    Ok((child, job))
}

impl Job {
    /// Spawns `cmd` suspended, puts it in this job, then lets it run (so even its first
    /// children are in the job). No console window.
    pub fn spawn(&self, cmd: &mut Command) -> io::Result<Child> {
        // replaces any flags set before, so CREATE_NO_WINDOW is repeated here
        #[allow(clippy::disallowed_methods)]
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = cmd.spawn()?;
        let result = self
            .assign(&child)
            .and_then(|_| resume_primary_thread(child.id()));
        if let Err(e) = result {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }
}

/// Resumes the (single) suspended thread of `pid` using a Toolhelp thread snapshot.
fn resume_primary_thread(pid: u32) -> io::Result<()> {
    // SAFETY: plain snapshot call; the handle is checked and owned.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    let snap = OwnedHandle::new(snap).ok_or_else(io::Error::last_os_error)?;

    // SAFETY: zeroed is valid for this plain-data struct; dwSize is set before use.
    let mut entry: THREADENTRY32 = unsafe { zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    let mut resumed = false;
    // SAFETY: `entry` is valid and sized.
    let mut more = unsafe { Thread32First(snap.as_raw(), &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: opening a thread by id; result checked.
            let th = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if let Some(th) = OwnedHandle::new(th) {
                // SAFETY: valid thread handle with suspend/resume access.
                if unsafe { ResumeThread(th.as_raw()) } != u32::MAX {
                    resumed = true;
                }
            }
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snap.as_raw(), &mut entry) } != 0;
    }
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "could not resume the main thread of pid {pid}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    }

    fn process_gone(pid: u32) -> bool {
        // SAFETY: plain OpenProcess; the handle is owned and closed.
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        match OwnedHandle::new(h) {
            None => true,
            // SAFETY: valid handle with SYNCHRONIZE access.
            Some(h) => (unsafe { WaitForSingleObject(h.as_raw(), 3000) }) == WAIT_OBJECT_0,
        }
    }

    #[test]
    fn spawn_lists_and_terminates_whole_tree() {
        let mut cmd = crate::util::cmd::background("cmd");
        cmd.args(["/c", "ping", "-n", "30", "127.0.0.1"]);
        let (mut child, job) = spawn_in_job(&mut cmd).unwrap();

        let mut pids = Vec::new();
        wait_until("cmd + ping in the job", || {
            pids = job.pids();
            pids.len() >= 2
        });
        assert!(pids.contains(&child.id()));

        job.terminate();
        wait_until("job to empty", || job.pids().is_empty());
        let _ = child.wait();
        for pid in pids {
            assert!(process_gone(pid), "pid {pid} survived terminate");
        }
    }

    #[test]
    fn a_job_without_kill_on_close_lets_the_process_outlive_it_and_can_be_adopted() {
        let mut cmd = crate::util::cmd::background("cmd");
        cmd.args(["/c", "ping", "-n", "30", "127.0.0.1"]);
        let (mut child, job) = spawn_in_job_with(&mut cmd, false).unwrap();
        // both, or terminating the adopted job would leave ping running
        let mut pids = Vec::new();
        wait_until("cmd + ping in the job", || {
            pids = job.pids();
            pids.len() >= 2
        });
        drop(job);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            !process_gone(child.id()),
            "process died with a non-killing job"
        );
        let adopted = Job::adopt(&pids, true).unwrap();
        assert!(adopted.pids().contains(&child.id()));
        adopted.terminate();
        let _ = child.wait();
        assert!(process_gone(child.id()));
    }

    #[test]
    fn dropping_the_job_kills_the_process() {
        let mut cmd = crate::util::cmd::background("cmd");
        cmd.args(["/c", "ping", "-n", "30", "127.0.0.1"]);
        let (mut child, job) = spawn_in_job(&mut cmd).unwrap();
        let pid = child.id();
        drop(job);
        let _ = child.wait();
        assert!(process_gone(pid));
    }
}
