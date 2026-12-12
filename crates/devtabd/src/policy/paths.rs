//! Paths from the browser (§4.5, §5.2а, §5.3): checked as text first, then resolved against the canonical project
//! root, and every rule applied again to the canonical result. The server never sees a path from the browser:
//! only the [`AbsPath`] built here.

use super::fold::is_git;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::limits::Limits;
use devtab_server_client::AbsPath;
use serde_json::json;
use std::path::Path;

/// A relative path that passed the text rules: its segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelPath {
    segments: Vec<String>,
}

impl RelPath {
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    pub fn is_root(&self) -> bool {
        self.segments.is_empty()
    }

    /// The path as the API writes it.
    pub fn as_api(&self) -> String {
        self.segments.join("/")
    }

    pub fn join(&self, name: &str) -> String {
        if self.segments.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.as_api())
        }
    }

    pub fn leaf(&self) -> Option<&str> {
        self.segments.last().map(String::as_str)
    }
}

fn invalid(message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidPath, message)
}

pub fn protected_git() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ProtectedPath,
        "the .git folder is never read or listed",
    )
    .with_data(json!({"rule": "git-dir"}))
}

pub fn not_found() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such file or folder in the project")
}

pub fn outside() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::OutsideProject,
        "the path leads out of the project",
    )
}

/// Whether a character is a control character (C0, DEL, C1).
pub fn is_control(c: char) -> bool {
    c.is_control()
}

/// The text rules of §4.5, and `.git` in any spelling.
pub fn parse(raw: &str, limits: &Limits) -> Result<RelPath, ErrorBody> {
    if raw.len() as u64 > limits.max_path_bytes {
        return Err(invalid("the path is too long"));
    }
    if raw.is_empty() {
        return Ok(RelPath {
            segments: Vec::new(),
        });
    }
    if raw.starts_with('/') || raw.starts_with('~') {
        return Err(invalid("the path must be relative to the project root"));
    }
    if raw.contains('\\') {
        return Err(invalid("the path must use / as separator"));
    }
    if raw.chars().any(is_control) {
        return Err(invalid("the path contains control characters"));
    }
    let mut segments = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(invalid("the path has an empty, . or .. segment"));
        }
        if seg.len() as u64 > limits.max_segment_bytes {
            return Err(invalid("a path segment is too long"));
        }
        if is_git(seg) {
            return Err(protected_git());
        }
        // Windows: a name that is a device (`NUL`, `com1.txt`), holds a stream (`a:b`) or ends with a dot or a space
        // (which Windows drops, so that two names would be one file) is no file's name.
        #[cfg(windows)]
        if devtab_companion_api::platform::reserved_name(seg)
            || seg.contains(':')
            || seg.ends_with('.')
            || seg.ends_with(' ')
        {
            return Err(invalid("the path names no file Windows can hold"));
        }
        segments.push(seg.to_owned());
    }
    Ok(RelPath { segments })
}

/// A path resolved inside a project.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The canonical absolute path (what the server is given).
    pub abs: AbsPath,
    /// The canonical path relative to the root (names in the disk's spelling).
    pub canonical_rel: String,
}

/// A relative path inside a project as the page's API writes it: segments separated by `/` (on Windows too).
pub fn rel_text(inner: &Path) -> Option<String> {
    #[cfg(windows)]
    return inner.to_str().map(|s| s.replace('\\', "/"));
    #[cfg(not(windows))]
    inner.to_str().map(ToOwned::to_owned)
}

/// Whether any segment of a relative path folds to `.git`.
pub fn has_git_segment(rel: &Path) -> bool {
    rel.components()
        .any(|c| c.as_os_str().to_str().is_none_or(is_git))
}

/// Resolves an existing path: canonicalised (symlinks followed), inside the root, no `.git` segment after
/// resolution (a symlink into `.git` is `.git`).
pub fn resolve(root: &Path, rel: &RelPath) -> Result<Resolved, ErrorBody> {
    let joined = rel
        .segments()
        .iter()
        .fold(root.to_path_buf(), |p, s| p.join(s));
    let canonical =
        devtab_companion_api::platform::canonicalize(&joined).map_err(|_| not_found())?;
    contained(root, &canonical)
}

