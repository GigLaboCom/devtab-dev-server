//! `devtab-git`: the second name of `devtab`, the git of the server inside `devtabd` when `[server] git =
//! "devtab-git"` (the default; `devtab server git`). `devtabd` names it to the server in `OPENIDEA_GIT`, and the
//! server runs it wherever it would run git, with git's arguments. Called by that name, `devtab` does only this: it
//! marks every descriptor above 2 close-on-exec (`devtab_fds`, the sweep `devtabd` makes for its own children) and
//! execs the git the server would have run itself — the first `git` on `PATH` (the server's fixed `PATH`), itself
//! skipped — with the same arguments, environment and standard streams. A descriptor that another thread of the
//! server's process was opening when it started `devtab-git` (S19) ends here and never reaches git.
//!
//! It needs nothing from the companion beyond that: no argument, no variable of its own. It answers nothing itself
//! (not `--help`, not `--version`: those go to git as well).

use devtab_server_client::setup::SERVER_PATH;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The name `devtab` answers to as the server's git; `packaging/install-dev.sh` makes it a link to `devtab`.
pub const NAME: &str = "devtab-git";

/// Whether this process was started as [`NAME`] (by the file name it was started by, not its target).
pub fn invoked_as() -> bool {
    std::env::args_os()
        .next()
        .is_some_and(|arg0| Path::new(&arg0).file_name() == Some(OsStr::new(NAME)))
}

/// The first executable `git` in the folders of `path`, as the server's own lookup (`which git`) finds it, skipping
/// `me` (by canonical path: a `git` that is this program under another name).
pub fn find_git(path: &OsStr, me: Option<&Path>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    let me = me.and_then(|m| std::fs::canonicalize(m).ok());
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("git"))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                && std::fs::canonicalize(candidate).ok() != me
        })
}

/// Runs git as above; returns only when it cannot (127: no git found, 126: it could not be run), as a shell does.
pub fn run() -> ExitCode {
    use std::os::unix::process::CommandExt as _;
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let path = std::env::var_os("PATH").unwrap_or_else(|| SERVER_PATH.into());
    let me = std::env::current_exe().ok();
    let Some(git) = find_git(&path, me.as_deref()) else {
        eprintln!("{NAME}: no git on PATH ({})", path.to_string_lossy());
        return ExitCode::from(127);
    };
    devtab_fds::mark_all_above_stderr_close_on_exec();
    // The same first argument as when the server runs git itself: its path. (`/usr/bin/git` is a shim that picks
    // the tool by the name it was started by.)
    let error = std::process::Command::new(&git)
        .arg0(&git)
        .args(args)
        .exec();
    eprintln!("{NAME}: cannot run {}: {error}", git.display());
    ExitCode::from(126)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn git_is_the_first_executable_on_path_and_never_this_program() {
        let dir = std::env::temp_dir().join(format!("devtab-git-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["a", "b", "c"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        // a: not executable; b: this program under the name git; c: a git.
        std::fs::write(dir.join("a/git"), "").unwrap();
        std::fs::write(dir.join("me"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join("me"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(dir.join("me"), dir.join("b/git")).unwrap();
        std::fs::write(dir.join("c/git"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join("c/git"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let path = std::env::join_paths(["relative", "a", "b", "c"].map(|s| {
            if s == "relative" {
                PathBuf::from(s)
            } else {
                dir.join(s)
            }
        }))
        .unwrap();
        assert_eq!(
            find_git(&path, Some(&dir.join("me"))),
            Some(dir.join("c/git"))
        );
        assert_eq!(find_git(&path, None), Some(dir.join("b/git")));
        assert_eq!(find_git(OsStr::new(""), None), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_server_s_path_has_a_git() {
        assert!(find_git(OsStr::new(SERVER_PATH), None).is_some());
    }
}
