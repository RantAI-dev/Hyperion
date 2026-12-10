//! A line diff between two prompt templates. No dependency: the longest common subsequence is a
//! few lines of dynamic programming, and a template is small.
use serde::Serialize;

/// One line of the diff: unchanged (`same`), only in the right side (`add`), or only in the left
/// (`del`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub op: &'static str,
    pub text: String,
}

/// The largest LCS table built; past it the diff degrades to "everything removed, everything added"
/// so one huge template cannot exhaust memory.
const MAX_CELLS: usize = 4_000_000;

/// Diffs two texts line by line.
#[must_use]
pub fn diff_lines(from: &str, to: &str) -> Vec<DiffLine> {
    let left: Vec<&str> = from.split('\n').collect();
    let right: Vec<&str> = to.split('\n').collect();
    if left.len().saturating_mul(right.len()) > MAX_CELLS {
        return replace_all(&left, &right);
    }
    let rows = left.len() + 1;
    let columns = right.len() + 1;
    let mut table = vec![vec![0_u32; columns]; rows];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            let value = if left.get(i) == right.get(j) {
                cell(&table, i + 1, j + 1).saturating_add(1)
            } else {
                cell(&table, i + 1, j).max(cell(&table, i, j + 1))
            };
            set(&mut table, i, j, value);
        }
    }

    let mut lines = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left.get(i) == right.get(j) {
            lines.push(same(left.get(i)));
            i += 1;
            j += 1;
        } else if cell(&table, i + 1, j) >= cell(&table, i, j + 1) {
            lines.push(removed(left.get(i)));
            i += 1;
        } else {
            lines.push(added(right.get(j)));
            j += 1;
        }
    }
    while i < left.len() {
        lines.push(removed(left.get(i)));
        i += 1;
    }
    while j < right.len() {
        lines.push(added(right.get(j)));
        j += 1;
    }
    lines
}

fn cell(table: &[Vec<u32>], i: usize, j: usize) -> u32 {
    table
        .get(i)
        .and_then(|row| row.get(j))
        .copied()
        .unwrap_or_default()
}

fn set(table: &mut [Vec<u32>], i: usize, j: usize, value: u32) {
    if let Some(row) = table.get_mut(i)
        && let Some(slot) = row.get_mut(j)
    {
        *slot = value;
    }
}

fn replace_all(left: &[&str], right: &[&str]) -> Vec<DiffLine> {
    left.iter()
        .map(|line| removed(Some(line)))
        .chain(right.iter().map(|line| added(Some(line))))
        .collect()
}

fn same(line: Option<&&str>) -> DiffLine {
    DiffLine {
        op: "same",
        text: line.map_or_else(String::new, |text| (*text).to_owned()),
    }
}

fn removed(line: Option<&&str>) -> DiffLine {
    DiffLine {
        op: "del",
        text: line.map_or_else(String::new, |text| (*text).to_owned()),
    }
}

fn added(line: Option<&&str>) -> DiffLine {
    DiffLine {
        op: "add",
        text: line.map_or_else(String::new, |text| (*text).to_owned()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, reason = "tests")]
    use super::*;

    #[test]
    fn identical_text_is_all_same() {
        let lines = diff_lines("one\ntwo", "one\ntwo");
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.op == "same"));
    }

    #[test]
    fn a_changed_line_is_one_del_and_one_add() {
        let lines = diff_lines("one\ntwo\nthree", "one\nTWO\nthree");
        let ops: Vec<&str> = lines.iter().map(|line| line.op).collect();
        assert_eq!(ops, vec!["same", "del", "add", "same"]);
        assert_eq!(lines[1].text, "two");
        assert_eq!(lines[2].text, "TWO");
    }

    #[test]
    fn an_inserted_line_is_only_added() {
        let lines = diff_lines("a\nc", "a\nb\nc");
        let ops: Vec<&str> = lines.iter().map(|line| line.op).collect();
        assert_eq!(ops, vec!["same", "add", "same"]);
        assert_eq!(lines[1].text, "b");
    }

    #[test]
    fn a_removed_line_is_only_deleted() {
        let lines = diff_lines("a\nb\nc", "a\nc");
        let ops: Vec<&str> = lines.iter().map(|line| line.op).collect();
        assert_eq!(ops, vec!["same", "del", "same"]);
    }
}