fn contained(root: &Path, canonical: &Path) -> Result<Resolved, ErrorBody> {
    let Ok(inner) = canonical.strip_prefix(root) else {
        return Err(outside());
    };
    if has_git_segment(inner) {
        return Err(protected_git());
    }
    let canonical_rel = rel_text(inner).ok_or_else(not_found)?;
    let abs = AbsPath::new(canonical.to_path_buf()).ok_or_else(not_found)?;
    Ok(Resolved { abs, canonical_rel })
}

/// Resolves a path whose leaf may not exist (a file deleted on disk): the parent is resolved as by [`resolve`];
/// the leaf must not be a symlink. Returns the path and whether the leaf exists.
pub fn resolve_maybe_missing(root: &Path, rel: &RelPath) -> Result<(Resolved, bool), ErrorBody> {
    let Some(leaf) = rel.leaf() else {
        return resolve(root, rel).map(|r| (r, true));
    };
    let parent_rel = RelPath {
        segments: rel.segments()[..rel.segments().len() - 1].to_vec(),
    };
    let parent = resolve(root, &parent_rel)?;
    let candidate = parent.abs.as_path().join(leaf);
    match std::fs::symlink_metadata(&candidate) {
        Ok(meta) if meta.file_type().is_symlink() => resolve(root, rel).map(|r| (r, true)),
        Ok(_) => contained(root, &candidate).map(|r| (r, true)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            contained(root, &candidate).map(|r| (r, false))
        }
        Err(_) => Err(not_found()),
    }
}

