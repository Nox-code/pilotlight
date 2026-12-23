//! Pure process-tree helpers.

use std::collections::{HashMap, HashSet};

/// What the tree helpers need to know about a process.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    /// CPU % of the whole machine.
    pub cpu: f32,
    pub mem: u64,
    /// Unix seconds; 0 when it can't be read (another user's or a protected process).
    pub start_secs: u64,
}

/// Whether `child` really was started by `parent`. Windows keeps the parent PID after the parent
/// exits and hands that PID out again, so a process that is older than its "parent" belongs to an
/// earlier owner of the PID. When only the child's start time is hidden the link is refused too:
/// the children of a process we can read are readable, those of a dead system process are not.
pub fn is_child_of(child: &ProcInfo, parent: &ProcInfo) -> bool {
    child.pid != parent.pid && child.ppid == parent.pid && child.start_secs >= parent.start_secs
}

/// `roots` plus every transitive child, in discovery order, without duplicates. Roots that are
/// not in `procs` are still returned (they may belong to a job but be unlisted), without children.
/// Links left over from a reused PID are ignored (see [`is_child_of`]); cycles cannot loop forever.
pub fn descendants(roots: &[u32], procs: &[ProcInfo]) -> Vec<u32> {
    let by_pid: HashMap<u32, &ProcInfo> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        if by_pid.get(&p.ppid).is_some_and(|pp| is_child_of(p, pp)) {
            children.entry(p.ppid).or_default().push(p.pid);
        }
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut out = Vec::new();
    let mut queue: std::collections::VecDeque<u32> = std::collections::VecDeque::new();
    for &r in roots {
        if seen.insert(r) {
            out.push(r);
            queue.push_back(r);
        }
    }
    while let Some(pid) = queue.pop_front() {
        if let Some(kids) = children.get(&pid) {
            for &k in kids {
                if seen.insert(k) {
                    out.push(k);
                    queue.push_back(k);
                }
            }
        }
    }
    out
}

/// Summed CPU % and memory of `pids` (unknown PIDs contribute nothing).
pub fn aggregate(pids: &[u32], procs: &[ProcInfo]) -> (f32, u64) {
    let set: HashSet<u32> = pids.iter().copied().collect();
    procs
        .iter()
        .filter(|p| set.contains(&p.pid))
        .fold((0.0, 0), |(c, m), p| (c + p.cpu, m + p.mem))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, cpu: f32, mem: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            cpu,
            mem,
            start_secs: 1_000,
        }
    }

    fn started(pid: u32, ppid: u32, start_secs: u64) -> ProcInfo {
        ProcInfo {
            start_secs,
            ..p(pid, ppid, 0.0, 0)
        }
    }

    #[test]
    fn collects_children_and_grandchildren() {
        let procs = [
            p(1, 0, 0.0, 0),
            p(10, 1, 1.0, 100),
            p(11, 10, 2.0, 200),
            p(12, 10, 0.5, 50),
            p(20, 1, 9.0, 9),
        ];
        let d = descendants(&[10], &procs);
        assert_eq!(d, vec![10, 11, 12]);
        assert!(!d.contains(&20) && !d.contains(&1));
    }

    #[test]
    fn dedupes_roots_and_survives_cycles() {
        let procs = [p(5, 6, 0.0, 0), p(6, 5, 0.0, 0), p(7, 7, 0.0, 0)];
        assert_eq!(descendants(&[5, 5], &procs), vec![5, 6]);
        assert_eq!(descendants(&[7], &procs), vec![7]);
    }

    #[test]
    fn a_reused_pid_does_not_inherit_the_old_owners_children() {
        // Seen on Windows 11: MariaDB was given PID 1092, the long-gone parent of csrss and wininit,
        // and Monitor showed most of Windows as its children.
        let procs = [
            started(1092, 900, 5_000),  // mysqld, just started
            started(1100, 1092, 100),   // wininit, from boot
            started(1200, 1100, 101),   // services, under wininit
            started(1096, 1092, 0),     // csrss, start time hidden
            started(6000, 1092, 5_000), // real child, same second
            started(6001, 6000, 5_003), // real grandchild
        ];
        assert_eq!(descendants(&[1092], &procs), vec![1092, 6000, 6001]);
    }

    #[test]
    fn children_of_an_unreadable_process_are_kept() {
        let procs = [started(10, 1, 0), started(11, 10, 0), started(12, 10, 50)];
        assert_eq!(descendants(&[10], &procs), vec![10, 11, 12]);
    }

    #[test]
    fn unlisted_root_is_kept() {
        assert_eq!(descendants(&[99], &[]), vec![99]);
    }

    #[test]
    fn aggregates_sums() {
        let procs = [p(10, 1, 1.0, 100), p(11, 10, 2.0, 200), p(20, 1, 9.0, 9)];
        let (cpu, mem) = aggregate(&[10, 11, 404], &procs);
        assert!((cpu - 3.0).abs() < 1e-6);
        assert_eq!(mem, 300);
        assert_eq!(aggregate(&[], &procs), (0.0, 0));
    }
}
