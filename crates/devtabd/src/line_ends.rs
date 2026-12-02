//! The line ends of a new file (D60). The page sends text with LF; a file that exists keeps its own line ends through
//! every save (the server keeps what it finds). For a file the server creates — `file.create`, `history.restore` of a
//! file that is gone — or finds empty when the page writes text into it, the first of these that has a say decides:
//!
//! 1. `.editorconfig` — `end_of_line` (`lf`, `crlf`, `cr`) of the sections that match the file, in its folder and the
//!    folders above, up to one that says `root = true` (the `EditorConfig` rules, read with the pinned server's own
//!    reader, `ide_workspace::EditorConfig`). The server's `EditorConfig` stays off (`setup::server_settings`): it would
//!    also change the line ends of files that exist.
//! 2. `.gitattributes` — git's own answer (`git check-attr eol text`), asked only when a `.gitattributes` file lies
//!    on the way from the file's folder to the repository's top: `eol=crlf` or `eol=lf`; `text` or `text=auto`
//!    without `eol` is the system's line ends (git's default `core.eol=native`); `-text` (and `binary`) says nothing.
//!    The companion's guarded git (`git::Git::guarded_output`) runs nothing a repository names; the person's own
//!    attributes file (`core.attributesFile`) is emptied by the guard and the system's (`GIT_ATTR_NOSYSTEM`) is not
//!    read, nor is `core.autocrlf` or `core.eol`: they change what git does at a commit or a checkout, not the file
//!    the page makes.
//! 3. The project's settings layer — `editor.codeStyle.lineSeparator` in `.openidea/settings.toml` (`lf`, `crlf`,
//!    `system`; `policy::project_settings`).
//! 4. The companion's setting `[server] line_separator` as the server was started with it (`lf`, the default;
//!    `crlf`; `system`).
//!
//! Different line ends by kind of file (`*.bat` with CRLF, `*.sh` with LF) come only from the first two, which match
//! paths; the last two are one value for a whole project or for every project. The supervisor tells the server the
//! decided line ends of the document before it saves it (`Command::DocSetLineEnding`) when they differ from the ones
//! the server opened it with (its settings: 3 and 4).

use devtab_companion_api::admin::LineSeparator;
use devtab_server_client::commands::LineEnding;
use std::path::Path;

/// What decided the line ends of a new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    EditorConfig,
    GitAttributes,
    ProjectLayer,
    Setting,
}

/// What `.gitattributes` says of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitEol {
    Lf,
    Crlf,
    /// `text` or `text=auto` without `eol`: the system's line ends.
    Native,
}

/// Everything that may have a say, as found for one new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Found {
    pub editorconfig: Option<LineEnding>,
    pub gitattributes: Option<GitEol>,
    pub layer: Option<LineSeparator>,
    pub setting: LineSeparator,
}

/// The line ends of a new file and what decided them, on Windows (`windows`) or on macOS and Linux.
pub fn decide(found: &Found, windows: bool) -> (LineEnding, Source) {
    let of = |l: LineSeparator| {
        if l.crlf_on(windows) {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        }
    };
    if let Some(ends) = found.editorconfig {
        return (ends, Source::EditorConfig);
    }
    if let Some(eol) = found.gitattributes {
        let ends = match eol {
            GitEol::Lf => LineEnding::Lf,
            GitEol::Crlf => LineEnding::Crlf,
            GitEol::Native => of(LineSeparator::System),
        };
        return (ends, Source::GitAttributes);
    }
    if let Some(layer) = found.layer {
        return (of(layer), Source::ProjectLayer);
    }
    (of(found.setting), Source::Setting)
}

/// Finds what has a say for the new file `abs` (`rel` from the project's root) and decides, on the system the
/// supervisor names (`Supervisor::line_ends_windows`: this one, or the other in the tests).
pub fn for_new_file(
    sup: &crate::state::Supervisor,
    project: &crate::state::ProjectCtx,
    abs: &Path,
    rel: &str,
) -> (LineEnding, Source) {
    let found = Found {
        editorconfig: editorconfig(abs),
        gitattributes: if gitattributes_on_the_way(abs) {
            gitattributes(sup, project, rel)
        } else {
            None
        },
        layer: crate::policy::project_settings::line_separator(&project.root),
        setting: sup
            .server_line_separator()
            .unwrap_or_else(|| crate::state::lock(&sup.config).server.line_separator),
    };
    decide(&found, sup.line_ends_windows())
}

/// `.gitattributes` for `rel`, asked of the companion's guarded git in the project's root; `None` when git cannot
/// tell (no repository, git failed).
fn gitattributes(
    sup: &crate::state::Supervisor,
    project: &crate::state::ProjectCtx,
    rel: &str,
) -> Option<GitEol> {
    let (mut git, _) = sup.git_for(project).ok()?;
    git.env.push(("GIT_ATTR_NOSYSTEM".into(), "1".into()));
    let out = git
        .guarded_output(&["check-attr", "-z", "eol", "text", "--", rel], None, None)
        .ok()?;
    if !out.ok() {
        tracing::debug!("git check-attr failed: the line ends of a new file follow the settings");
        return None;
    }
    parse_check_attr(&out.stdout)
}

/// `end_of_line` of the `.editorconfig` sections that match `file` (absolute).
pub fn editorconfig(file: &Path) -> Option<LineEnding> {
    let props = ide_workspace::EditorConfig::new().resolve(file)?;
    match props.end_of_line?.as_str() {
        "\n" => Some(LineEnding::Lf),
        "\r\n" => Some(LineEnding::Crlf),
        "\r" => Some(LineEnding::Cr),
        _ => None,
    }
}

