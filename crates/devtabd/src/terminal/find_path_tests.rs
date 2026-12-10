//! The walk of `find_path` on a tree in memory: no disk, the reads and lookups counted, the clock the source's own.
//! The cases are lines a person sees in a terminal (a transcript of an agent, shell forms, traps), each with what the
//! page would ask (`ask_of`: the text, the starts, the bases, the views — the page's part, written here only to
//! drive the walk) and the path that should come back, and a ceiling of reads and lookups for the hover.

// The cases are unix paths (`/` is a root); on Windows their tests do not run, and the helpers only they use are unused.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use super::find_path::*;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

const HOME: &str = "/Users/Shared/me";
const NNBSP: char = '\u{202f}';

const LIMITS: Limits = Limits {
    readdirs: 16,
    dir_entries: 4096,
    stats: 64,
    ms: 25,
};

/// A tree in memory: folders with their names in order, files, a volume's rules per folder prefix, a delay per call
/// on a clock of its own, and the calls counted.
#[derive(Default)]
struct Mem {
    folders: HashMap<String, Vec<(OsString, bool)>>,
    kinds: HashMap<String, Kind>,
    case_sensitive: bool,
    remote: Vec<PathBuf>,
    delay_ms: u64,
    now_ms: u64,
    lists: u32,
    stats: u32,
}

/// `.` and `..` taken out, as the system does for a path that exists.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl Mem {
    fn key(&self, path: &Path) -> String {
        let text: String = lexical(path).to_string_lossy().nfc().collect();
        if self.case_sensitive {
            text
        } else {
            text.to_lowercase()
        }
    }

    fn new(files: &[&str], case_sensitive: bool) -> Mem {
        let mut m = Mem {
            case_sensitive,
            ..Mem::default()
        };
        for f in files {
            m.add(&PathBuf::from(f), false);
        }
        m
    }

    fn add(&mut self, path: &Path, folder: bool) {
        let key = self.key(path);
        if self.kinds.contains_key(&key) {
            return;
        }
        self.kinds
            .insert(key.clone(), if folder { Kind::Folder } else { Kind::File });
        if folder {
            self.folders.insert(key, Vec::new());
        }
        if let Some(parent) = path.parent() {
            self.add(parent, true);
            let pk = self.key(parent);
            let name = path.file_name().unwrap_or_default().to_os_string();
            self.folders.get_mut(&pk).unwrap().push((name, folder));
        }
    }

    fn tick(&mut self) {
        self.now_ms += self.delay_ms;
    }
}

impl DirSource for Mem {
    fn stat(&mut self, path: &Path) -> Option<Kind> {
        self.stats += 1;
        self.tick();
        self.kinds.get(&self.key(path)).copied()
    }

    fn list(&mut self, dir: &Path, cap: usize) -> Listing {
        self.lists += 1;
        self.tick();
        match self.folders.get(&self.key(dir)) {
            None => Listing::Unreadable,
            Some(names) if names.len() > cap => Listing::TooMany,
            Some(names) => Listing::Entries(
                names
                    .iter()
                    .map(|(name, folder)| Entry {
                        name: name.clone(),
                        folder: Some(*folder),
                    })
                    .collect(),
            ),
        }
    }

    fn volume(&mut self, dir: &Path) -> Volume {
        Volume {
            local: !self.remote.iter().any(|r| dir.starts_with(r)),
            case_sensitive: self.case_sensitive,
        }
    }

    fn elapsed_ms(&mut self) -> u64 {
        self.now_ms
    }
}

/// The tree of the cases under `HOME`.
fn tree() -> Mem {
    let files = [
        "Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png".to_owned(),
        "Desktop/screens/Screenshot 2023-03-09 at 22.33.59.png".to_owned(),
        format!("Desktop/screens/Screenshot 2023-03-10 at 7.05.12{NNBSP}PM.png"),
        "Screen Studio Projects/Demo 1.screenstudio/project.json".to_owned(),
        "Movies/.keep".to_owned(),
        "decoy/report".to_owned(),
        "decoy/report final.pdf".to_owned(),
        "a b.txt".to_owned(),
        "c d.txt".to_owned(),
        "proj/My Notes/todo list.md".to_owned(),
        "proj/My Scripts/run job.py".to_owned(),
        "proj/docs/User Guide.md".to_owned(),
        "proj/src/main.rs".to_owned(),
        "big/file 2999 final.txt".to_owned(),
    ];
    let mut m = Mem::new(&[], false);
    for f in files {
        m.add(&Path::new(HOME).join(f), false);
    }
    for i in 0..5000 {
        m.add(&Path::new(HOME).join(format!("big/file {i:04}.txt")), false);
    }
    m
}

// ---------------------------------------------------------------------------------------------------------------
// The page's part, enough to drive the walk: windows, quotes, starts, views, bases, and which bare starts are worth
// asking about.

fn is_space(c: char) -> bool {
    c.is_whitespace()
}

