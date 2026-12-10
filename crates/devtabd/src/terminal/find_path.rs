//! Finding a path with spaces in a terminal's output (`terminal.findPath`): the page sends the text under the
//! pointer, where a path may start (`Start`) and the folders a bare name may be in; the companion walks the folders
//! from each start and matches the names in each folder against the text, so that the longest path that is there
//! and covers the pointer wins — `report final.pdf` over `report`, a name with U+202F before `PM` read on the screen
//! as a plain space.
//!
//! The walk reads the disk only through `DirSource` (`FsSource` in `api::terminal`, an in-memory tree in the tests):
//! a piece of the text with no space up to its next `/` is gone down without reading the folder; a folder is read
//! only where a space comes before the next `/`, at most `Limits::readdirs` of them, each of at most
//! `Limits::dir_entries` names (a bigger folder, or one on a network or removable volume, is never read: the text
//! up to each end after the pointer is looked up instead, longest first, at most `Limits::stats` lookups in all),
//! and the whole walk stops after `Limits::ms` of the source's clock. Names are compared in NFD, any white space
//! equal to any other, without case where the volume has none. Nothing read here leaves the companion but the
//! place of the path in the text: the method answers offsets, never a name or a path.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use unicode_normalization::UnicodeNormalization;

/// What a path is, its links followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A device, a socket, a pipe: never an answer.
    Other,
}

/// A name in a folder.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: OsString,
    /// Whether it is a folder, as the listing told (`None`: not told, or a link: looked up when it matters).
    pub folder: Option<bool>,
}

/// What reading a folder gave.
#[derive(Debug, Clone)]
pub enum Listing {
    Entries(Vec<Entry>),
    /// More names than the cap: not compared, the ends are looked up instead.
    TooMany,
    Unreadable,
}

/// What the walk needs to know of the volume a folder is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// A local, fixed volume: its folders may be read. A network or removable one (or one the system could not
    /// tell) is only looked up name by name.
    pub local: bool,
    pub case_sensitive: bool,
}

/// The disk as the walk sees it.
pub trait DirSource {
    /// What `path` is, its links followed; `None` when it is not there.
    fn stat(&mut self, path: &Path) -> Option<Kind>;
    /// The names in `dir`, reading at most `cap + 1` of them (`Listing::TooMany` past `cap`).
    fn list(&mut self, dir: &Path, cap: usize) -> Listing;
    fn volume(&mut self, dir: &Path) -> Volume;
    /// Milliseconds since the walk began, on the source's own clock.
    fn elapsed_ms(&mut self) -> u64;
}

/// How a start was found by the page; the companion treats them alike but for `Root`, whose relative text is taken
/// from the session's folder only (a bare start is also tried from each base).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StartKind {
    Root,
    Quoted,
    Line,
    Word,
    Style,
}

/// Where a path may start in the text, in characters (Unicode scalar values), at or before the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub at: usize,
    pub kind: StartKind,
}

/// A way of reading the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewKind {
    /// As printed.
    Plain,
    /// Without shell escapes: `\ ` is a space, `\(` a parenthesis.
    Unescaped,
    /// `%XX` decoded as UTF-8 (a `file://` address).
    Percent,
}

/// One question.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub text: &'a [char],
    pub hover: usize,
    pub starts: &'a [Start],
    /// The bases that were found, each with its place in the page's list.
    pub bases: &'a [(usize, PathBuf)],
    /// The folder of the session's program in front.
    pub folder: Option<&'a Path>,
    pub home: &'a Path,
    pub views: &'a [ViewKind],
}

/// The ceilings of one walk (`limits.terminalPath*`).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub readdirs: u32,
    pub dir_entries: usize,
    pub stats: u32,
    pub ms: u64,
}

/// A path found in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The path without its line suffix and trailing punctuation: `[start, end)` in the text's characters.
    pub start: usize,
    pub end: usize,
    /// Joined from its folder with the names as they are on disk (not canonical).
    pub path: PathBuf,
    pub kind: Kind,
    /// The base it was found in (its place in the page's list), `None` for a rooted path or the session's folder.
    pub base: Option<usize>,
    pub view: ViewKind,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Found(Hit),
    Missing,
    /// A relative start, and neither the session's folder nor a base to take it from.
    NoDirectory,
    /// The time ran out.
    TooSlow,
}

