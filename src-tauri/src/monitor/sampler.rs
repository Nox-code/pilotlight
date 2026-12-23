//! Per-service sampling. `Sampler` snapshots processes via sysinfo; `build_tick` is the pure
//! part (state detection, aggregation, port ownership) and is what the tests exercise.

use std::collections::{HashMap, HashSet};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::error::CmdError;
use crate::monitor::tree::{aggregate, descendants, ProcInfo};
use crate::types::{MonitorTick, PortStatus, ProcessRef, ServiceSample, ServiceState};
use crate::util::paths::same_path;

/// What the caller (2c) knows about one service. Plain values, no manifest types.
#[derive(Debug, Clone)]
pub struct SampleInput {
    pub name: String,
    /// The supervisor's view (`Stopped` when Pilotlight doesn't manage a live process).
    pub state: ServiceState,
    /// PIDs Pilotlight manages for this service (job PIDs); empty if stopped.
    pub pids: Vec<u32>,
    /// Resolved executable path, used to spot an unmanaged instance (`external`).
    pub bin: Option<String>,
    /// Declared ports (main + extra).
    pub ports: Vec<u16>,
    /// Unix ms at which Pilotlight started the service.
    pub started_at_ms: Option<u64>,
}

/// One process as seen by the sampler.
#[derive(Debug, Clone)]
pub struct ProcSnap {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: Option<String>,
    /// % of the whole machine.
    pub cpu: f32,
    pub mem: u64,
    /// Unix seconds.
    pub start_secs: u64,
}

fn process_ref(
    snap: Option<&ProcSnap>,
    pid: u32,
    service_pids: &HashMap<u32, String>,
) -> ProcessRef {
    ProcessRef {
        pid,
        name: snap.map(|s| s.name.clone()).unwrap_or_default(),
        exe: snap.and_then(|s| s.exe.clone()),
        service: service_pids.get(&pid).cloned(),
    }
}

/// Pure tick builder.
pub fn build_tick(
    snaps: &[ProcSnap],
    inputs: &[SampleInput],
    listeners: &HashMap<u16, u32>,
    service_pids: &HashMap<u32, String>,
    cpu_count: u32,
    laragon_running: bool,
    now_ms: u64,
) -> MonitorTick {
    let infos: Vec<ProcInfo> = snaps
        .iter()
        .map(|s| ProcInfo {
            pid: s.pid,
            ppid: s.ppid,
            cpu: s.cpu,
            mem: s.mem,
            start_secs: s.start_secs,
        })
        .collect();
    let by_pid: HashMap<u32, &ProcSnap> = snaps.iter().map(|s| (s.pid, s)).collect();

    let mut services = Vec::with_capacity(inputs.len());
    let (mut total_cpu, mut total_mem) = (0.0f32, 0u64);

    for input in inputs {
        let mut state = input.state;
        let mut roots = input.pids.clone();

        // Not managed by us, but our binary is running: someone else started it.
        let unmanaged =
            matches!(state, ServiceState::Stopped | ServiceState::Crashed) && roots.is_empty();
        if unmanaged {
            if let Some(bin) = input.bin.as_deref() {
                let found: Vec<u32> = snaps
                    .iter()
                    .filter(|s| s.exe.as_deref().is_some_and(|e| same_path(e, bin)))
                    .map(|s| s.pid)
                    .collect();
                if !found.is_empty() {
                    state = ServiceState::External;
                    roots = found;
                }
            }
        }

        let pids = if roots.is_empty() {
            Vec::new()
        } else {
            descendants(&roots, &infos)
        };
        let (cpu, mem_bytes) = aggregate(&pids, &infos);
        let pid_set: HashSet<u32> = pids.iter().copied().collect();

        let ports = input
            .ports
            .iter()
            .map(|&port| match listeners.get(&port) {
                None => PortStatus::Free { port },
                Some(&pid) if pid_set.contains(&pid) => PortStatus::Ours { port, pid },
                Some(&pid) => PortStatus::Conflict {
                    port,
                    owner: process_ref(by_pid.get(&pid).copied(), pid, service_pids),
                },
            })
            .collect();

        let uptime_secs = match state {
            ServiceState::External => {
                let first = pids
                    .iter()
                    .filter_map(|p| by_pid.get(p))
                    .map(|s| s.start_secs)
                    .filter(|&s| s > 0)
                    .min();
                first.map(|s| (now_ms / 1000).saturating_sub(s))
            }
            ServiceState::Running | ServiceState::Starting | ServiceState::Stopping => {
                input.started_at_ms.map(|t| now_ms.saturating_sub(t) / 1000)
            }
            _ => None,
        };

        total_cpu += cpu;
        total_mem += mem_bytes;
        services.push(ServiceSample {
            name: input.name.clone(),
            state,
            pids,
            cpu,
            mem_bytes,
            uptime_secs,
            ports,
        });
    }

    MonitorTick {
        ts: now_ms,
        laragon_running,
        cpu_count,
        services,
        total_cpu,
        total_mem_bytes: total_mem,
    }
}

