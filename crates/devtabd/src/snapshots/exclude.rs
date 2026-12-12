//! What the companion's automatic copies leave out (§7.3): `.git` (never listed to it), files git ignores (the
//! server's status and file events never name them), secrets (§5.3), the names the server's history left out by
//! default ([`BUILT_IN`]), binary files and files above the text limit — and what the person excludes with `devtab
//! history exclude`. The rules of names are applied before a file is opened ([`left_out`]): a path they leave out is
//! never read. A copy before a write from the page is always kept (the write could not be undone without it); the
//! page never writes a secret.
//!
//! A pattern, as in an ignore file but simpler: `*` stands for any run of characters inside a name, `?` for one
//! character, `**` for any number of folders. A pattern without `/` matches a name anywhere (`*.log`, `build`); one
//! with `/` matches from the project root (`docs/private`); either matches the folders' contents too; a trailing
//! `/` matches folders only.

use crate::policy::fold::is_git;
use crate::policy::secrets::SecretNames;

/// The names the server's history leaves out besides git's rules — its default excludes (`node_modules`, `target`)
/// and ignored names at the pinned commit, and its own temporary files of a write — so that the companion's copies
/// bring nothing into the history the server's did not. Patterns as the person's are read (a name anywhere, a
/// folder's contents too), and as the companion's file watching reads its excludes (`devtab_watch`): the same list is
/// given to both, and to its walk of a project's folder ([`built_in`]).
pub const BUILT_IN: &[&str] = &[
    "node_modules",
    "target",
    "*.pyc",
    "*.pyo",
    "*.rbc",
    "*.yarb",
    "*~",
    ".DS_Store",
    ".hg",
    ".jj",
    ".svn",
    "CVS",
    "__pycache__",
    "_svn",
    "vssver.scc",
    "vssver2.scc",
    "Thumbs.db",
    "desktop.ini",
    ".*.openidea-tmp-*",
];

/// [`BUILT_IN`] as the excludes of the companion's file watching and of its walk take them.
pub fn built_in() -> Vec<String> {
    BUILT_IN.iter().map(|p| (*p).to_owned()).collect()
}

/// Longest pattern, in characters.
pub const MAX_PATTERN_CHARS: usize = 256;
/// Most patterns per project.
pub const MAX_PATTERNS: usize = 100;

/// Why a pattern is refused, in words for the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadPattern(pub &'static str);

/// Checks a pattern the person typed; returns it as stored (without a leading `/`).
pub fn check_pattern(raw: &str) -> Result<String, BadPattern> {
    let p = raw.trim();
    if p.is_empty() || p == "/" {
        return Err(BadPattern("the pattern is empty"));
    }
    if p.chars().count() > MAX_PATTERN_CHARS {
        return Err(BadPattern("the pattern is longer than 256 characters"));
    }
    if p.chars().any(char::is_control) || p.contains('\\') {
        return Err(BadPattern(
            "the pattern has control characters or a backslash",
        ));
    }
    if p.starts_with('!') {
        return Err(BadPattern(
            "a pattern cannot start with `!`; use `devtab history include` to take one back",
        ));
    }
    let body = p.strip_prefix('/').unwrap_or(p);
    let inner = body.strip_suffix('/').unwrap_or(body);
    if inner
        .split('/')
        .any(|s| s.is_empty() || s == "." || s == ".." || is_git(s))
    {
        return Err(BadPattern(
            "the pattern has an empty, `.`, `..` or `.git` part",
        ));
    }
    Ok(body.to_owned())
}

/// `*` and `?` inside one name.
fn name_matches(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|i| name_matches(&pattern[1..], &name[i..])),
        Some('?') => !name.is_empty() && name_matches(&pattern[1..], &name[1..]),
        Some(c) => name.first() == Some(c) && name_matches(&pattern[1..], &name[1..]),
    }
}

/// Pattern segments against path segments; `**` takes any number of segments. True when the pattern matches a
/// prefix of the path that ends on a segment boundary (a folder matches its contents).
fn segments_match(
    pattern: &[Vec<char>],
    path: &[Vec<char>],
    dir_only: bool,
    file_last: bool,
) -> bool {
    match pattern.first() {
        None => {
            // The whole pattern matched `path[..k]`: the rest is inside that folder.
            !(dir_only && path.is_empty() && file_last)
        }
        Some(seg) if seg.iter().collect::<String>() == "**" => {
            (0..=path.len()).any(|i| segments_match(&pattern[1..], &path[i..], dir_only, file_last))
        }
        Some(seg) => {
            !path.is_empty()
                && name_matches(seg, &path[0])
                && segments_match(&pattern[1..], &path[1..], dir_only, file_last)
        }
    }
}

/// Whether a stored pattern matches a project-relative file path.
pub fn matches(pattern: &str, rel: &str) -> bool {
    let dir_only = pattern.ends_with('/');
    let body = pattern.trim_end_matches('/');
    let pat: Vec<Vec<char>> = body.split('/').map(|s| s.chars().collect()).collect();
    let path: Vec<Vec<char>> = rel.split('/').map(|s| s.chars().collect()).collect();
    if body.contains('/') {
        segments_match(&pat, &path, dir_only, true)
    } else {
        // A name anywhere: try every starting segment.
        (0..path.len()).any(|i| segments_match(&pat, &path[i..], dir_only, true))
    }
}

