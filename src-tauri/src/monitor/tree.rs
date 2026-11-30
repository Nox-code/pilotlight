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
}

/// `roots` plus every transitive child, in discovery order, without duplicates. Roots that are
/// not in `procs` are still returned (they may belong to a job but be unlisted). Cycles (PID
/// reuse) cannot loop forever.
pub fn descendants(roots: &[u32], procs: &[ProcInfo]) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        if p.pid != p.ppid {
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