/// A row and the rows the program wrapped it into by itself (full to 60 % of the width, the next one indented with
/// the word that did not fit): the joined text and the pointer in it.
fn window(
    lines: &[Vec<char>],
    row: usize,
    hover: usize,
    width: Option<usize>,
) -> (Vec<char>, usize) {
    let Some(width) = width else {
        return (lines[row].clone(), hover);
    };
    let trim_end = |l: &[char]| l.len() - l.iter().rev().take_while(|c| is_space(**c)).count();
    let lead = |l: &[char]| l.iter().take_while(|c| is_space(**c)).count();
    let wrapped = |a: &[char], b: &[char]| {
        let head = b[lead(b)..].iter().take_while(|c| !is_space(**c)).count();
        trim_end(a) + 1 + head > width && trim_end(a) * 10 >= width * 6 && head > 0
    };
    let mut first = row;
    while first > 0 && row - first < 3 && wrapped(&lines[first - 1], &lines[first]) {
        first -= 1;
    }
    let mut last = row;
    while last + 1 < lines.len() && last - first < 3 && wrapped(&lines[last], &lines[last + 1]) {
        last += 1;
    }
    if first == last {
        return (lines[row].clone(), hover);
    }
    let mut text = Vec::new();
    let mut at = 0;
    for (r, line) in lines.iter().enumerate().take(last + 1).skip(first) {
        let skip = if r == first { 0 } else { lead(line) };
        if r > first {
            text.push(' ');
        }
        if r == row {
            at = text.len() + hover - skip;
        }
        text.extend_from_slice(&line[skip..trim_end(line)]);
    }
    (text, at)
}

/// The quoted spans around the pointer: their inside.
fn quoted_spans(t: &[char], hover: usize) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for q in ['\'', '"', '`'] {
        let mut open: Option<usize> = None;
        for i in 0..t.len() {
            if t[i] != q || (i > 0 && t[i - 1] == '\\') {
                continue;
            }
            match open {
                None => {
                    if i == 0 || is_space(t[i - 1]) || "([{=:,".contains(t[i - 1]) {
                        open = Some(i);
                    }
                }
                Some(o) => {
                    if o < hover && hover < i {
                        spans.push((o + 1, i));
                    }
                    open = None;
                }
            }
        }
    }
    spans
}

/// Where a line's content begins, after its list marker (a number, a bullet, a glyph of a tree).
fn content_start(t: &[char]) -> usize {
    let spaces = |mut i: usize| {
        while i < t.len() && is_space(t[i]) {
            i += 1;
        }
        i
    };
    let mut i = spaces(0);
    loop {
        let mut k = i;
        while k < t.len() && "⎿│├└─⏺•·*+-".contains(t[k]) {
            k += 1;
        }
        if k == i {
            while k < t.len() && k - i < 3 && t[k].is_ascii_digit() {
                k += 1;
            }
            if k > i && k < t.len() && (t[k] == '.' || t[k] == ')') {
                k += 1;
            } else {
                k = i;
            }
        }
        if k == i
            && t.get(i) == Some(&'[')
            && matches!(t.get(i + 1), Some(' ' | 'x' | 'X'))
            && t.get(i + 2) == Some(&']')
        {
            k = i + 3;
        }
        if k > i && k < t.len() && is_space(t[k]) {
            i = spaces(k);
        } else {
            return i;
        }
    }
}

fn starts_with(t: &[char], i: usize, p: &str) -> bool {
    p.chars().enumerate().all(|(k, c)| t.get(i + k) == Some(&c))
}

/// The starts at or before the pointer: roots nearest first, then quotes, the line's content, up to six words.
fn starts_of(t: &[char], hover: usize, quoted: &[(usize, usize)]) -> Vec<Start> {
    let mut out: Vec<Start> = Vec::new();
    let mut add = |at: usize, kind: StartKind| {
        let same =
            |s: &Start| s.at == at && ((s.kind == StartKind::Root) == (kind == StartKind::Root));
        if at <= hover && !out.iter().any(same) {
            out.push(Start { at, kind });
        }
    };
    for q in quoted {
        add(q.0, StartKind::Quoted);
    }
    let diff = (starts_with(t, 0, "--- ") || starts_with(t, 0, "+++ "))
        && t.get(4).is_some_and(|c| "abciow".contains(*c))
        && t.get(5) == Some(&'/');
    for i in 0..=hover.min(t.len().saturating_sub(1)) {
        let boundary = i == 0 || is_space(t[i - 1]) || "\"'`([<=:{".contains(t[i - 1]);
        if !boundary {
            continue;
        }
        let rooted = starts_with(t, i, "file:///")
            || (t[i] == '/' && t.get(i + 1) != Some(&'/'))
            || starts_with(t, i, "~/")
            || starts_with(t, i, "./")
            || starts_with(t, i, "../");
        if rooted {
            add(i, StartKind::Root);
        }
        if diff && i == 4 {
            add(6, StartKind::Root);
        }
    }
    let content = content_start(t);
    add(content, StartKind::Line);
    let mut words = 0;
    for u in (content..=hover.min(t.len() - 1)).rev() {
        if words == 6 {
            break;
        }
        if !is_space(t[u]) && (u == 0 || is_space(t[u - 1])) {
            add(u, StartKind::Word);
            words += 1;
        }
    }
    let rank = |k: StartKind| match k {
        StartKind::Root => 0,
        StartKind::Quoted => 1,
        StartKind::Style => 2,
        StartKind::Line => 3,
        StartKind::Word => 4,
    };
    out.sort_by(|a, b| rank(a.kind).cmp(&rank(b.kind)).then(b.at.cmp(&a.at)));
    out
}

const TRAIL: &str = ".,;:!?…'\"`)]}>。，、；：！？";

/// The ends after the pointer: each space, a closing quote, the end; with the trailing punctuation and a line
/// suffix taken off.
fn cuts(t: &[char], hover: usize, quoted: &[(usize, usize)]) -> Vec<usize> {
    let mut ends: Vec<usize> = (hover + 1..=t.len())
        .filter(|&i| i == t.len() || is_space(t[i]))
        .collect();
    ends.extend(quoted.iter().map(|q| q.1));
    let strip_suffix =
        |end: usize| (0..end).find(|&k| suffix_at(t, k).is_some_and(|s| k + s.len == end));
    let mut out = Vec::new();
    for end in ends {
        if let Some(k) = strip_suffix(end) {
            out.push(k);
        }
        out.push(end);
        let mut e = end;
        while e > 0 && TRAIL.contains(t[e - 1]) {
            e -= 1;
        }
        if e < end {
            if let Some(k) = strip_suffix(e) {
                out.push(k);
            }
            out.push(e);
        }
    }
    out.retain(|&e| e > hover);
    out
}