/// Why an automatic copy of a path is not kept, before its content is read; `None` when it may be.
pub fn left_out(rel: &str, patterns: &[String], secrets: &SecretNames) -> Option<&'static str> {
    if rel.split('/').any(is_git) {
        return Some("git");
    }
    let leaf = rel.rsplit('/').next().unwrap_or(rel);
    if secrets.is_secret(leaf) {
        return Some("secret");
    }
    if BUILT_IN.iter().any(|p| matches(p, rel)) {
        return Some("built-in");
    }
    if patterns.iter().any(|p| matches(p, rel)) {
        return Some("excluded");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_names_anywhere_or_paths_from_the_root() {
        assert!(matches("*.log", "a.log"));
        assert!(matches("*.log", "deep/down/a.log"));
        assert!(!matches("*.log", "a.log.txt"));
        assert!(matches("build", "build/out.js"));
        assert!(matches("build", "app/build/out.js"));
        assert!(matches("build/", "app/build/out.js"));
        assert!(!matches("build/", "app/build"));
        assert!(matches("docs/private", "docs/private/a.md"));
        assert!(!matches("docs/private", "x/docs/private/a.md"));
        assert!(matches("docs/**/draft-?.md", "docs/a/b/draft-1.md"));
        assert!(matches("docs/**/draft-?.md", "docs/draft-1.md"));
        assert!(!matches("docs/**/draft-?.md", "docs/a/draft-12.md"));
    }

    #[test]
    fn bad_patterns_are_refused_and_secrets_and_git_are_always_left_out() {
        assert_eq!(check_pattern("/docs/x/").unwrap(), "docs/x/");
        for bad in [
            "", "/", "!a", "a/../b", ".git", "a/.GIT/b", "a\\b", "a\u{7}",
        ] {
            assert!(check_pattern(bad).is_err(), "{bad:?}");
        }
        let built_in = SecretNames::default();
        assert_eq!(left_out(".env", &[], &built_in), Some("secret"));
        assert_eq!(
            left_out("config/server.KEY", &[], &built_in),
            Some("secret")
        );
        assert_eq!(left_out("config/.env.example", &[], &built_in), None);
        assert_eq!(left_out("sub/.git/config", &[], &built_in), Some("git"));
        assert_eq!(
            left_out("notes/a.md", &["notes".into()], &built_in),
            Some("excluded")
        );
        assert_eq!(left_out("src/app.txt", &["notes".into()], &built_in), None);
        let yours = SecretNames::new(&["*.vault".into()], &["prod.key".into()]);
        assert_eq!(left_out("cfg/a.vault", &[], &yours), Some("secret"));
        assert_eq!(left_out("cfg/prod.key", &[], &yours), None);
    }

    /// Named by the built-in list, at any depth, and paths that only look like them.
    const LEFT_OUT_BY_NAME: &[&str] = &[
        "node_modules/react/index.js",
        "web/node_modules/a.js",
        "target/debug/app",
        "crates/x/target/out.txt",
        "a.pyc",
        "deep/down/b.pyo",
        "lib/c.rbc",
        "d.yarb",
        "notes.txt~",
        "backup~/inside.txt",
        ".DS_Store",
        "img/.DS_Store",
        ".hg/store/x",
        "sub/.jj/repo",
        ".svn/entries",
        "old/CVS/Root",
        "pkg/__pycache__/m.cpython-312.pyc",
        "_svn/x",
        "vssver.scc",
        "src/vssver2.scc",
        "Thumbs.db",
        "photos/desktop.ini",
        ".a.txt.openidea-tmp-4242-0",
        "src/.main.rs.openidea-tmp-7-12",
    ];
    const KEPT_ALTHOUGH_ALIKE: &[&str] = &[
        "targets/a.txt",
        "my-target/b.txt",
        "src/target.rs",
        "node_modules.md",
        "a.pyc.txt",
        "pyc",
        "notes~.txt",
        "DS_Store",
        "cvs/Root",
        "pycache/x.py",
        "thumbs.db.txt",
        "a.txt.openidea-tmp-1-0",
        "src/app.txt",
    ];

    #[test]
    fn the_built_in_names_are_left_out_at_any_depth_and_names_like_them_are_not() {
        let secrets = SecretNames::default();
        for rel in LEFT_OUT_BY_NAME {
            assert_eq!(left_out(rel, &[], &secrets), Some("built-in"), "{rel}");
        }
        for rel in KEPT_ALTHOUGH_ALIKE {
            assert_eq!(left_out(rel, &[], &secrets), None, "{rel}");
        }
        // A secret and `.git` are named as such first.
        assert_eq!(left_out("node_modules/.env", &[], &secrets), Some("secret"));
        assert_eq!(left_out("target/.git/HEAD", &[], &secrets), Some("git"));
    }

    #[test]
    fn the_watching_reads_the_built_in_names_as_the_copies_do() {
        let watcher = devtab_watch::ExcludeMatcher::new(&built_in());
        for rel in LEFT_OUT_BY_NAME {
            assert!(
                watcher.is_excluded(std::path::Path::new(rel)),
                "the watching takes {rel}"
            );
        }
        for rel in KEPT_ALTHOUGH_ALIKE {
            assert!(
                !watcher.is_excluded(std::path::Path::new(rel)),
                "the watching leaves out {rel}"
            );
        }
    }
}
