//! TCP listener enumeration (IPv4 + IPv6) with owning PIDs.

use std::collections::HashMap;
use std::ffi::c_void;

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

/// Port from a `dwLocalPort` field: network byte order in the low 16 bits.
pub fn port_from_dw(dw: u32) -> u16 {
    u16::from_be((dw & 0xFFFF) as u16)
}

/// Fetches the raw listener table for one address family (a buffer of 8-byte aligned words).
fn fetch_table(family: u32) -> Option<Vec<u64>> {
    let mut size: u32 = 0;
    let mut buf: Vec<u64> = Vec::new();
    // Retry: the table can grow between the sizing call and the real call.
    for _ in 0..5 {
        let ptr = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr() as *mut c_void
        };
        // SAFETY: `ptr` is null (sizing) or points to a buffer of at least `size` bytes.
        let rc = unsafe {
            GetExtendedTcpTable(ptr, &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        match rc {
            0 if buf.is_empty() => return None, // nothing was ever allocated: no table
            0 => return Some(buf),
            122 => buf = vec![0u64; (size as usize).div_ceil(8) + 8], // ERROR_INSUFFICIENT_BUFFER
            _ => return None,
        }
    }
    None
}

/// Rows that really fit in `buf_bytes` after the 4-byte count, whatever `claimed` says.
pub fn bounded_rows(claimed: usize, buf_bytes: usize, row_size: usize) -> usize {
    claimed.min(buf_bytes.saturating_sub(4) / row_size.max(1))
}

/// Listening TCP ports (v4 and v6) mapped to the owning PID. If several PIDs share a port the
/// first one seen wins (IPv4 before IPv6).
pub fn listeners() -> HashMap<u16, u32> {
    let mut out = HashMap::new();

    if let Some(buf) = fetch_table(AF_INET) {
        // SAFETY: the OS filled `buf` with a MIB_TCPTABLE_OWNER_PID: a u32 count then `count` rows.
        unsafe {
            let base = buf.as_ptr() as *const u8;
            let n = bounded_rows(
                *(base as *const u32) as usize,
                buf.len() * 8,
                std::mem::size_of::<MIB_TCPROW_OWNER_PID>(),
            );
            let rows = base.add(4) as *const MIB_TCPROW_OWNER_PID;
            for i in 0..n {
                let row = std::ptr::read_unaligned(rows.add(i));
                out.entry(port_from_dw(row.dwLocalPort))
                    .or_insert(row.dwOwningPid);
            }
        }
    }
    if let Some(buf) = fetch_table(AF_INET6) {
        // SAFETY: as above for MIB_TCP6TABLE_OWNER_PID.
        unsafe {
            let base = buf.as_ptr() as *const u8;
            let n = bounded_rows(
                *(base as *const u32) as usize,
                buf.len() * 8,
                std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>(),
            );
            let rows = base.add(4) as *const MIB_TCP6ROW_OWNER_PID;
            for i in 0..n {
                let row = std::ptr::read_unaligned(rows.add(i));
                out.entry(port_from_dw(row.dwLocalPort))
                    .or_insert(row.dwOwningPid);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn row_count_never_exceeds_the_buffer() {
        assert_eq!(bounded_rows(3, 4 + 3 * 24, 24), 3);
        assert_eq!(bounded_rows(1_000_000, 4 + 2 * 24 + 5, 24), 2);
        assert_eq!(bounded_rows(5, 0, 24), 0);
        assert_eq!(bounded_rows(5, 3, 24), 0);
    }

    #[test]
    fn port_from_dw_swaps_bytes() {
        assert_eq!(port_from_dw(0x5000), 80);
        assert_eq!(port_from_dw(0xEA0C), 3306);
        assert_eq!(port_from_dw(0xFFFF_5000), 80);
    }

    #[test]
    fn our_listener_is_owned_by_our_pid() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let map = listeners();
        assert_eq!(map.get(&port), Some(&std::process::id()));
    }
}