/// Owns the sysinfo `System`. Keep one for the lifetime of the monitor loop: CPU % needs two
/// consecutive refreshes (the first tick reports 0).
pub struct Sampler {
    sys: System,
    cpu_count: u32,
}

impl Sampler {
    pub fn new() -> Result<Self, CmdError> {
        let sys = System::new().map_err(|e| CmdError::win32(format!("sysinfo: {e}")))?;
        let cpu_count = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);
        Ok(Self { sys, cpu_count })
    }

    pub fn cpu_count(&self) -> u32 {
        self.cpu_count
    }

    fn refresh(&mut self) {
        let kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet);
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    }

    /// All processes as of the last refresh.
    pub fn snapshot(&self) -> Vec<ProcSnap> {
        let n = self.cpu_count.max(1) as f32;
        self.sys
            .processes()
            .iter()
            .map(|(pid, p)| ProcSnap {
                pid: pid.as_u32(),
                ppid: p.parent().map(|x| x.as_u32()).unwrap_or(0),
                name: p.name().to_string_lossy().into_owned(),
                exe: p.exe().map(|e| e.to_string_lossy().into_owned()),
                cpu: (p.cpu_usage() / n).clamp(0.0, 100.0),
                mem: p.memory(),
                start_secs: p.start_time(),
            })
            .collect()
    }

    /// Refreshes and builds a tick. `listeners` / `service_pids` come from `ports::listeners()`
    /// and `winsvc::service_pids()`.
    pub fn sample(
        &mut self,
        inputs: &[SampleInput],
        listeners: &HashMap<u16, u32>,
        service_pids: &HashMap<u32, String>,
        laragon_running: bool,
    ) -> MonitorTick {
        self.refresh();
        let snaps = self.snapshot();
        build_tick(
            &snaps,
            inputs,
            listeners,
            service_pids,
            self.cpu_count,
            laragon_running,
            crate::util::fs::now_ms(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(pid: u32, ppid: u32, name: &str, exe: Option<&str>, cpu: f32, mem: u64) -> ProcSnap {
        ProcSnap {
            pid,
            ppid,
            name: name.into(),
            exe: exe.map(String::from),
            cpu,
            mem,
            start_secs: 1_000,
        }
    }

    fn input(
        name: &str,
        state: ServiceState,
        pids: &[u32],
        bin: Option<&str>,
        ports: &[u16],
    ) -> SampleInput {
        SampleInput {
            name: name.into(),
            state,
            pids: pids.to_vec(),
            bin: bin.map(String::from),
            ports: ports.to_vec(),
            started_at_ms: Some(10_000),
        }
    }

    const MYSQLD: &str = "C:\\laragon\\bin\\mysql\\mysql-8.3.0-winx64\\bin\\mysqld.exe";
    const MYSQL80: &str = "C:\\Program Files\\MySQL\\MySQL Server 8.0\\bin\\mysqld.exe";

    #[test]
    fn managed_service_aggregates_children_and_owns_its_port() {
        let snaps = [
            snap(
                10,
                1,
                "httpd.exe",
                Some("C:\\laragon\\bin\\apache\\x\\bin\\httpd.exe"),
                2.0,
                100,
            ),
            snap(11, 10, "httpd.exe", None, 1.0, 50),
        ];
        let listeners = HashMap::from([(80u16, 11u32)]);
        let t = build_tick(
            &snaps,
            &[input(
                "apache",
                ServiceState::Running,
                &[10],
                None,
                &[80, 443],
            )],
            &listeners,
            &HashMap::new(),
            8,
            false,
            70_000,
        );
        let s = &t.services[0];
        assert_eq!(s.pids, vec![10, 11]);
        assert_eq!(s.mem_bytes, 150);
        assert!((s.cpu - 3.0).abs() < 1e-6);
        assert_eq!(s.uptime_secs, Some(60));
        assert!(matches!(s.ports[0], PortStatus::Ours { port: 80, pid: 11 }));
        assert!(matches!(s.ports[1], PortStatus::Free { port: 443 }));
        assert_eq!(
            (t.cpu_count, t.total_mem_bytes, t.laragon_running),
            (8, 150, false)
        );
    }

    #[test]
    fn foreign_listener_is_a_conflict_with_service_name() {
        let snaps = [snap(500, 4, "mysqld.exe", Some(MYSQL80), 0.0, 1)];
        let listeners = HashMap::from([(3306u16, 500u32)]);
        let svc = HashMap::from([(500u32, "MySQL80".to_string())]);
        let t = build_tick(
            &snaps,
            &[input(
                "mysql",
                ServiceState::Stopped,
                &[],
                Some(MYSQLD),
                &[3306],
            )],
            &listeners,
            &svc,
            4,
            false,
            0,
        );
        let s = &t.services[0];
        assert_eq!(
            s.state,
            ServiceState::Stopped,
            "MySQL80 is not our binary, so not external"
        );
        match &s.ports[0] {
            PortStatus::Conflict { port, owner } => {
                assert_eq!(*port, 3306);
                assert_eq!(
                    (owner.pid, owner.name.as_str(), owner.service.as_deref()),
                    (500, "mysqld.exe", Some("MySQL80"))
                );
                assert_eq!(owner.exe.as_deref(), Some(MYSQL80));
            }
            other => panic!("expected conflict, got {other:?}"),
        }
    }

    #[test]
    fn unmanaged_instance_of_our_binary_is_external() {
        let snaps = [snap(
            700,
            4,
            "mysqld.exe",
            Some("c:/LARAGON/bin/mysql/mysql-8.3.0-winx64/bin/mysqld.exe"),
            1.0,
            10,
        )];
        let listeners = HashMap::from([(3306u16, 700u32)]);
        let t = build_tick(
            &snaps,
            &[input(
                "mysql",
                ServiceState::Stopped,
                &[],
                Some(MYSQLD),
                &[3306],
            )],
            &listeners,
            &HashMap::new(),
            4,
            true,
            1_060_000,
        );
        let s = &t.services[0];
        assert_eq!(s.state, ServiceState::External);
        assert_eq!(s.pids, vec![700]);
        assert!(matches!(s.ports[0], PortStatus::Ours { pid: 700, .. }));
        assert_eq!(s.uptime_secs, Some(60));
        assert!(t.laragon_running);
    }

    #[test]
    fn stopped_with_nothing_running_is_free_and_empty() {
        let t = build_tick(
            &[],
            &[input(
                "redis",
                ServiceState::Stopped,
                &[],
                Some("C:\\x\\redis-server.exe"),
                &[6379],
            )],
            &HashMap::new(),
            &HashMap::new(),
            2,
            false,
            5,
        );
        let s = &t.services[0];
        assert_eq!(
            (s.state, s.pids.len(), s.uptime_secs),
            (ServiceState::Stopped, 0, None)
        );
        assert!(matches!(s.ports[0], PortStatus::Free { port: 6379 }));
        assert_eq!(t.total_cpu, 0.0);
    }

    #[test]
    fn real_sampler_sees_this_process() {
        let mut s = Sampler::new().unwrap();
        let _ = s.sample(&[], &HashMap::new(), &HashMap::new(), false);
        let me = std::process::id();
        assert!(s.snapshot().iter().any(|p| p.pid == me));
        assert!(s.cpu_count() >= 1);
    }
}
