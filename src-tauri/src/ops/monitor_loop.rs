//! The 1 s monitor thread: detect crashed services, sample processes/ports, emit `monitor://tick`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::monitor::sampler::{SampleInput, Sampler};
use crate::services::guard;
use crate::state::AppState;
use crate::types::ServiceState;
use crate::{ports, winsvc};

/// How long the Windows-service PID map is reused between refreshes.
const SERVICE_PIDS_TTL: Duration = Duration::from_secs(10);

/// Builds sampler inputs from the cached entries plus what the supervisor manages (pure).
pub fn build_inputs(
    entries: &[crate::services::manifest::ServiceEntry],
    managed: &[crate::services::supervisor::Managed],
) -> Vec<SampleInput> {
    let by_name: HashMap<&str, &crate::services::supervisor::Managed> =
        managed.iter().map(|m| (m.name.as_str(), m)).collect();
    entries
        .iter()
        .map(|e| {
            let m = by_name.get(e.info.name.as_str());
            SampleInput {
                name: e.info.name.clone(),
                state: m.map_or(ServiceState::Stopped, |m| m.state),
                pids: m.map(|m| m.pids.clone()).unwrap_or_default(),
                bin: e.info.bin.clone(),
                ports: e
                    .info
                    .port
                    .into_iter()
                    .chain(e.info.extra_ports.iter().copied())
                    .collect(),
                started_at_ms: m.and_then(|m| m.started_at),
            }
        })
        .collect()
}

/// Tells the UI (toast) and, when Pilotlight is hidden or minimised, Windows (notification) that
/// running services died.
fn report_crashes(app: &AppHandle, state: &AppState, names: &[String]) {
    let stopped: Vec<(String, Option<String>)> = names
        .iter()
        .map(|n| (n.clone(), state.supervisor.status(n).last_error))
        .collect();
    report_stopped(app, state, &stopped);
}

/// [`report_crashes`] for `(name, why)` pairs, when the reason is already known.
pub fn report_stopped(app: &AppHandle, state: &AppState, stopped: &[(String, Option<String>)]) {
    use tauri_plugin_notification::NotificationExt;
    let entries = state.entries();
    let crashes: Vec<crate::types::CrashNotice> = stopped
        .iter()
        .map(|(n, error)| crate::types::CrashNotice {
            name: n.clone(),
            label: entries
                .iter()
                .find(|e| &e.info.name == n)
                .map(|e| e.info.label.clone())
                .or_else(|| crate::ops::site_procs::label_of(state, n))
                .or_else(|| crate::ops::share::label_of(n))
                .unwrap_or_else(|| n.clone()),
            error: error.clone(),
        })
        .collect();
    let _ = app.emit("services://crashed", &crashes);
    let hidden = app
        .get_webview_window("main")
        .is_none_or(|w| !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false));
    if hidden && state.cfg().prefs.notify_crash {
        for c in &crashes {
            let _ = app
                .notification()
                .builder()
                .title(format!("{} stopped unexpectedly", c.label))
                .body(
                    c.error
                        .clone()
                        .unwrap_or_else(|| "Open Pilotlight to see its log.".into()),
                )
                .show();
        }
    }
}

/// Starts the loop on its own thread. The supervisor's change callback already emits
/// `services://changed`, so `poll_exits` needs no extra event here.
pub fn spawn(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("pilotlight-monitor".into())
        .spawn(move || {
            let mut sampler = match Sampler::new() {
                Ok(s) => s,
                Err(e) => {
                    log::error!("monitor disabled: {e}");
                    return;
                }
            };
            // enumerating Windows services is comparatively costly: refresh it every ~10 s
            let mut service_pids: HashMap<u32, String> = HashMap::new();
            let mut services_at: Option<Instant> = None;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let state = app.state::<AppState>();
                let crashed = state.supervisor.poll_exits();
                if !crashed.is_empty() {
                    report_crashes(&app, &state, &crashed);
                }

                if services_at.is_none_or(|t| t.elapsed() >= SERVICE_PIDS_TTL) {
                    service_pids = winsvc::service_pids();
                    services_at = Some(Instant::now());
                }

                let inputs = build_inputs(&state.entries(), &state.supervisor.managed());
                // laragon.exe is only looked for when the guard applies (laragon mode)
                let laragon = guard::guard_applies(state.mode()) && guard::laragon_running();
                let tick = sampler.sample(&inputs, &ports::listeners(), &service_pids, laragon);
                let _ = app.emit("monitor://tick", tick);
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start the monitor thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::manifest::ServiceEntry;
    use crate::services::supervisor::Managed;
    use crate::types::{HealthKind, ServiceInfo};

    fn entry(name: &str, port: Option<u16>, extra: &[u16]) -> ServiceEntry {
        ServiceEntry {
            info: ServiceInfo {
                name: name.into(),
                label: name.into(),
                enabled: true,
                order: 0,
                version: None,
                versions: vec![],
                bin: Some(format!("C:/x/{name}.exe")),
                main_config: None,
                open_url: None,
                open_label: None,
                port,
                extra_ports: extra.to_vec(),
                health: HealthKind::Process,
                logs: vec![],
                manifest_path: String::new(),
                error: None,
            },
            resolved: None,
        }
    }

    #[test]
    fn inputs_merge_entries_with_managed_state() {
        let managed = [Managed {
            name: "a".into(),
            state: ServiceState::Running,
            root_pid: Some(5),
            pids: vec![5, 6],
            started_at: Some(9),
        }];
        let inputs = build_inputs(
            &[entry("a", Some(80), &[443]), entry("b", None, &[])],
            &managed,
        );
        assert_eq!(
            (
                inputs[0].state,
                inputs[0].pids.clone(),
                inputs[0].ports.clone(),
                inputs[0].started_at_ms
            ),
            (ServiceState::Running, vec![5, 6], vec![80, 443], Some(9))
        );
        assert_eq!(
            (inputs[1].state, inputs[1].pids.len(), inputs[1].ports.len()),
            (ServiceState::Stopped, 0, 0)
        );
    }
}