/// Whether a bare start is worth asking about: quoted, the whole line's content, or an extension at an end.
fn bare_allowed(start: Start, t: &[char], end: usize) -> bool {
    if start.kind == StartKind::Quoted {
        return true;
    }
    let trimmed = t.len() - t.iter().rev().take_while(|c| is_space(**c)).count();
    if start.kind == StartKind::Line && end + 1 >= trimmed {
        return true;
    }
    let span = &t[start.at..end];
    let dot = span.iter().rposition(|c| *c == '.');
    dot.is_some_and(|d| {
        let ext = &span[d + 1..];
        (1..=10).contains(&ext.len()) && ext.iter().all(char::is_ascii_alphanumeric)
    })
}

/// The `cd` targets in up to 30 rows above: the bases of bare names.
fn bases_of(lines: &[Vec<char>], row: usize, cwd: &Path, home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for r in (row.saturating_sub(30)..row).rev() {
        let l = &lines[r];
        for i in 0..l.len() {
            if !starts_with(l, i, "cd ") || !(i == 0 || " (;&|".contains(l[i - 1])) {
                continue;
            }
            let arg: String = l[i + 3..]
                .iter()
                .take_while(|c| !is_space(**c) && !";&|)".contains(**c))
                .collect();
            let at = if let Some(rest) = arg.strip_prefix("~/") {
                home.join(rest)
            } else if arg.starts_with('/') {
                PathBuf::from(&arg)
            } else {
                cwd.join(&arg)
            };
            if at != cwd && !out.contains(&at) {
                out.push(at);
            }
        }
    }
    out.truncate(3);
    out
}

/// A question as the page would ask it; `None` when the page would not ask at all.
struct Asked {
    text: Vec<char>,
    hover: usize,
    starts: Vec<Start>,
    bases: Vec<(usize, PathBuf)>,
    views: Vec<ViewKind>,
    cwd: PathBuf,
    home: PathBuf,
}

impl Asked {
    fn ask(&self) -> Ask<'_> {
        Ask {
            text: &self.text,
            hover: self.hover,
            starts: &self.starts,
            bases: &self.bases,
            folder: Some(&self.cwd),
            home: &self.home,
            views: &self.views,
        }
    }
}

fn ask_of(c: &Case) -> Option<Asked> {
    ask_in(c, Path::new(HOME))
}

