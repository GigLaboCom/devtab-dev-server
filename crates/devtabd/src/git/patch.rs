//! The patch of the chosen hunks of one file, HEAD → disk (§6.1 step 4), without context, on the raw lines of both
//! sides: the removed lines exactly as HEAD has them, the added lines exactly as the disk has them — CRLF, a byte
//! order mark and a last line without a newline (`\ No newline at end of file`) come through as bytes. It is applied
//! with `git apply --cached --unidiff-zero` to the temporary index, which holds HEAD.
//!
//! The hunks are the ones `git.hunks` showed the page (the server's `vcs_line_hunks`, HEAD against the disk, in
//! lines of the text with `\n` line ends): the same line numbers hold for the raw lines as long as no line ends
//! with a lone `\r`, which is refused (`LineEnds`). The `+` positions are recounted from the hunks chosen, so a
//! hunk after a hunk left out lands where it belongs.
//!
//! Adapted from `build_partial_patch` of the `ide-vcs` crate of `OpenIDEA` (`crates/ide-vcs/src/diff.rs`), Apache License 2.0
//! (`licenses/openidea-server/`): the headers, the range notation and the quoting of paths follow it; this version
//! takes the hunks and the raw bytes instead of diffing decoded texts.

use std::fmt::Write as _;

/// One hunk: `old_start`/`old_lines` in HEAD's lines, `start`/`lines` in the disk's, 0-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub old_start: u32,
    pub old_lines: u32,
    pub start: u32,
    pub lines: u32,
}

/// Why no patch was built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// A line ends with a lone `\r`: the hunks' line numbers do not hold for the raw lines.
    LineEnds,
    /// A chosen index is not a hunk, or a hunk lies outside its side.
    BadHunk,
    /// Nothing was chosen.
    Nothing,
}

/// Lines with their terminating `\n` (the last one may lack it).
fn raw_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            out.push(&bytes[start..=i]);
            start = i + 1;
        }
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

