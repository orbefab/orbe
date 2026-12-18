//! What `orbe add --diff`, `orbe update` and `orbe update --diff` print: the files a write would
//! add, remove or change, with a line diff of each text file that changes.

use std::collections::{BTreeMap, BTreeSet};

/// Lines of context around each change.
const CONTEXT: usize = 2;
/// A text file longer than this many lines on either side is named, not diffed line by line,
/// since the table that finds the lines grows with the product of the two lengths.
const MOST_LINES: usize = 4000;

/// The changes from `have` to `want`, two sets of files by their `/` path below `prefix`, such
/// as `parts/led-5mm/`. `theirs` names `want`, such as `0.3.5`. Empty when they are the same.
pub(crate) fn folders(
    prefix: &str,
    have: &BTreeMap<String, Vec<u8>>,
    want: &BTreeMap<String, Vec<u8>>,
    theirs: &str,
) -> Vec<String> {
    let paths: BTreeSet<&String> = have.keys().chain(want.keys()).collect();
    let mut out = Vec::new();
    for path in paths {
        let shown = format!("{prefix}{path}");
        match (have.get(path), want.get(path)) {
            (None, Some(bytes)) => out.push(format!("new {shown}, {}", size(bytes.len()))),
            (Some(_), None) => out.push(format!("removed {shown}")),
            (Some(old), Some(new)) if old != new => out.extend(file(&shown, old, new, theirs)),
            _ => {}
        }
    }
    out
}

/// One file that changes: a unified line diff when both sides are UTF-8 text, else a line that
/// gives both sizes.
pub(crate) fn file(shown: &str, old: &[u8], new: &[u8], theirs: &str) -> Vec<String> {
    let (Ok(old_text), Ok(new_text)) = (std::str::from_utf8(old), std::str::from_utf8(new)) else {
        return vec![format!(
            "changed {shown}, {} to {}",
            size(old.len()),
            size(new.len())
        )];
    };
    let a = lines(old_text);
    let b = lines(new_text);
    if a.len() > MOST_LINES || b.len() > MOST_LINES {
        return vec![format!(
            "changed {shown}, {} lines to {} lines",
            a.len(),
            b.len()
        )];
    }
    let mut out = vec![
        format!("--- {shown} (yours)"),
        format!("+++ {shown} ({theirs})"),
    ];
    out.extend(hunks(&a, &b));
    out
}

/// The lines of `text`, each without its `\n` and with whether it had one, so a file that
/// differs only in its last newline still shows a change. Such a line prints with
/// [`NO_NEWLINE`] after it, as `diff` marks it.
fn lines(text: &str) -> Vec<Line<'_>> {
    text.split_inclusive('\n')
        .map(|line| match line.strip_suffix('\n') {
            Some(line) => (line, true),
            None => (line, false),
        })
        .collect()
}

/// A line and whether a `\n` ends it.
type Line<'a> = (&'a str, bool);

/// The line printed after a line that has no `\n`.
const NO_NEWLINE: &str = "\\ No newline at end of file";

/// A size as a person reads it: bytes below 1 kB, else kB or MB with one decimal.
pub(crate) fn size(bytes: usize) -> String {
    match bytes {
        1 => "1 byte".into(),
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Same,
    Gone,
    Added,
}

/// The unified hunks from `a` to `b`, each with [`CONTEXT`] lines around its changes.
fn hunks(a: &[Line], b: &[Line]) -> Vec<String> {
    let ops = script(a, b);
    // Each op with the line it stands for and its line numbers in `a` and `b`.
    let mut rows = Vec::new();
    let (mut i, mut j) = (0, 0);
    for op in ops {
        match op {
            Op::Same => {
                rows.push((op, a[i], i, j));
                i += 1;
                j += 1;
            }
            Op::Gone => {
                rows.push((op, a[i], i, j));
                i += 1;
            }
            Op::Added => {
                rows.push((op, b[j], i, j));
                j += 1;
            }
        }
    }
    let changed: Vec<usize> = (0..rows.len()).filter(|&k| rows[k].0 != Op::Same).collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < changed.len() {
        let start = changed[at].saturating_sub(CONTEXT);
        let mut end = changed[at] + CONTEXT;
        while at + 1 < changed.len() && changed[at + 1] <= end + CONTEXT + 1 {
            at += 1;
            end = changed[at] + CONTEXT;
        }
        let end = end.min(rows.len() - 1);
        let part = &rows[start..=end];
        let old_count = part.iter().filter(|row| row.0 != Op::Added).count();
        let new_count = part.iter().filter(|row| row.0 != Op::Gone).count();
        let (_, _, old_at, new_at) = part[0];
        out.push(format!(
            "@@ -{} +{} @@",
            range(old_at, old_count),
            range(new_at, new_count)
        ));
        for (op, line, _, _) in part {
            let mark = match op {
                Op::Same => ' ',
                Op::Gone => '-',
                Op::Added => '+',
            };
            out.push(format!("{mark}{}", line.0));
            if !line.1 {
                out.push(NO_NEWLINE.to_string());
            }
        }
        at += 1;
    }
    out
}

/// A hunk's line range: its first line, counted from 1, and its length.
fn range(start: usize, count: usize) -> String {
    if count == 0 {
        format!("{start},0")
    } else {
        format!("{},{count}", start + 1)
    }
}

/// The edit script from `a` to `b` through their longest common run of lines.
fn script(a: &[Line], b: &[Line]) -> Vec<Op> {
    let (n, m) = (a.len(), b.len());
    // `table[i][j]` is the longest common run of `a[i..]` and `b[j..]`.
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push(Op::Same);
            i += 1;
            j += 1;
        } else if i < n && (j == m || table[i + 1][j] >= table[i][j + 1]) {
            // A line gone is printed before the line that takes its place.
            ops.push(Op::Gone);
            i += 1;
        } else {
            ops.push(Op::Added);
            j += 1;
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_line_shows_with_its_context() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let new = "a\nb\nc\nD\ne\nf\ng\n";
        let lines = file("x", old.as_bytes(), new.as_bytes(), "0.2.0");
        assert_eq!(
            lines,
            [
                "--- x (yours)",
                "+++ x (0.2.0)",
                "@@ -2,5 +2,5 @@",
                " b",
                " c",
                "-d",
                "+D",
                " e",
                " f",
            ]
        );
    }

    #[test]
    fn a_change_only_to_the_last_newline_shows() {
        let lines = file("x", b"a\nb\n", b"a\nb", "0.2.0");
        assert_eq!(
            lines,
            [
                "--- x (yours)",
                "+++ x (0.2.0)",
                "@@ -1,2 +1,2 @@",
                " a",
                "-b",
                "+b",
                "\\ No newline at end of file",
            ]
        );
    }

    #[test]
    fn files_that_come_and_go_are_named() {
        let have = BTreeMap::from([
            ("a".to_string(), b"1\n".to_vec()),
            ("b".to_string(), vec![0xff, 0]),
        ]);
        let want = BTreeMap::from([
            ("b".to_string(), vec![0xff, 1, 2]),
            ("c".to_string(), b"x".to_vec()),
        ]);
        assert_eq!(
            folders("parts/p/", &have, &want, "0.1.1"),
            [
                "removed parts/p/a",
                "changed parts/p/b, 2 bytes to 3 bytes",
                "new parts/p/c, 1 byte",
            ]
        );
        assert!(folders("parts/p/", &have, &have, "0.1.1").is_empty());
    }
}