/// A path whose leaf, or a folder on the way, is gone (a folder renamed or deleted): the longest existing part
/// resolved as [`resolve`] does (inside the root, no `.git`, a folder), the rest joined as text. Not for a path that
/// exists.
pub fn resolve_gone(root: &Path, rel: &RelPath) -> Result<Resolved, ErrorBody> {
    let segments = rel.segments();
    let mut existing = 0;
    let mut at = root.to_path_buf();
    for segment in segments {
        let next = at.join(segment);
        match std::fs::symlink_metadata(&next) {
            Ok(_) => {
                at = next;
                existing += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return Err(not_found()),
        }
    }
    if existing == segments.len() {
        return Err(not_found());
    }
    let base = resolve(
        root,
        &RelPath {
            segments: segments[..existing].to_vec(),
        },
    )?;
    if !std::fs::symlink_metadata(base.abs.as_path()).is_ok_and(|m| m.is_dir()) {
        return Err(not_found());
    }
    let abs = segments[existing..]
        .iter()
        .fold(base.abs.as_path().to_path_buf(), |p, s| p.join(s));
    contained(root, &abs)
}

/// History is served only for a regular file inside the root (S6): the parent resolved inside the root, the leaf
/// itself — by `lstat` — a regular file, not a symlink.
pub fn regular_file_for_history(root: &Path, rel: &RelPath) -> Result<Resolved, ErrorBody> {
    let leaf = rel.leaf().ok_or_else(not_found)?;
    let parent_rel = RelPath {
        segments: rel.segments()[..rel.segments().len() - 1].to_vec(),
    };
    let parent = resolve(root, &parent_rel)?;
    let candidate = parent.abs.as_path().join(leaf);
    let meta = std::fs::symlink_metadata(&candidate).map_err(|_| not_found())?;
    if !meta.file_type().is_file() {
        return Err(not_found());
    }
    contained(root, &candidate)
}

/// Where a symlink in the project leads: inside (to an entry that is not under `.git`) or not.
pub fn link_stays_inside(root: &Path, link: &Path) -> bool {
    devtab_companion_api::platform::canonicalize(link)
        .ok()
        .and_then(|target| {
            target
                .strip_prefix(root)
                .ok()
                .map(|inner| !has_git_segment(inner))
        })
        .unwrap_or(false)
}

/// Whether a path the server reported names `abs`. The server writes its paths with `/` on Windows too (`C:/a/b`,
/// the drive letter in capitals): they are compared part by part, not as text.
pub fn same_server_path(reported: &str, abs: &Path) -> bool {
    Path::new(reported) == abs
}

/// The project-relative form of an absolute path the server reported, if it lies inside the root and not under
/// `.git`; otherwise `None` (dropped from answers and events).
pub fn server_path_to_rel(root: &Path, reported: &str) -> Option<String> {
    let inner = Path::new(reported).strip_prefix(root).ok()?;
    if inner.as_os_str().is_empty() || has_git_segment(inner) {
        return None;
    }
    let s = rel_text(inner)?;
    (!s.chars().any(is_control)).then_some(s)
}

/// A path of a repository as git names it (`a/b.txt`, relative to `top`, the canonical top of the working tree) as
/// the project's (`root`, canonical, `top` itself or a folder inside it), or `None`: outside the project, under
/// `.git`, or not a plain path (empty, absolute, `\`, `.` or `..` parts, control characters). A project inside a
/// larger repository gets only its own paths; the caller counts the rest, never names them.
pub fn repo_path_to_rel(top: &Path, root: &Path, repo_path: &str) -> Option<String> {
    if repo_path.is_empty() || repo_path.starts_with('/') || repo_path.contains('\\') {
        return None;
    }
    let mut abs = top.to_path_buf();
    for segment in repo_path.split('/') {
        if matches!(segment, "" | "." | "..") {
            return None;
        }
        abs.push(segment);
    }
    server_path_to_rel(root, abs.to_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<RelPath, ErrorCode> {
        parse(s, &Limits::default()).map_err(|e| e.code)
    }

    #[test]
    fn text_rules() {
        assert!(p("").unwrap().is_root());
        assert_eq!(p("src/app.txt").unwrap().as_api(), "src/app.txt");
        for bad in [
            "/etc/passwd",
            "~/x",
            "a/../b",
            "..",
            "./a",
            "a//b",
            "a/",
            "a\\b",
            "a\0b",
            "a\nb",
            "a\u{9b}b",
        ] {
            assert_eq!(p(bad), Err(ErrorCode::InvalidPath), "{bad:?}");
        }
        assert_eq!(p(&"a".repeat(256)), Err(ErrorCode::InvalidPath));
        assert_eq!(p(&"a/".repeat(2049)), Err(ErrorCode::InvalidPath));
        for git in [
            ".git/config",
            ".GIT/config",
            "sub/.Git/HEAD",
            "a/.g\u{200d}it",
        ] {
            assert_eq!(p(git), Err(ErrorCode::ProtectedPath), "{git:?}");
        }
    }

    /// A canonical root with `src/app.txt` in it, and a folder beside it outside the project.
    fn tree(label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("devtabd-gone-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root/src")).unwrap();
        std::fs::create_dir_all(dir.join("root/.git")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("root/src/app.txt"), "x\n").unwrap();
        let root = devtab_companion_api::platform::canonicalize(dir.join("root")).unwrap();
        (dir, root)
    }

    fn gone(root: &Path, rel: &str) -> Result<String, ErrorCode> {
        let rel = parse(rel, &Limits::default()).map_err(|e| e.code)?;
        resolve_gone(root, &rel)
            .map(|r| {
                assert_eq!(r.abs.as_path(), root.join(&r.canonical_rel));
                r.canonical_rel
            })
            .map_err(|e| e.code)
    }

    #[test]
    fn a_gone_path_under_a_gone_folder_resolves_inside_the_root() {
        let (dir, root) = tree("inside");
        // The folder on the way is gone (renamed or deleted), and so is everything under it.
        assert_eq!(gone(&root, "src/w/x.ts").as_deref(), Ok("src/w/x.ts"));
        assert_eq!(gone(&root, "w/deep/y.ts").as_deref(), Ok("w/deep/y.ts"));
        // Only the leaf is gone.
        assert_eq!(gone(&root, "src/old.txt").as_deref(), Ok("src/old.txt"));
        // A path that exists is not for it; nor a path under a file.
        assert_eq!(gone(&root, "src/app.txt"), Err(ErrorCode::NotFound));
        assert_eq!(gone(&root, "src"), Err(ErrorCode::NotFound));
        assert_eq!(gone(&root, "src/app.txt/x"), Err(ErrorCode::NotFound));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_gone_path_never_resolves_through_a_link_out_or_into_git() {
        let (dir, root) = tree("links");
        crate::sys::symlink_dir(&dir.join("outside"), &root.join("out")).unwrap();
        crate::sys::symlink_dir(&root.join(".git"), &root.join("gitlink")).unwrap();
        crate::sys::symlink_dir(&root.join("src"), &root.join("inner")).unwrap();
        // Out of the project through a link on the way, gone or not beyond it.
        assert_eq!(gone(&root, "out/w/x.ts"), Err(ErrorCode::OutsideProject));
        assert_eq!(gone(&root, "out/x.ts"), Err(ErrorCode::OutsideProject));
        // Into .git through a link; .git named is refused as text before anything is looked at.
        assert_eq!(gone(&root, "gitlink/w/x"), Err(ErrorCode::ProtectedPath));
        assert_eq!(gone(&root, ".git/w/x"), Err(ErrorCode::ProtectedPath));
        // A link that stays inside resolves to where it leads, as the paths of the history do.
        assert_eq!(gone(&root, "inner/w/x.ts").as_deref(), Ok("src/w/x.ts"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn server_paths_outside_or_in_git_are_dropped() {
        let root = Path::new("/r/proj");
        assert_eq!(
            server_path_to_rel(root, "/r/proj/src/a.rs").as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(server_path_to_rel(root, "/r/projX/a"), None);
        assert_eq!(server_path_to_rel(root, "/r/other/a"), None);
        assert_eq!(server_path_to_rel(root, "/r/proj/.git/config"), None);
        assert_eq!(server_path_to_rel(root, "/r/proj/sub/.GIT/x"), None);
        assert_eq!(server_path_to_rel(root, "/r/proj"), None);
    }

    #[test]
    fn repository_paths_become_the_projects_or_nothing() {
        let top = Path::new("/r");
        let root = Path::new("/r/proj");
        assert_eq!(
            repo_path_to_rel(top, root, "proj/src/a.rs").as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            repo_path_to_rel(root, root, "src/a.rs").as_deref(),
            Some("src/a.rs")
        );
        for outside in [
            "src/a.rs",
            "projX/a",
            "proj",
            "proj/.git/config",
            "proj/../other/a",
            "proj/./a",
            "proj//a",
            "/r/proj/a",
            "proj\\a",
            "proj/a\u{7}",
            "",
        ] {
            assert_eq!(repo_path_to_rel(top, root, outside), None, "{outside:?}");
        }
    }

    /// Windows: the server writes `C:/a/b` for the companion's `C:\a\b`; both name one file, and its relative path
    /// is written with `/`.
    #[test]
    #[cfg(windows)]
    fn server_paths_of_windows_are_written_with_slashes() {
        let root = Path::new(r"D:\r\proj");
        assert!(same_server_path(
            "D:/r/proj/src/a.rs",
            &root.join(r"src\a.rs")
        ));
        assert!(same_server_path("d:/r/proj/a.rs", &root.join("a.rs")));
        assert!(!same_server_path("D:/r/proj/b.rs", &root.join("a.rs")));
        assert_eq!(
            server_path_to_rel(root, "D:/r/proj/src/a.rs").as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            server_path_to_rel(root, r"D:\r\proj\src\a.rs").as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(server_path_to_rel(root, "D:/r/proj/.git/config"), None);
    }
}
