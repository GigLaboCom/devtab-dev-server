//! What the companion's automatic copies leave out (§7.3): `.git` (never listed to it), files git ignores (the
//! server's status and file events never name them), secrets (§5.3), binary files and files above the text limit —
//! and what the person excludes with `devtab history exclude`. A copy before a write from the page is always kept
//! (the write could not be undone without it); the page never writes a secret.
//!
//! A pattern, as in an ignore file but simpler: `*` stands for any run of characters inside a name, `?` for one
//! character, `**` for any number of folders. A pattern without `/` matches a name anywhere (`*.log`, `build`); one
//! with `/` matches from the project root (`docs/private`); either matches the folders' contents too; a trailing
//! `/` matches folders only.

use crate::policy::fold::is_git;
use crate::policy::secrets::SecretNames;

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
}