/// What one walk cost the disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub readdirs: u32,
    pub stats: u32,
    /// Names read in all folders.
    pub entries: u64,
    /// Questions about volumes (one per folder read).
    pub volumes: u32,
    /// Whether a ceiling of reads or lookups stopped a branch.
    pub limited: bool,
}

impl Counts {
    /// Reads and lookups of the disk (volumes apart).
    pub fn disk(&self) -> u32 {
        self.readdirs + self.stats
    }
}

/// Finds the path the pointer is on: views in their order, starts in theirs, for each the session's folder then
/// the bases; the first path that is there wins, the longest of its start.
pub fn find(ask: &Ask<'_>, limits: &Limits, src: &mut dyn DirSource) -> (Outcome, Counts) {
    let mut w = Walker {
        src,
        limits: *limits,
        counts: Counts::default(),
        lists: HashMap::new(),
        stats: HashMap::new(),
        volumes: HashMap::new(),
        slow: false,
    };
    let mut any_dir = false;
    let mut tried = HashSet::new();
    for &kind in ask.views {
        let Some(view) = View::of(kind, ask.text) else {
            continue;
        };
        let hover = view.at(ask.hover);
        let mut folds: [Option<Rc<Fold>>; 2] = [None, None];
        for start in ask.starts {
            if start.at > ask.hover {
                continue;
            }
            let at = view.at(start.at);
            for (dir, rest, base) in roots(ask, &view, at, start.kind) {
                any_dir = true;
                if !tried.insert((kind, rest, dir.clone())) {
                    continue;
                }
                let found = w.walk_from(&dir, &view, &mut folds, rest, hover);
                if w.slow {
                    return (Outcome::TooSlow, w.counts);
                }
                let Some((path, end)) = found else { continue };
                let kind = w.stat(&path);
                if w.slow {
                    return (Outcome::TooSlow, w.counts);
                }
                let Some(kind @ (Kind::File | Kind::Folder)) = kind else {
                    continue;
                };
                let (line, column) =
                    suffix_at(&view.s, end).map_or((None, None), |x| (Some(x.line), x.column));
                let hit = Hit {
                    start: view.from[at],
                    end: view.from[end],
                    path,
                    kind,
                    base,
                    view: view.kind,
                    line,
                    column,
                };
                return (Outcome::Found(hit), w.counts);
            }
        }
    }
    let outcome = if w.slow {
        Outcome::TooSlow
    } else if any_dir {
        Outcome::Missing
    } else {
        Outcome::NoDirectory
    };
    (outcome, w.counts)
}

/// The folders a start is walked from: its root, else the session's folder and each base; each with where the walk
/// begins in the view and the base's place.
fn roots(
    ask: &Ask<'_>,
    view: &View,
    at: usize,
    kind: StartKind,
) -> Vec<(PathBuf, usize, Option<usize>)> {
    let s = &view.s;
    let has = |i: usize, p: &str| p.chars().enumerate().all(|(k, c)| s.get(i + k) == Some(&c));
    let mut at = at;
    match file_url(s, at, cfg!(windows)) {
        Some(FileUrl::Path(p)) => at = p,
        Some(FileUrl::Share(root, end)) => return vec![(root, end, None)],
        None => {}
    }
    if let Some((root, len)) = root_at(s, at) {
        return vec![(root, at + len, None)];
    }
    if has(at, "~/") || (cfg!(windows) && has(at, "~\\")) {
        return vec![(ask.home.to_path_buf(), at + 2, None)];
    }
    let mut out: Vec<_> = ask
        .folder
        .map(|f| (f.to_path_buf(), at, None))
        .into_iter()
        .collect();
    if kind != StartKind::Root {
        out.extend(ask.bases.iter().map(|(i, b)| (b.clone(), at, Some(*i))));
    }
    out
}

/// What a `file:` address at a start holds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FileUrl {
    /// The path begins here: the `/` of `file:///etc` on unix, the drive of `file:///C:/Users` on Windows.
    Path(usize),
    /// A share on Windows (`file://server/share/…`): its root `\\server\share\` and where the walk goes on.
    Share(PathBuf, usize),
}