/// The question of a case whose home folder is `home`.
fn ask_in(c: &Case, home: &Path) -> Option<Asked> {
    let lines: Vec<Vec<char>> = c.lines.iter().map(|l| l.chars().collect()).collect();
    let at = c.lines[c.row].find(c.at).expect(c.id);
    let hover = c.lines[c.row][..at].chars().count() + 1;
    let (text, hover) = window(&lines, c.row, hover, c.width);
    let quoted = quoted_spans(&text, hover);
    let ends = cuts(&text, hover, &quoted);
    let starts: Vec<Start> = starts_of(&text, hover, &quoted)
        .into_iter()
        .filter(|s| {
            s.kind == StartKind::Root
                || ends.iter().any(|&e| e > s.at && bare_allowed(*s, &text, e))
        })
        .collect();
    if starts.is_empty() {
        return None;
    }
    let mut views = vec![ViewKind::Plain];
    if text.contains(&'\\') {
        views.push(ViewKind::Unescaped);
    }
    let joined: String = text.iter().collect();
    if joined.contains("file:///") && joined.contains('%') {
        views.push(ViewKind::Percent);
    }
    let cwd = PathBuf::from(c.cwd);
    let bases = bases_of(&lines, c.row, &cwd, home)
        .into_iter()
        .enumerate()
        .collect();
    Some(Asked {
        text,
        hover,
        starts,
        bases,
        views,
        cwd,
        home: home.to_path_buf(),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The cases

struct Case {
    id: &'static str,
    lines: Vec<String>,
    row: usize,
    at: &'static str,
    cwd: &'static str,
    width: Option<usize>,
    expect: Option<String>,
    line: Option<u32>,
    /// The most reads and lookups this hover may cost.
    ops: u32,
}

const PROJ: &str = "/Users/Shared/me/proj";
const SCREENS: &str = "/Users/Shared/me/Desktop/screens";

fn case(
    id: &'static str,
    lines: &[&str],
    at: &'static str,
    expect: Option<&str>,
    ops: u32,
) -> Case {
    Case {
        id,
        lines: lines.iter().map(|l| (*l).to_owned()).collect(),
        row: 0,
        at,
        cwd: PROJ,
        width: None,
        expect: expect.map(str::to_owned),
        line: None,
        ops,
    }
}

impl Case {
    fn row(mut self, row: usize) -> Case {
        self.row = row;
        self
    }
    fn cwd(mut self, cwd: &'static str) -> Case {
        self.cwd = cwd;
        self
    }
    fn line(mut self, line: u32) -> Case {
        self.line = Some(line);
        self
    }
}

#[allow(clippy::too_many_lines)]
fn cases() -> Vec<Case> {
    let shot1 = "/Users/Shared/me/Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png";
    let shot2 = "/Users/Shared/me/Desktop/screens/Screenshot 2023-03-09 at 22.33.59.png";
    let shot3 =
        format!("/Users/Shared/me/Desktop/screens/Screenshot 2023-03-10 at 7.05.12{NNBSP}PM.png");
    let studio = "/Users/Shared/me/Screen Studio Projects";
    let s = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let long_prose = s((0..120)
        .map(|i| {
            if i == 60 {
                "see /Users/Shared/me/nowhere/at all.txt".to_owned()
            } else {
                format!("word{i}")
            }
        })
        .collect::<Vec<_>>()
        .join(" "));
    vec![
        // A transcript of an agent.
        case("abs-line", &[shot1], "19.29", Some(shot1), 2),
        case(
            "abs-line-hover-start",
            &[shot1],
            "Screenshot",
            Some(shot1),
            2,
        ),
        case(
            "list-item",
            &[s(format!("5. {shot2}"))],
            "22.33",
            Some(shot2),
            2,
        ),
        case(
            "list-item-indented",
            &[s(format!("   12. {shot1}"))],
            "at 19",
            Some(shot1),
            2,
        ),
        case(
            "sentence-comma",
            &[s(format!("I saved it to {shot1}, then resized it."))],
            "2023",
            Some(shot1),
            2,
        ),
        case(
            "sentence-period",
            &[s(format!("The newest one is {shot2}."))],
            "22.33",
            Some(shot2),
            2,
        ),
        case(
            "sentence-and",
            &[s(format!(
                "Open {shot1} and compare it with the second one."
            ))],
            "19.29",
            Some(shot1),
            2,
        ),
        case(
            "claude-bash-cd",
            &[
                "⏺ Bash(cd ~/Desktop/screens && ls *.png)",
                "  ⎿  Screenshot 2023-03-03 at 19.29.00.png",
                "     Screenshot 2023-03-09 at 22.33.59.png",
            ],
            "22.33",
            Some(shot2),
            3,
        )
        .row(2),
        case(
            "home-folder-sentence",
            &["Recordings are in ~/Screen Studio Projects and older ones in ~/Movies."],
            "Studio",
            Some(studio),
            2,
        ),
        case(
            "home-folder-alone",
            &["  ~/Screen Studio Projects"],
            "Projects",
            Some(studio),
            2,
        ),
        case(
            "nnbsp-typed-as-space",
            &[s(format!("Found {} too.", shot3.replace(NNBSP, " ")))],
            "7.05",
            Some(&shot3),
            2,
        ),
        // Forms.
        case(
            "single-quotes",
            &[s(format!("open '{studio}/Demo 1.screenstudio'"))],
            "Demo",
            Some(s(format!("{studio}/Demo 1.screenstudio"))),
            3,
        ),
        case(
            "double-quotes",
            &[s(format!("Wrote \"{shot1}\""))],
            "19.29",
            Some(shot1),
            2,
        ),
        case(
            "backslash-escaped",
            &[s(shot1.replace(' ', "\\ "))],
            "19.29",
            Some(shot1),
            3,
        ),
        case(
            "backticks-raw",
            &["Saved `~/Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png` — done"],
            "19.29",
            Some(shot1),
            2,
        ),
        case(
            "file-url-text",
            &[s(format!("file://{}", shot1.replace(' ', "%20")))],
            "19.29",
            Some(shot1),
            3,
        ),
        case(
            "gnu-ls-quoting",
            &["'Screen Studio Projects'   Desktop   Movies"],
            "Studio",
            Some(studio),
            2,
        )
        .cwd(HOME),
        Case {
            width: Some(64),
            ..case(
                "app-wrapped",
                &[
                    "  I put the file at /Users/Shared/me/Desktop/screens/Screenshot 2023-03-03 at",
                    "  19.29.00.png and the rest nearby.",
                ],
                "19.29",
                Some(shot1),
                2,
            )
            .row(1)
        },
        case(
            "two-paths",
            &["cp /Users/Shared/me/a b.txt /Users/Shared/me/c d.txt"],
            "d.txt",
            Some("/Users/Shared/me/c d.txt"),
            2,
        ),
        case(
            "two-paths-first",
            &["cp /Users/Shared/me/a b.txt /Users/Shared/me/c d.txt"],
            "b.txt",
            Some("/Users/Shared/me/a b.txt"),
            2,
        ),
        case(
            "line-col-suffix",
            &["error: /Users/Shared/me/proj/My Notes/todo list.md:12:3: bad heading"],
            "list",
            Some("/Users/Shared/me/proj/My Notes/todo list.md"),
            3,
        )
        .line(12),
        case(
            "python-traceback",
            &["  File \"/Users/Shared/me/proj/My Scripts/run job.py\", line 7, in <module>"],
            "job",
            Some("/Users/Shared/me/proj/My Scripts/run job.py"),
            3,
        )
        .line(7),
        case(
            "git-diff",
            &["--- a/docs/User Guide.md"],
            "Guide",
            Some("/Users/Shared/me/proj/docs/User Guide.md"),
            2,
        ),
        case(
            "relative-after-shell-cd",
            &[
                "me@mac screens % ls -1",
                "Screenshot 2023-03-03 at 19.29.00.png",
            ],
            "19.29",
            Some(shot1),
            2,
        )
        .row(1)
        .cwd(SCREENS),
        case(
            "bare-in-sentence",
            &["I renamed Screenshot 2023-03-03 at 19.29.00.png to keep it."],
            "19.29",
            Some(shot1),
            2,
        )
        .cwd(SCREENS),
        case(
            "ls-columns",
            &["Screenshot 2023-03-03 at 19.29.00.png    Screenshot 2023-03-09 at 22.33.59.png"],
            "22.33",
            Some(shot2),
            2,
        )
        .cwd(SCREENS),
        // Traps.
        case(
            "decoy-shorter-exists",
            &["See /Users/Shared/me/decoy/report final.pdf for details."],
            "final",
            Some("/Users/Shared/me/decoy/report final.pdf"),
            2,
        ),
        case(
            "decoy-hover-first-word",
            &["See /Users/Shared/me/decoy/report final.pdf for details."],
            "report",
            Some("/Users/Shared/me/decoy/report final.pdf"),
            2,
        ),
        case(
            "big-folder",
            &["Wrote /Users/Shared/me/big/file 2999 final.txt"],
            "final",
            Some("/Users/Shared/me/big/file 2999 final.txt"),
            2,
        ),
        case(
            "plain-path-control",
            &["error at src/main.rs:12:5: oops"],
            "main",
            Some("/Users/Shared/me/proj/src/main.rs"),
            3,
        )
        .line(12),
        case(
            "prose-no-path",
            &["Version 1.2.3 is out, see the notes for what changed in the release and why."],
            "1.2",
            None,
            1,
        ),
        case(
            "missing-path",
            &["5. /Users/Shared/me/Desktop/screens/Screenshot 2024-01-01 at 10.00.00.png"],
            "10.00",
            None,
            2,
        ),
        case("long-prose", &[long_prose], "all.txt", None, 2),
    ]
}

fn same_path(a: &Path, b: &str) -> bool {
    let a: String = lexical(a).to_string_lossy().nfc().collect();
    let b: String = b.nfc().collect();
    a == b
}

#[test]
#[cfg(not(windows))]
fn the_cases_find_the_longest_path_that_is_there() {
    let all = cases();
    assert_eq!(all.len(), 33);
    let mut failures = Vec::new();
    for c in &all {
        let mut src = tree();
        let (outcome, counts) = match ask_of(c) {
            Some(asked) => find(&asked.ask(), &LIMITS, &mut src),
            None => (Outcome::Missing, Counts::default()),
        };
        // The source saw exactly what the walk counted.
        assert_eq!(src.stats, counts.stats, "{}", c.id);
        assert_eq!(src.lists, counts.readdirs, "{}", c.id);
        if counts.disk() > c.ops || counts.disk() > 3 {
            failures.push(format!(
                "{}: {} reads and lookups ({counts:?}), at most {}",
                c.id,
                counts.disk(),
                c.ops
            ));
        }
        match (&outcome, &c.expect) {
            (Outcome::Found(hit), Some(expect)) => {
                if !same_path(&hit.path, expect) {
                    failures.push(format!("{}: found {:?}, not {expect}", c.id, hit.path));
                }
                if c.line.is_some() && hit.line != c.line {
                    failures.push(format!("{}: line {:?}, not {:?}", c.id, hit.line, c.line));
                }
            }
            (Outcome::Missing, None) => {}
            (other, expect) => failures.push(format!("{}: {other:?}, expected {expect:?}", c.id)),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The hit of one case.
fn hit_of(id: &str) -> (Hit, Asked) {
    let c = cases().into_iter().find(|c| c.id == id).unwrap();
    let asked = ask_of(&c).unwrap();
    let (outcome, _) = find(&asked.ask(), &LIMITS, &mut tree());
    let Outcome::Found(hit) = outcome else {
        panic!("{id}: {outcome:?}")
    };
    (hit, asked)
}

fn piece(asked: &Asked, hit: &Hit) -> String {
    asked.text[hit.start..hit.end].iter().collect()
}

#[test]
#[cfg(not(windows))]
fn offsets_are_in_the_text_sent() {
    let (hit, asked) = hit_of("sentence-comma");
    assert_eq!(
        piece(&asked, &hit),
        "/Users/Shared/me/Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png"
    );
    assert_eq!(
        (hit.view, hit.base, hit.kind),
        (ViewKind::Plain, None, Kind::File)
    );
    // Escapes are in the piece: the page underlines them too.
    let (hit, asked) = hit_of("backslash-escaped");
    assert_eq!(hit.view, ViewKind::Unescaped);
    assert_eq!((hit.start, hit.end), (0, asked.text.len()));
    // A file address: the whole address, decoded only to look it up.
    let (hit, asked) = hit_of("file-url-text");
    assert_eq!(hit.view, ViewKind::Percent);
    assert_eq!((hit.start, hit.end), (0, asked.text.len()));
    // The suffix is not in the piece; its numbers are told.
    let (hit, asked) = hit_of("line-col-suffix");
    assert!(piece(&asked, &hit).ends_with("todo list.md"));
    assert_eq!((hit.line, hit.column), (Some(12), Some(3)));
    let (hit, asked) = hit_of("python-traceback");
    assert!(piece(&asked, &hit).ends_with("run job.py"));
    assert_eq!((hit.line, hit.column), (Some(7), None));
    // A bare name found in a base names it by its place in the page's list.
    let (hit, _) = hit_of("claude-bash-cd");
    assert_eq!(hit.base, Some(0));
    // A folder.
    let (hit, asked) = hit_of("home-folder-sentence");
    assert_eq!(hit.kind, Kind::Folder);
    assert_eq!(piece(&asked, &hit), "~/Screen Studio Projects");
    // The name on disk has U+202F; the text has a plain space and keeps it.
    let (hit, asked) = hit_of("nnbsp-typed-as-space");
    assert!(piece(&asked, &hit).ends_with("7.05.12 PM.png"));
    assert!(hit.path.to_string_lossy().contains(NNBSP));
}

/// A text with a path from the root, the pointer on its last word.
/// A text with the pointer marked `|`: the text without the mark, and where the mark was.
fn rooted(text: &str) -> (Vec<char>, usize) {
    let hover = text.chars().position(|c| c == '|').expect("a mark");
    (text.chars().filter(|c| *c != '|').collect(), hover)
}

fn find_in(src: &mut Mem, text: &str, limits: &Limits) -> (Outcome, Counts) {
    let (t, hover) = rooted(text);
    let starts = [Start {
        at: t.iter().position(|c| *c == '/').unwrap(),
        kind: StartKind::Root,
    }];
    let ask = Ask {
        text: &t,
        hover,
        starts: &starts,
        bases: &[],
        folder: None,
        home: Path::new(HOME),
        views: &[ViewKind::Plain],
    };
    find(&ask, limits, src)
}

#[test]
#[cfg(not(windows))]
fn a_big_folder_is_looked_up_not_read() {
    // 5 000 names: past the cap the walk reads 4 097 of them and looks up the ends instead.
    let mut src = tree();
    let (outcome, counts) = find_in(
        &mut src,
        "Wrote /Users/Shared/me/big/file 2999 f|inal.txt",
        &LIMITS,
    );
    assert!(matches!(outcome, Outcome::Found(ref h) if h.path.ends_with("file 2999 final.txt")));
    assert_eq!(
        (counts.readdirs, counts.stats, counts.entries),
        (1, 1, 4097)
    );
    // One of the 5 000, under the pointer in a sentence.
    let mut src = tree();
    let (outcome, counts) = find_in(
        &mut src,
        "and /Users/Shared/me/big/file 4|321.txt, then x",
        &LIMITS,
    );
    assert!(
        matches!(outcome, Outcome::Found(ref h) if h.path.ends_with("file 4321.txt")),
        "{outcome:?}"
    );
    // Four ends after the pointer, longest first: the text to the end, to ` x`, to `, then`, to `,`.
    assert_eq!((counts.readdirs, counts.stats), (1, 4), "{counts:?}");
    // 4 096 names are read and compared; 4 097 are not.
    for (names, read) in [(4095_u64, true), (4096, true), (4097, false)] {
        let files: Vec<String> = (0..names).map(|i| format!("/r/many/n {i}.txt")).collect();
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut src = Mem::new(&refs, true);
        let (outcome, counts) = find_in(&mut src, "at /r/many/n 7|.txt now", &LIMITS);
        assert!(matches!(outcome, Outcome::Found(_)), "{names}: {outcome:?}");
        assert_eq!(counts.readdirs, 1, "{names}");
        if read {
            assert_eq!((counts.entries, counts.stats), (names, 1), "{names}");
        } else {
            assert_eq!(counts.entries, 4097, "{names}");
            assert!(counts.stats >= 1, "{names}");
        }
    }
}

#[test]
#[cfg(not(windows))]
fn the_ceilings_hold() {
    // 17 levels, each with a space: the 17th folder is never read.
    let deep = (1..=17).fold(String::new(), |mut d, i| {
        let _ = write!(d, "/l {i}");
        d
    });
    let file = format!("/r{deep}/f x.txt");
    let mut src = Mem::new(&[&file], true);
    let (outcome, counts) = find_in(
        &mut src,
        &format!("see {file}| ok").replacen("f x.txt|", "f x.t|xt", 1),
        &LIMITS,
    );
    assert_eq!(outcome, Outcome::Missing);
    assert_eq!(counts.readdirs, 16);
    assert!(counts.limited);
    assert_eq!(src.lists, 16);
    // 64 lookups at most, on a volume that is only looked up.
    let mut src = Mem::new(&["/srv/x"], true);
    src.remote.push(PathBuf::from("/srv"));
    let words = (0..200).fold(String::new(), |mut d, i| {
        let _ = write!(d, " w{i}");
        d
    });
    let text: Vec<char> = format!("/srv/a{words}").chars().collect();
    let starts = [Start {
        at: 0,
        kind: StartKind::Root,
    }];
    let ask = Ask {
        text: &text,
        hover: 1,
        starts: &starts,
        bases: &[],
        folder: None,
        home: Path::new(HOME),
        views: &[ViewKind::Plain],
    };
    let (outcome, counts) = find(&ask, &LIMITS, &mut src);
    assert_eq!(outcome, Outcome::Missing);
    assert_eq!((counts.stats, counts.readdirs, src.stats), (64, 0, 64));
    assert!(counts.limited);
}

#[test]
#[cfg(not(windows))]
fn a_slow_source_runs_out_of_time() {
    // 10 ms a call on the source's clock: the walk stops past 25 ms and says so.
    let mut src = tree();
    src.delay_ms = 10;
    let c = cases()
        .into_iter()
        .find(|c| c.id == "claude-bash-cd")
        .unwrap();
    let asked = ask_of(&c).unwrap();
    let (outcome, counts) = find(&asked.ask(), &LIMITS, &mut src);
    assert_eq!(outcome, Outcome::TooSlow);
    assert!(counts.disk() <= 3, "{counts:?}");
    // The same within the time.
    let mut src = tree();
    src.delay_ms = 5;
    let (outcome, _) = find(&asked.ask(), &LIMITS, &mut src);
    assert!(matches!(outcome, Outcome::Found(_)), "{outcome:?}");
}

#[test]
#[cfg(not(windows))]
fn a_network_volume_is_only_looked_up() {
    let mut src = tree();
    src.remote.push(PathBuf::from(HOME));
    let (outcome, counts) = find_in(
        &mut src,
        "See /Users/Shared/me/decoy/report f|inal.pdf for details.",
        &LIMITS,
    );
    assert!(
        matches!(outcome, Outcome::Found(ref h) if h.path.ends_with("report final.pdf")),
        "{outcome:?}"
    );
    assert_eq!((counts.readdirs, src.lists), (0, 0));
    // Without reading the folder, a name with U+202F is not found: only a lookup of the text as it is.
    let mut src = tree();
    src.remote.push(PathBuf::from(HOME));
    let (outcome, counts) = find_in(
        &mut src,
        "Found /Users/Shared/me/Desktop/screens/Screenshot 2023-03-10 at 7.05.12 P|M.png too.",
        &LIMITS,
    );
    assert_eq!(outcome, Outcome::Missing);
    assert_eq!(counts.readdirs, 0);
}

#[test]
#[cfg(not(windows))]
fn names_compare_in_nfd_any_space_and_by_the_volume_case() {
    let nfd: String = "/r/café menu.txt".nfd().collect();
    let files = [nfd.as_str(), "/r/Report\u{a0}Final.pdf", "/r/a\u{2009}b.md"];
    // Case-insensitive volume: any case, any space, NFC text against an NFD name.
    let mut src = Mem::new(&files, false);
    for text in [
        "x /r/café m|enu.txt y",
        "x /r/report f|inal.PDF y",
        "x /r/A B|.md y",
    ] {
        let (outcome, counts) = find_in(&mut src, text, &LIMITS);
        assert!(matches!(outcome, Outcome::Found(_)), "{text}: {outcome:?}");
        assert!(counts.disk() <= 2, "{text}: {counts:?}");
    }
    // Case-sensitive volume: the case counts, the space and the normal form do not.
    let mut src = Mem::new(&files, true);
    let (outcome, _) = find_in(&mut src, "x /r/report f|inal.pdf y", &LIMITS);
    assert_eq!(outcome, Outcome::Missing);
    let (outcome, _) = find_in(&mut src, "x /r/Report F|inal.pdf y", &LIMITS);
    let Outcome::Found(hit) = outcome else {
        panic!()
    };
    // The path is the name on disk.
    assert!(hit.path.to_string_lossy().contains('\u{a0}'));
    let (outcome, _) = find_in(&mut src, "x /r/café m|enu.txt y", &LIMITS);
    assert!(matches!(outcome, Outcome::Found(_)));
}

#[test]
#[cfg(not(windows))]
fn percent_decodes_utf8_and_bases_and_folders() {
    let mut src = Mem::new(&["/r/é x.txt", "/w/base one/bare name.md"], true);
    let text: Vec<char> = "file:///r/%C3%A9%20x.txt".chars().collect();
    let starts = [Start {
        at: 0,
        kind: StartKind::Root,
    }];
    let ask = Ask {
        text: &text,
        hover: 12,
        starts: &starts,
        bases: &[],
        folder: None,
        home: Path::new(HOME),
        views: &[ViewKind::Plain, ViewKind::Percent],
    };
    let (outcome, _) = find(&ask, &LIMITS, &mut src);
    assert!(
        matches!(outcome, Outcome::Found(ref h) if h.view == ViewKind::Percent && h.end == text.len()),
        "{outcome:?}"
    );
    // A bare name: no folder of the session and no base — no directory; with a base — found there, by its place.
    let text: Vec<char> = "bare name.md".chars().collect();
    let starts = [Start {
        at: 0,
        kind: StartKind::Line,
    }];
    let mut ask = Ask {
        text: &text,
        hover: 6,
        starts: &starts,
        bases: &[],
        folder: None,
        home: Path::new(HOME),
        views: &[ViewKind::Plain],
    };
    assert_eq!(find(&ask, &LIMITS, &mut src).0, Outcome::NoDirectory);
    let bases = [(2, PathBuf::from("/w/base one"))];
    ask.bases = &bases;
    let (outcome, _) = find(&ask, &LIMITS, &mut src);
    assert!(
        matches!(outcome, Outcome::Found(ref h) if h.base == Some(2)),
        "{outcome:?}"
    );
    // A root start does not take bases.
    let starts = [Start {
        at: 0,
        kind: StartKind::Root,
    }];
    ask.starts = &starts;
    assert_eq!(find(&ask, &LIMITS, &mut src).0, Outcome::NoDirectory);
}

#[test]
fn suffixes_and_ends() {
    let t = |s: &str| s.chars().collect::<Vec<_>>();
    let s = t("a.rs:12:5: x");
    assert_eq!(
        suffix_at(&s, 4),
        Some(Suffix {
            line: 12,
            column: Some(5),
            len: 5
        })
    );
    assert_eq!(
        suffix_at(&t("a(3, 4)"), 1),
        Some(Suffix {
            line: 3,
            column: Some(4),
            len: 6
        })
    );
    assert_eq!(
        suffix_at(&t("a(3)"), 1),
        Some(Suffix {
            line: 3,
            column: None,
            len: 3
        })
    );
    assert_eq!(
        suffix_at(&t("a\", line 9, in"), 1),
        Some(Suffix {
            line: 9,
            column: None,
            len: 9
        })
    );
    assert_eq!(suffix_at(&t("a:0"), 1), None);
    assert_eq!(suffix_at(&t("a(3,x)"), 1), None);
    assert!(ends_at(&t("a.png, then"), 5));
    assert!(ends_at(&t("a.png."), 5));
    assert!(!ends_at(&t("a.png.x"), 5));
    assert!(ends_at(&t("a\u{202f}b"), 1));
    assert!(ends_at(&t("a'"), 1));
}

/// Times of `find` on the disk, printed for the record (`cargo test --release -p devtabd --lib find_path_on_disk --
/// --ignored --nocapture`): the tree of the cases in a temporary folder, read through `FsSource`. Never a check of
/// speed: it checks only that the cases find what they find in memory.
#[test]
#[ignore = "prints timings of the disk"]
#[cfg(not(windows))]
fn find_path_on_disk() {
    use crate::terminal::path_worker::FsSource;
    let dir = std::env::temp_dir().join(format!("devtab-find-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("me");
    // The tree of the cases, and a folder of 4 000 names (under the cap: read and compared).
    let mut files = vec![
        "Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png".to_owned(),
        "Desktop/screens/Screenshot 2023-03-09 at 22.33.59.png".to_owned(),
        format!("Desktop/screens/Screenshot 2023-03-10 at 7.05.12{NNBSP}PM.png"),
        "Screen Studio Projects/Demo 1.screenstudio/project.json".to_owned(),
        "Movies/.keep".to_owned(),
        "decoy/report".to_owned(),
        "decoy/report final.pdf".to_owned(),
        "a b.txt".to_owned(),
        "c d.txt".to_owned(),
        "proj/My Notes/todo list.md".to_owned(),
        "proj/My Scripts/run job.py".to_owned(),
        "proj/docs/User Guide.md".to_owned(),
        "proj/src/main.rs".to_owned(),
        "big/file 2999 final.txt".to_owned(),
    ];
    files.extend((0..5000).map(|i| format!("big/file {i:04}.txt")));
    files.extend((0..4000).map(|i| format!("wide/name {i:04}.txt")));
    for f in &files {
        let path = home.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
    }
    let home_text = home.to_string_lossy().into_owned();
    let leak = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let clock: std::sync::Arc<dyn crate::clock::Clock> =
        std::sync::Arc::new(crate::clock::SystemClock);
    let limits = Limits {
        ms: 10_000,
        ..LIMITS
    };
    let time = |asked: &Asked, runs: usize| -> (Vec<u128>, Outcome) {
        let mut times = Vec::with_capacity(runs);
        let mut last = Outcome::Missing;
        for _ in 0..runs {
            let mut src = FsSource::new(
                clock.clone(),
                crate::terminal::local_path::Resolver::new(Vec::new()),
            );
            let t = std::time::Instant::now();
            let (outcome, _) = find(&asked.ask(), &limits, &mut src);
            times.push(t.elapsed().as_micros());
            last = outcome;
        }
        (times, last)
    };
    let pct = |mut v: Vec<u128>| {
        v.sort_unstable();
        (v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1])
    };
    let mut all = Vec::new();
    let mut found = 0;
    for c in cases() {
        let mut c = c;
        c.lines = c
            .lines
            .iter()
            .map(|l| l.replace(HOME, &home_text))
            .collect();
        c.cwd = leak(c.cwd.replace(HOME, &home_text));
        let Some(asked) = ask_in(&c, &home) else {
            continue;
        };
        let (times, outcome) = time(&asked, 200);
        if matches!(outcome, Outcome::Found(_)) {
            found += 1;
        }
        let (p50, p95, _) = pct(times.clone());
        println!("{:26} p50 {p50:>6} µs  p95 {p95:>6} µs  {outcome:?}", c.id);
        all.extend(times);
    }
    let (p50, p95, max) = pct(all);
    println!(
        "all cases: p50 {p50} µs, p95 {p95} µs, max {max} µs; found {found} of 30 with a path"
    );
    // A folder of 4 000 names, read and compared.
    let text = format!("Wrote {home_text}/wide/name 3999.txt now");
    let c = Case {
        lines: vec![text],
        ..case("wide", &[""], "3999", None, 3)
    };
    let asked = ask_in(&c, &home).unwrap();
    let (times, outcome) = time(&asked, 200);
    let (p50, p95, max) = pct(times);
    println!("4 000 names read: p50 {p50} µs, p95 {p95} µs, max {max} µs  {outcome:?}");
    assert_eq!(found, 30);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn file_addresses_begin_at_the_root_of_each_system() {
    let t = chars("see file:///srv/me/a.png");
    assert_eq!(file_url(&t, 4, false), Some(FileUrl::Path(11)));
    let t = chars("file://localhost/etc/hosts");
    assert_eq!(file_url(&t, 0, false), Some(FileUrl::Path(16)));
    // Another host on unix, or no address: nothing to step over.
    assert_eq!(file_url(&chars("file://server/share/a"), 0, false), None);
    assert_eq!(file_url(&chars("/etc/hosts"), 0, false), None);
    assert_eq!(file_url(&chars("files:///x"), 0, true), None);
    // Windows: the drive after the third `/`, also with localhost and in capitals.
    let t = chars("file:///C:/work/a.png");
    assert_eq!(file_url(&t, 0, true), Some(FileUrl::Path(8)));
    let t = chars("FILE://LocalHost/d:/x");
    assert_eq!(file_url(&t, 0, true), Some(FileUrl::Path(17)));
    // Windows without a drive: the `/` as on unix (no root there, so nothing is found).
    assert_eq!(
        file_url(&chars("file:///etc"), 0, true),
        Some(FileUrl::Path(7))
    );
    // Another host is never a share (specs/terminal/21-links.md): nothing on any system.
    for windows in [false, true] {
        assert_eq!(file_url(&chars("file://server/share/x"), 0, windows), None);
        assert_eq!(
            file_url(&chars("file://192.168.1.2/share/dir/a.txt"), 0, windows),
            None
        );
    }
    assert_eq!(file_url(&chars("file://server/"), 0, true), None);
    assert_eq!(file_url(&chars("file://server"), 0, true), None);
}
