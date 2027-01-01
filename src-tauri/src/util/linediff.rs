//! A line diff for comparing a config file with one of its backups (pure, no dependency).

/// One line of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
}

/// Above this many cells in the table the middle of the files is shown as all removed then all
/// added, rather than spending memory on an exact diff of two very large files.
const MAX_CELLS: usize = 4_000_000;

/// Whether the two texts end their lines differently (CRLF in one, LF in the other).
pub fn line_endings_differ(old: &str, new: &str) -> bool {
    old.contains("\r\n") != new.contains("\r\n")
}

/// The lines that changed between `old` and `new`, in order. Line endings are ignored (see
/// [`line_endings_differ`]); common lines at the start and end are kept without a table.
pub fn diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().map(|l| l.trim_end_matches('\r')).collect();
    let b: Vec<&str> = new.lines().map(|l| l.trim_end_matches('\r')).collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (am, bm) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);

    let mut out: Vec<DiffLine> = a[..prefix]
        .iter()
        .map(|l| DiffLine::Same((*l).to_string()))
        .collect();
    out.extend(middle(am, bm));
    out.extend(
        a[a.len() - suffix..]
            .iter()
            .map(|l| DiffLine::Same((*l).to_string())),
    );
    out
}

/// The changed middle: an LCS table over the lines, walked back into removals and additions.
fn middle(a: &[&str], b: &[&str]) -> Vec<DiffLine> {
    if a.is_empty() || b.is_empty() {
        return a
            .iter()
            .map(|l| DiffLine::Removed((*l).to_string()))
            .chain(b.iter().map(|l| DiffLine::Added((*l).to_string())))
            .collect();
    }
    if a.len().saturating_mul(b.len()) > MAX_CELLS {
        return a
            .iter()
            .map(|l| DiffLine::Removed((*l).to_string()))
            .chain(b.iter().map(|l| DiffLine::Added((*l).to_string())))
            .collect();
    }
    let (n, m) = (a.len(), b.len());
    // lcs[i][j] = length of the common run of a[i..] and b[j..]
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(DiffLine::Same(a[i].to_string()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(DiffLine::Removed(a[i].to_string()));
            i += 1;
        } else {
            out.push(DiffLine::Added(b[j].to_string()));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| DiffLine::Removed((*l).to_string())));
    out.extend(b[j..].iter().map(|l| DiffLine::Added((*l).to_string())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> DiffLine {
        DiffLine::Same(x.into())
    }
    fn r(x: &str) -> DiffLine {
        DiffLine::Removed(x.into())
    }
    fn a(x: &str) -> DiffLine {
        DiffLine::Added(x.into())
    }

    #[test]
    fn identical_texts_are_all_same() {
        assert_eq!(diff("a\nb", "a\nb"), vec![s("a"), s("b")]);
        assert_eq!(diff("", ""), Vec::<DiffLine>::new());
    }

    #[test]
    fn one_changed_line() {
        assert_eq!(
            diff("a\nold\nc", "a\nnew\nc"),
            vec![s("a"), r("old"), a("new"), s("c")]
        );
    }

    #[test]
    fn inserts_and_deletes_in_the_middle() {
        assert_eq!(
            diff("a\nb\nc\nd", "a\nx\nb\nd\ny"),
            vec![s("a"), a("x"), s("b"), r("c"), s("d"), a("y")]
        );
    }

    #[test]
    fn crlf_is_not_a_change_but_is_reported_separately() {
        assert_eq!(diff("a\r\nb\r\n", "a\nb\n"), vec![s("a"), s("b")]);
        assert!(line_endings_differ("a\r\nb", "a\nb"));
        assert!(!line_endings_differ("a\r\nb", "x\r\ny"));
        assert!(!line_endings_differ("a\nb", "x\ny"));
    }

    #[test]
    fn a_huge_middle_is_shown_whole_instead_of_tabulated() {
        let old: String = (0..3000).map(|i| format!("old {i}\n")).collect();
        let new: String = (0..3000).map(|i| format!("new {i}\n")).collect();
        let d = diff(&old, &new);
        assert_eq!(d.len(), 6000);
        assert!(matches!(d[0], DiffLine::Removed(_)) && matches!(d[5999], DiffLine::Added(_)));
    }
}