/// A `file:` address at `at` (RFC 8089): `file:///path` and `file://localhost/path`; on Windows the path's drive
/// comes after that `/` (`file:///C:/…`), and another host names a share (`file://server/share/…`). `windows` is
/// `cfg!(windows)`, a parameter so that both forms are tested everywhere.
pub(crate) fn file_url(s: &[char], at: usize, windows: bool) -> Option<FileUrl> {
    let has = |i: usize, p: &str| {
        p.chars()
            .enumerate()
            .all(|(k, c)| s.get(i + k).is_some_and(|x| x.eq_ignore_ascii_case(&c)))
    };
    if !has(at, "file://") {
        return None;
    }
    let host = at + 7;
    let slash = if has(host, "/") {
        host
    } else if has(host, "localhost/") {
        host + 9
    } else if windows {
        // file://server/share/ : two names, each without a space or a separator.
        let mut k = host;
        let mut names = Vec::new();
        for _ in 0..2 {
            let from = k;
            while k < s.len() && !is_sep(s[k]) && !s[k].is_whitespace() {
                k += 1;
            }
            if k == from || s.get(k) != Some(&'/') {
                return None;
            }
            names.push(s[from..k].iter().collect::<String>());
            k += 1;
        }
        return Some(FileUrl::Share(
            PathBuf::from(format!("\\\\{}\\{}\\", names[0], names[1])),
            k,
        ));
    } else {
        return None;
    };
    let drive = s.get(slash + 1).is_some_and(char::is_ascii_alphabetic)
        && s.get(slash + 2) == Some(&':')
        && matches!(s.get(slash + 3), Some('/' | '\\'));
    Some(FileUrl::Path(if windows && drive { slash + 1 } else { slash }))
}

/// An absolute root at `i` and its length: `/` on unix; `X:\`, `X:/` and `\\server\share\` on Windows.
fn root_at(s: &[char], i: usize) -> Option<(PathBuf, usize)> {
    if cfg!(windows) {
        let drive = s.get(i).is_some_and(char::is_ascii_alphabetic)
            && s.get(i + 1) == Some(&':')
            && matches!(s.get(i + 2), Some('\\' | '/'));
        if drive {
            return Some((PathBuf::from(format!("{}:\\", s[i])), 3));
        }
        if s.get(i) == Some(&'\\') && s.get(i + 1) == Some(&'\\') {
            // \\server\share\ : two names, each without a space.
            let mut k = i + 2;
            for _ in 0..2 {
                let from = k;
                while k < s.len() && !is_sep(s[k]) && !s[k].is_whitespace() {
                    k += 1;
                }
                if k == from || k >= s.len() || !is_sep(s[k]) {
                    return None;
                }
                k += 1;
            }
            let root: String = s[i..k].iter().collect();
            return Some((PathBuf::from(root), k - i));
        }
        None
    } else {
        (s.get(i) == Some(&'/')).then(|| (PathBuf::from("/"), 1))
    }
}

fn is_sep(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// Punctuation that may follow a path in prose.
const TRAIL: &[char] = &[
    '.', ',', ';', ':', '!', '?', '…', '\'', '"', '`', ')', ']', '}', '>', '。', '，', '、', '；',
    '：', '！', '？',
];

/// Whether a path may end at `j`: the end, a space, punctuation then a space or the end, a closing quote, a line
/// suffix.
pub fn ends_at(s: &[char], j: usize) -> bool {
    if j >= s.len() || s[j].is_whitespace() {
        return true;
    }
    let mut k = j;
    while k < s.len() && TRAIL.contains(&s[k]) {
        k += 1;
    }
    if k > j && (k == s.len() || s[k].is_whitespace()) {
        return true;
    }
    matches!(s[j], '"' | '\'' | '`') || suffix_at(s, j).is_some()
}

/// A number counted from 1 at `i`: its value and the index after it.
fn number_at(s: &[char], i: usize) -> Option<(u32, usize)> {
    let mut k = i;
    while k < s.len() && s[k].is_ascii_digit() {
        k += 1;
    }
    if k == i {
        return None;
    }
    let text: String = s[i..k].iter().collect();
    text.parse::<u32>().ok().filter(|n| *n > 0).map(|n| (n, k))
}

/// A line suffix after a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suffix {
    pub line: u32,
    pub column: Option<u32>,
    /// Its length in characters.
    pub len: usize,
}

