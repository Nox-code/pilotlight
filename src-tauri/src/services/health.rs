//! Health probes. tcp: can we connect; http: does anything answer with an `HTTP/` status line;
//! process: handled by the supervisor (the child is alive). The supervisor also checks that the
//! listener on the port belongs to the service's own job before it counts an answer.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);

fn connect(port: u16) -> Option<TcpStream> {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        CONNECT_TIMEOUT,
    )
    .ok()
}

/// True if 127.0.0.1:`port` accepts a connection within 300 ms.
pub fn tcp(port: u16) -> bool {
    connect(port).is_some()
}

/// Sends `GET <path> HTTP/1.0`; any `HTTP/` status line (even 404/500) counts as healthy.
pub fn http(port: u16, path: &str) -> bool {
    let Some(mut s) = connect(port) else {
        return false;
    };
    let timeout = Some(Duration::from_millis(800));
    let _ = s.set_read_timeout(timeout);
    let _ = s.set_write_timeout(timeout);
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nUser-Agent: pilotlight\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 5];
    let mut got = 0;
    while got < buf.len() {
        match s.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    got == buf.len() && &buf == b"HTTP/"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn tcp_detects_listener() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(tcp(port));
        drop(l);
        assert!(!tcp(port));
    }

    #[test]
    fn http_accepts_any_status_line() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for reply in ["HTTP/1.1 404 Not Found\r\n\r\n", "SSH-2.0-nope\r\n"] {
                let (mut c, _) = l.accept().unwrap();
                let mut tmp = [0u8; 256];
                let _ = c.read(&mut tmp);
                let _ = c.write_all(reply.as_bytes());
            }
        });
        assert!(http(port, "/"));
        assert!(!http(port, "/"));
        t.join().unwrap();
    }
}