fn has_lone_cr(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .enumerate()
        .any(|(i, b)| *b == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
}

fn range_spec(start: u64, count: u32) -> String {
    if count == 1 {
        start.to_string()
    } else {
        format!("{start},{count}")
    }
}

fn push_line(out: &mut Vec<u8>, prefix: u8, line: &[u8]) {
    out.push(prefix);
    out.extend_from_slice(line);
    if !line.ends_with(b"\n") {
        out.extend_from_slice(b"\n\\ No newline at end of file\n");
    }
}

/// C-style quoting of a path in patch headers, as git writes it.
pub fn quote_path(path: &str) -> String {
    let needs = path
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_control() || c == ' ' || c == '\t');
    if !needs {
        return path.to_owned();
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {
                let _ = write!(out, "\\{:03o}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The patch applying the hunks `chosen` (indices into `hunks`) of `new` on top of `old`.
pub fn build(
    path: &str,
    old: &[u8],
    new: &[u8],
    hunks: &[Range],
    chosen: &[usize],
) -> Result<Vec<u8>, PatchError> {
    if chosen.is_empty() {
        return Err(PatchError::Nothing);
    }
    if has_lone_cr(old) || has_lone_cr(new) {
        return Err(PatchError::LineEnds);
    }
    let old_lines = raw_lines(old);
    let new_lines = raw_lines(new);
    let mut order: Vec<usize> = chosen.to_vec();
    order.sort_unstable();
    order.dedup();
    let mut body = Vec::new();
    // The net count of lines the hunks chosen so far added, to place the `+` ranges.
    let mut delta: i64 = 0;
    for idx in order {
        let h = hunks.get(idx).ok_or(PatchError::BadHunk)?;
        let old_end = h.old_start as usize + h.old_lines as usize;
        let new_end = h.start as usize + h.lines as usize;
        if old_end > old_lines.len() || new_end > new_lines.len() {
            return Err(PatchError::BadHunk);
        }
        let old_pos = u64::from(h.old_start) + u64::from(h.old_lines > 0);
        let new_base = i64::from(h.old_start) + delta;
        let new_pos =
            u64::try_from(new_base).map_err(|_| PatchError::BadHunk)? + u64::from(h.lines > 0);
        body.extend_from_slice(
            format!(
                "@@ -{} +{} @@\n",
                range_spec(old_pos, h.old_lines),
                range_spec(new_pos, h.lines)
            )
            .as_bytes(),
        );
        for line in &old_lines[h.old_start as usize..old_end] {
            push_line(&mut body, b'-', line);
        }
        for line in &new_lines[h.start as usize..new_end] {
            push_line(&mut body, b'+', line);
        }
        delta += i64::from(h.lines) - i64::from(h.old_lines);
    }
    let quoted = quote_path(path);
    let mut out =
        format!("diff --git a/{quoted} b/{quoted}\n--- a/{quoted}\n+++ b/{quoted}\n").into_bytes();
    // A quoted path keeps its quotes around the whole `a/…`; git accepts the prefix inside them too.
    if quoted.starts_with('"') {
        let inner = &quoted[1..quoted.len() - 1];
        out = format!(
            "diff --git \"a/{inner}\" \"b/{inner}\"\n--- \"a/{inner}\"\n+++ \"b/{inner}\"\n"
        )
        .into_bytes();
    }
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(old_start: u32, old_lines: u32, start: u32, lines: u32) -> Range {
        Range {
            old_start,
            old_lines,
            start,
            lines,
        }
    }

    #[test]
    fn one_hunk_of_three_with_raw_lines() {
        let old = b"a\nb\nc\nd\n";
        let new = b"a\nx\ny\nb\nC\nd\n";
        // Two lines inserted after a, c replaced.
        let hunks = [r(1, 0, 1, 2), r(2, 1, 4, 1)];
        let p = build("f.txt", old, new, &hunks, &[1]).unwrap();
        assert_eq!(
            String::from_utf8(p).unwrap(),
            "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n@@ -3 +3 @@\n-c\n+C\n"
        );
        let p = build("f.txt", old, new, &hunks, &[0, 1]).unwrap();
        assert!(
            String::from_utf8(p)
                .unwrap()
                .ends_with("@@ -1,0 +2,2 @@\n+x\n+y\n@@ -3 +5 @@\n-c\n+C\n")
        );
    }

    #[test]
    fn crlf_and_a_missing_newline_come_through_as_bytes() {
        let p = build(
            "c.txt",
            b"a\r\nb\r\n",
            b"a\r\nB\r\n",
            &[r(1, 1, 1, 1)],
            &[0],
        )
        .unwrap();
        assert!(p.ends_with(b"@@ -2 +2 @@\n-b\r\n+B\r\n"));
        let p = build("n.txt", b"a\nb", b"a\nb\nc", &[r(1, 1, 1, 2)], &[0]).unwrap();
        assert!(p.ends_with(
            b"-b\n\\ No newline at end of file\n+b\n+c\n\\ No newline at end of file\n"
        ));
    }

    #[test]
    fn refusals() {
        assert_eq!(
            build("f", b"a\rb\n", b"a\n", &[r(0, 1, 0, 1)], &[0]),
            Err(PatchError::LineEnds)
        );
        assert_eq!(
            build("f", b"a\n", b"b\n", &[r(0, 1, 0, 1)], &[3]),
            Err(PatchError::BadHunk)
        );
        assert_eq!(
            build("f", b"a\n", b"b\n", &[r(0, 1, 0, 9)], &[0]),
            Err(PatchError::BadHunk)
        );
        assert_eq!(
            build("f", b"a\n", b"b\n", &[r(0, 1, 0, 1)], &[]),
            Err(PatchError::Nothing)
        );
    }

    #[test]
    fn paths_are_quoted_as_git_quotes_them() {
        assert_eq!(quote_path("plain/ü.txt"), "plain/ü.txt");
        assert_eq!(quote_path("a b"), "\"a b\"");
        assert_eq!(quote_path("t\"q"), "\"t\\\"q\"");
        let p = build("a b", b"x\n", b"y\n", &[r(0, 1, 0, 1)], &[0]).unwrap();
        assert!(p.starts_with(b"diff --git \"a/a b\" \"b/a b\"\n--- \"a/a b\"\n+++ \"b/a b\"\n"));
    }
}