/// A line suffix at `j`: `:N`, `:N:M`, `(N)`, `(N,M)`, `(N, M)`, `", line N`.
pub fn suffix_at(s: &[char], j: usize) -> Option<Suffix> {
    let made = |line, column, k: usize| Suffix {
        line,
        column,
        len: k - j,
    };
    match s.get(j)? {
        ':' => {
            let (line, k) = number_at(s, j + 1)?;
            match (s.get(k) == Some(&':'))
                .then(|| number_at(s, k + 1))
                .flatten()
            {
                Some((column, k)) => Some(made(line, Some(column), k)),
                None => Some(made(line, None, k)),
            }
        }
        '(' => {
            let (line, k) = number_at(s, j + 1)?;
            match s.get(k)? {
                ')' => Some(made(line, None, k + 1)),
                ',' => {
                    let k = if s.get(k + 1) == Some(&' ') {
                        k + 2
                    } else {
                        k + 1
                    };
                    let (column, k) = number_at(s, k)?;
                    (s.get(k) == Some(&')')).then(|| made(line, Some(column), k + 1))
                }
                _ => None,
            }
        }
        '"' => {
            let tail: Vec<char> = ", line ".chars().collect();
            let rest = s.get(j + 1..j + 1 + tail.len())?;
            if rest != tail.as_slice() {
                return None;
            }
            let (line, k) = number_at(s, j + 1 + tail.len())?;
            Some(made(line, None, k))
        }
        _ => None,
    }
}

/// The text read one way, and where each of its characters came from (`from[len]` is the text's length).
struct View {
    kind: ViewKind,
    s: Vec<char>,
    from: Vec<usize>,
}

/// The characters a shell escapes with `\`.
const ESCAPED: &[char] = &[
    ' ', '(', ')', '[', ']', '\\', '\'', '"', '&', ';', '!', '$', '#', '`', '{', '}', '*', '?',
    '<', '>', '|',
];

impl View {
    /// The view of `kind`, or `None` when it would be the plain text again.
    fn of(kind: ViewKind, text: &[char]) -> Option<View> {
        let (s, from) = match kind {
            ViewKind::Plain => (text.to_vec(), (0..text.len()).collect()),
            ViewKind::Unescaped => {
                let (mut s, mut from) = (Vec::new(), Vec::new());
                let mut i = 0;
                while i < text.len() {
                    from.push(i);
                    if text[i] == '\\' && text.get(i + 1).is_some_and(|c| ESCAPED.contains(c)) {
                        i += 1;
                    }
                    s.push(text[i]);
                    i += 1;
                }
                if s.len() == text.len() {
                    return None;
                }
                (s, from)
            }
            ViewKind::Percent => {
                let (mut s, mut from) = (Vec::new(), Vec::new());
                let mut i = 0;
                while i < text.len() {
                    // A run of %XX bytes, decoded together when it is UTF-8.
                    let mut bytes = Vec::new();
                    let mut k = i;
                    while let Some(b) = hex_byte(text, k) {
                        bytes.push(b);
                        k += 3;
                    }
                    if let Ok(decoded) = std::str::from_utf8(&bytes)
                        && !bytes.is_empty()
                    {
                        let mut at = i;
                        for c in decoded.chars() {
                            from.push(at);
                            s.push(c);
                            at += 3 * c.len_utf8();
                        }
                        i = k;
                    } else {
                        from.push(i);
                        s.push(text[i]);
                        i += 1;
                    }
                }
                if s.len() == text.len() {
                    return None;
                }
                (s, from)
            }
        };
        let mut from = from;
        from.push(text.len());
        Some(View { kind, s, from })
    }

    /// The view's character that holds the text's character `i`.
    fn at(&self, i: usize) -> usize {
        self.from.partition_point(|&f| f <= i).saturating_sub(1)
    }
}

fn hex_byte(text: &[char], i: usize) -> Option<u8> {
    if text.get(i) != Some(&'%') {
        return None;
    }
    let hi = text.get(i + 1)?.to_digit(16)?;
    let lo = text.get(i + 2)?.to_digit(16)?;
    u8::try_from(hi * 16 + lo).ok()
}

