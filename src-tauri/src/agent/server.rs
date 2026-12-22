//! The running app's side: accepts one-line requests on 127.0.0.1 while agent access is on.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::Manager;

use super::{endpoint_file, tools, Endpoint, Reply, Request};
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

const MAX_REQUEST: u64 = 64 * 1024;
const MAX_AT_ONCE: usize = 8;

struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Running {
    fn end(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // the thread is waiting for a connection: give it one
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// Starts or stops listening to match the setting.
pub fn sync(app: &tauri::AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let home = state.paths.home.clone();
    if !state.with_cfg(|c| c.prefs.agent_access) {
        stop(&home);
        return Ok(());
    }
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if running.is_some() {
        return Ok(());
    }
    let handle = app.clone();
    *running = Some(start(&home, move |req| {
        let state = handle.state::<AppState>();
        // checked per call too, so nothing answers once the setting is off
        if !state.with_cfg(|c| c.prefs.agent_access) {
            return Reply::Error("Agent access is off in Pilotlight's settings.".into());
        }
        log::info!("agent: {} read {}", client_name(&req.client), req.tool);
        match tools::call(&state, &req.tool, &req.args) {
            Ok(text) => Reply::Ok(text),
            Err(e) => Reply::Error(e.to_string()),
        }
    })?);
    Ok(())
}

/// Stops listening and removes `agent.json`.
pub fn stop(home: &Path) {
    let was = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(r) = was {
        r.end();
    }
    let _ = std::fs::remove_file(endpoint_file(home));
}

/// The client's name as it may appear in the log: one short line.
fn client_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    if n.is_empty() {
        "an agent".into()
    } else {
        n
    }
}

/// Writes `path` so only this Windows user can read it: a portable Pilotlight's folder may be open to
/// every account on the PC. The token goes in after the file is locked down.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, b"")?;
    if let Err(e) = crate::util::win::only_this_user(&tmp) {
        // a USB stick's FAT has no permissions to set
        log::warn!("cannot limit who reads {}: {e}", path.display());
    }
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn new_token() -> CmdResult<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| CmdError::Io(format!("no random numbers: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Compares every byte whatever the first difference is.
fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn start(
    home: &Path,
    answer: impl Fn(Request) -> Reply + Send + Sync + 'static,
) -> CmdResult<Running> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token()?;
    let file = serde_json::to_vec(&Endpoint {
        port,
        token: token.clone(),
    })
    .map_err(|e| CmdError::Io(e.to_string()))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let answer = Arc::new(answer);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("pilotlight-agent".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                if open.fetch_add(1, Ordering::SeqCst) >= MAX_AT_ONCE {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue; // dropped: the agent is told to try again
                }
                let (answer, slot, token) = (answer.clone(), Slot(open.clone()), token.clone());
                let _ = std::thread::Builder::new()
                    .name("pilotlight-agent-call".into())
                    .spawn(move || {
                        let _slot = slot;
                        let _ = serve(conn, &token, &*answer);
                    });
            }
        })?;
    let running = Running { port, stop };
    if let Err(e) = write_private(&endpoint_file(home), &file) {
        running.end();
        return Err(e.into());
    }
    Ok(running)
}

/// One of the calls allowed at a time; given back when the call ends, however it ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Answers one request. Anything that isn't a request with the right token is hung up on.
fn serve(conn: TcpStream, token: &str, answer: &dyn Fn(Request) -> Reply) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(5)))?;
    conn.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new((&conn).take(MAX_REQUEST)).read_line(&mut line)?;
    let Ok(req) = serde_json::from_str::<Request>(&line) else {
        return Ok(());
    };
    if !same_token(&req.token, token) {
        return Ok(());
    }
    let mut out = serde_json::to_vec(&answer(req))?;
    out.push(b'\n');
    (&conn).write_all(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::mcp::ask;

    #[test]
    fn answers_the_token_holder_only() {
        let home = tempfile::tempdir().unwrap();
        let r = start(home.path(), |req| {
            Reply::Ok(format!("{} {}", req.tool, req.args))
        })
        .unwrap();
        let args = serde_json::json!({ "a": 1 });
        assert_eq!(
            ask(home.path(), "status", &args, "t"),
            Reply::Ok("status {\"a\":1}".into())
        );

        // a wrong token, and a browser's request, get nothing back
        for sent in [
            "{\"token\":\"x\",\"tool\":\"status\"}\n",
            "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n",
        ] {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, r.port)).unwrap();
            c.write_all(sent.as_bytes()).unwrap();
            let mut got = Vec::new();
            let _ = c.read_to_end(&mut got); // may end in a reset
            assert!(got.is_empty(), "{sent}");
        }
        r.end();
    }

    #[test]
    fn tokens_differ_and_compare() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 64);
        assert!(same_token(&a, &a) && !same_token(&a, &b) && !same_token(&a, ""));
    }

    #[test]
    fn a_client_name_is_one_short_line() {
        assert_eq!(client_name("a\r\nb"), "ab");
        assert_eq!(client_name(""), "an agent");
        assert_eq!(client_name(&"x".repeat(99)).len(), 40);
    }
}