/// Whether a `.gitattributes` file lies in `file`'s folder or a folder above it, up to the first that holds `.git`
/// (the repository's top); `false` outside a repository. Nothing is read but the names.
pub fn gitattributes_on_the_way(file: &Path) -> bool {
    for dir in file.ancestors().skip(1) {
        if std::fs::symlink_metadata(dir.join(".gitattributes")).is_ok_and(|m| m.is_file()) {
            return dir
                .ancestors()
                .any(|d| d.join(".git").symlink_metadata().is_ok());
        }
        if dir.join(".git").symlink_metadata().is_ok() {
            return false;
        }
    }
    false
}

/// What `git check-attr -z eol text -- <rel>` printed: `path NUL attribute NUL value NUL`, for each attribute.
pub fn parse_check_attr(out: &[u8]) -> Option<GitEol> {
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    let (mut eol, mut text) = (None, None);
    for triple in fields.chunks(3) {
        if let [_, attribute, value] = triple {
            match *attribute {
                b"eol" => eol = Some(*value),
                b"text" => text = Some(*value),
                _ => {}
            }
        }
    }
    if text == Some(b"unset".as_slice()) {
        return None;
    }
    match eol {
        Some(b"crlf") => return Some(GitEol::Crlf),
        Some(b"lf") => return Some(GitEol::Lf),
        _ => {}
    }
    match text {
        Some(b"set" | b"auto") => Some(GitEol::Native),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_that_has_a_say_decides() {
        let setting = |s| Found {
            setting: s,
            ..Found::default()
        };
        for windows in [false, true] {
            // Nothing but the companion's setting: lf, crlf, system.
            assert_eq!(
                decide(&setting(LineSeparator::Lf), windows),
                (LineEnding::Lf, Source::Setting)
            );
            assert_eq!(
                decide(&setting(LineSeparator::Crlf), windows),
                (LineEnding::Crlf, Source::Setting)
            );
            let system = if windows {
                LineEnding::Crlf
            } else {
                LineEnding::Lf
            };
            assert_eq!(
                decide(&setting(LineSeparator::System), windows),
                (system, Source::Setting)
            );
            // The project's layer over the setting.
            let layered = Found {
                layer: Some(LineSeparator::System),
                setting: LineSeparator::Crlf,
                ..Found::default()
            };
            assert_eq!(decide(&layered, windows), (system, Source::ProjectLayer));
            // .gitattributes over the layer; text=auto is the system's.
            for (eol, ends) in [
                (GitEol::Lf, LineEnding::Lf),
                (GitEol::Crlf, LineEnding::Crlf),
                (GitEol::Native, system),
            ] {
                let attributed = Found {
                    gitattributes: Some(eol),
                    layer: Some(LineSeparator::Crlf),
                    setting: LineSeparator::Crlf,
                    ..Found::default()
                };
                assert_eq!(decide(&attributed, windows), (ends, Source::GitAttributes));
            }
            // .editorconfig over everything.
            let all = Found {
                editorconfig: Some(LineEnding::Cr),
                gitattributes: Some(GitEol::Crlf),
                layer: Some(LineSeparator::Crlf),
                setting: LineSeparator::Crlf,
            };
            assert_eq!(
                decide(&all, windows),
                (LineEnding::Cr, Source::EditorConfig)
            );
        }
    }

    #[test]
    fn git_s_answer_is_read_as_git_means_it() {
        let answer = |eol: &str, text: &str| {
            parse_check_attr(format!("a.txt\0eol\0{eol}\0a.txt\0text\0{text}\0").as_bytes())
        };
        assert_eq!(answer("crlf", "set"), Some(GitEol::Crlf));
        assert_eq!(answer("lf", "unspecified"), Some(GitEol::Lf));
        assert_eq!(answer("crlf", "auto"), Some(GitEol::Crlf));
        assert_eq!(answer("unspecified", "auto"), Some(GitEol::Native));
        assert_eq!(answer("unspecified", "set"), Some(GitEol::Native));
        assert_eq!(answer("unspecified", "unspecified"), None);
        // -text (binary): git converts nothing, whatever eol says.
        assert_eq!(answer("crlf", "unset"), None);
        assert_eq!(answer("unspecified", "unset"), None);
        assert_eq!(parse_check_attr(b""), None);
    }

    #[test]
    fn git_is_asked_only_with_a_gitattributes_file_inside_the_repository() {
        let dir = std::env::temp_dir().join(format!("devtabd-eol-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        let file = repo.join("src/deep/new.txt");
        // No repository: no.
        assert!(!gitattributes_on_the_way(&file));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        // A repository without the file: no; one above the repository's top does not count.
        std::fs::write(dir.join(".gitattributes"), "* text eol=crlf\n").unwrap();
        assert!(!gitattributes_on_the_way(&file));
        // At the top, or on the way: yes.
        std::fs::write(repo.join(".gitattributes"), "* text eol=crlf\n").unwrap();
        assert!(gitattributes_on_the_way(&file));
        std::fs::remove_file(repo.join(".gitattributes")).unwrap();
        std::fs::write(repo.join("src/.gitattributes"), "*.sh eol=lf\n").unwrap();
        assert!(gitattributes_on_the_way(&file));
        // A folder named .gitattributes is not one.
        std::fs::remove_file(repo.join("src/.gitattributes")).unwrap();
        std::fs::create_dir_all(repo.join("src/deep/.gitattributes")).unwrap();
        assert!(!gitattributes_on_the_way(&file));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