/// A character as names are compared: NFD, any white space a space, in lower case where case does not count.
fn fold_char(c: char, sensitive: bool, out: &mut Vec<char>) {
    for d in std::iter::once(c).nfd() {
        let d = if d.is_whitespace() { ' ' } else { d };
        if sensitive {
            out.push(d);
        } else {
            out.extend(d.to_lowercase());
        }
    }
}

/// A view folded for comparing: the folded characters, where each view character begins in them, and which folded
/// places are the beginning of a view character.
struct Fold {
    f: Vec<char>,
    start_of: Vec<usize>,
    char_at: Vec<Option<usize>>,
}

impl Fold {
    fn of(s: &[char], sensitive: bool) -> Fold {
        let mut f = Vec::with_capacity(s.len());
        let mut start_of = Vec::with_capacity(s.len() + 1);
        let mut char_at = Vec::with_capacity(s.len() + 1);
        for (j, &c) in s.iter().enumerate() {
            start_of.push(f.len());
            let before = f.len();
            fold_char(c, sensitive, &mut f);
            char_at.push(Some(j));
            char_at.extend(std::iter::repeat_n(None, f.len() - before - 1));
        }
        start_of.push(f.len());
        char_at.push(Some(s.len()));
        Fold {
            f,
            start_of,
            char_at,
        }
    }

    /// How far the view from `i` spells `name` (already folded): the view's index after it.
    fn spells(&self, i: usize, name: &[char]) -> Option<usize> {
        let k = self.start_of[i];
        let end = k + name.len();
        if self.f.get(k..end)? != name {
            return None;
        }
        self.char_at[end]
    }
}

struct Walker<'s> {
    src: &'s mut dyn DirSource,
    limits: Limits,
    counts: Counts,
    lists: HashMap<PathBuf, Rc<Listing>>,
    stats: HashMap<PathBuf, Option<Kind>>,
    volumes: HashMap<PathBuf, Volume>,
    slow: bool,
}

/// A name that spelled the text from a place: the name, the view's index after it, whether it is a folder.
struct Match {
    name: OsString,
    end: usize,
    folder: Option<bool>,
}

impl Walker<'_> {
    /// Whether the time is up; once up, it stays.
    fn out_of_time(&mut self) -> bool {
        if !self.slow && self.src.elapsed_ms() > self.limits.ms {
            self.slow = true;
        }
        self.slow
    }

    fn stat(&mut self, path: &Path) -> Option<Kind> {
        if let Some(k) = self.stats.get(path) {
            return *k;
        }
        if self.out_of_time() {
            return None;
        }
        if self.counts.stats >= self.limits.stats {
            self.counts.limited = true;
            return None;
        }
        self.counts.stats += 1;
        let k = self.src.stat(path);
        self.out_of_time();
        self.stats.insert(path.to_path_buf(), k);
        k
    }

    fn volume(&mut self, dir: &Path) -> Volume {
        if let Some(v) = self.volumes.get(dir) {
            return *v;
        }
        self.counts.volumes += 1;
        let v = self.src.volume(dir);
        self.volumes.insert(dir.to_path_buf(), v);
        v
    }

    /// The folder's names, or `None` past the ceiling of reads or the time.
    fn list(&mut self, dir: &Path) -> Option<Rc<Listing>> {
        if let Some(l) = self.lists.get(dir) {
            return Some(Rc::clone(l));
        }
        if self.out_of_time() {
            return None;
        }
        if self.counts.readdirs >= self.limits.readdirs {
            self.counts.limited = true;
            return None;
        }
        self.counts.readdirs += 1;
        let listing = self.src.list(dir, self.limits.dir_entries);
        self.out_of_time();
        self.counts.entries += match &listing {
            Listing::Entries(e) => e.len() as u64,
            Listing::TooMany => self.limits.dir_entries as u64 + 1,
            Listing::Unreadable => 0,
        };
        let listing = Rc::new(listing);
        self.lists.insert(dir.to_path_buf(), Rc::clone(&listing));
        Some(listing)
    }

    /// The path from `dir` that the view spells from `i` and that ends after the pointer: the longest first. The
    /// path and the view's index of its end.
    fn walk_from(
        &mut self,
        dir: &Path,
        view: &View,
        folds: &mut [Option<Rc<Fold>>; 2],
        i: usize,
        hover: usize,
    ) -> Option<(PathBuf, usize)> {
        let s = &view.s;
        if i >= s.len() || is_sep(s[i]) || self.slow {
            return None;
        }
        let slash = (i..s.len()).find(|&k| is_sep(s[k]));
        let plain = |a: usize, b: usize| {
            !s[a..b]
                .iter()
                .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
        };
        // A name with no space before the next separator: down without reading the folder.
        if let Some(slash) = slash
            && plain(i, slash)
        {
            let next = dir.join(s[i..slash].iter().collect::<String>());
            if let Some(found) = self.walk_from(&next, view, folds, slash + 1, hover) {
                return Some(found);
            }
            // The name may end the path itself (a folder written with a slash), if it covers the pointer.
            if slash + 1 > hover && ends_at(s, slash + 1) && self.stat(&next) == Some(Kind::Folder)
            {
                return Some((next, slash + 1));
            }
            return None;
        }
        let volume = self.volume(dir);
        let matches = if volume.local {
            match self.list(dir)?.as_ref() {
                Listing::Unreadable => return None,
                Listing::TooMany => self.stat_ends(dir, s, i, hover),
                Listing::Entries(entries) => {
                    let sensitive = usize::from(volume.case_sensitive);
                    let fold = Rc::clone(
                        folds[sensitive]
                            .get_or_insert_with(|| Rc::new(Fold::of(s, volume.case_sensitive))),
                    );
                    spelled(&fold, entries, i, volume.case_sensitive)
                }
            }
        } else {
            self.stat_ends(dir, s, i, hover)
        };
        for m in matches {
            let j = m.end;
            let path = dir.join(&m.name);
            if j < s.len() && is_sep(s[j]) {
                let folder = match m.folder {
                    Some(f) => f,
                    None => self.stat(&path) == Some(Kind::Folder),
                };
                if folder {
                    if let Some(found) = self.walk_from(&path, view, folds, j + 1, hover) {
                        return Some(found);
                    }
                    if j + 1 > hover && ends_at(s, j + 1) {
                        return Some((path, j + 1));
                    }
                }
            }
            if j > hover && ends_at(s, j) {
                return Some((path, j));
            }
        }
        None
    }

    /// Instead of reading a folder: the text from `i` up to each end after the pointer (and up to the next
    /// separator), looked up longest first; the first that is there.
    fn stat_ends(&mut self, dir: &Path, s: &[char], i: usize, hover: usize) -> Vec<Match> {
        let sep = (i..s.len()).find(|&k| is_sep(s[k])).unwrap_or(s.len());
        for j in (i + 1..=sep).rev() {
            if !(j == sep || (j > hover && ends_at(s, j))) {
                continue;
            }
            let name: String = s[i..j].iter().collect();
            let Some(kind) = self.stat(&dir.join(&name)) else {
                if self.counts.stats >= self.limits.stats {
                    self.counts.limited = true;
                }
                if self.slow || self.counts.limited {
                    break;
                }
                continue;
            };
            return vec![Match {
                name: name.into(),
                end: j,
                folder: Some(kind == Kind::Folder),
            }];
        }
        Vec::new()
    }
}

/// The names of a folder that the view spells from `i`, longest first.
fn spelled(fold: &Fold, entries: &[Entry], i: usize, sensitive: bool) -> Vec<Match> {
    let Some(&first) = fold.f.get(fold.start_of[i]) else {
        return Vec::new();
    };
    let mut name_fold = Vec::new();
    let mut out = Vec::new();
    for e in entries {
        // Names not written in UTF-8 are never compared.
        let Some(name) = e.name.to_str() else {
            continue;
        };
        let Some(c) = name.chars().next() else {
            continue;
        };
        name_fold.clear();
        fold_char(c, sensitive, &mut name_fold);
        if name_fold.first() != Some(&first) {
            continue;
        }
        name_fold.clear();
        for c in name.chars() {
            fold_char(c, sensitive, &mut name_fold);
        }
        if let Some(end) = fold.spells(i, &name_fold) {
            out.push(Match {
                name: e.name.clone(),
                end,
                folder: e.folder,
            });
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.end));
    out
}
