//! How the server inside this process runs git (D52, `[server] git`): through `devtab-git`, the second name of
//! `devtab` next to `devtabd` (the default), or directly.
//!
//! The server starts git with its own code, where the supervisor cannot sweep descriptors as it does for its own
//! children (`sys::pass_only_standard_descriptors`); on macOS a pipe or socket another thread is making at that very
//! moment is not close-on-exec yet and would reach git (S19). Through `devtab-git` it ends there instead:
//! `devtab-git` marks every descriptor above 2 close-on-exec (`devtab_fds`) and execs the git the server would have
//! run. The server takes the program from `OPENIDEA_GIT` (`ide_vcs::cli::detected_git`, read once, kept for the whole
//! process), so the choice is made once, when `devtabd` starts and before it sets the server's environment; a change
//! of the setting takes effect at the next start.
//!
//! When the setting asks for `devtab-git` and it is missing or cannot be run, the server is not started (`refused`,
//! the reason in words): falling back to git without the sweep would leave the person thinking it is closed.

use devtab_companion_api::admin::ServerGit;
use std::path::{Path, PathBuf};

/// The file name of the program, next to `devtabd` (a link to `devtab`, made by the install).
pub const PROGRAM: &str = "devtab-git";

/// What this process decided at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerGitStart {
    /// What `config.toml` said at start.
    pub way: ServerGit,
    /// `devtab-git` next to `devtabd` (with [`ServerGit::DevtabGit`]; `None` when `devtabd`'s own folder is unknown).
    pub program: Option<PathBuf>,
    /// Why the server is not started: `devtab-git` was asked for and cannot be used.
    pub problem: Option<String>,
}

impl ServerGitStart {
    /// The way in words, for the debug log.
    pub fn words(&self) -> &'static str {
        match self.way {
            ServerGit::DevtabGit => "through devtab-git",
            ServerGit::Direct => "directly ([server] git = \"direct\")",
        }
    }

    /// What the server's environment names in `OPENIDEA_GIT`: the program, when it is used.
    pub fn openidea_git(&self) -> Option<&Path> {
        match (self.way, &self.problem) {
            (ServerGit::DevtabGit, None) => self.program.as_deref(),
            _ => None,
        }
    }
}

/// `devtab-git` in the folder of the running `devtabd`: the path itself, never its target — the program knows its
/// role by the name it is started by.
pub fn next_to_me() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join(&*crate::sys::executable_name(PROGRAM)))
}

/// Why `program` cannot be the server's git, if it cannot: it must be (or lead by links to) an executable file. The
/// server itself only asks for a file and would otherwise fail on every git it runs.
pub fn check(program: &Path) -> Result<(), String> {
    match std::fs::metadata(program) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{PROGRAM} is missing next to devtabd"))
        }
        Err(e) => Err(format!("{PROGRAM} next to devtabd cannot be read ({e})")),
        Ok(m) if !m.is_file() => Err(format!("{PROGRAM} next to devtabd is not a file")),
        Ok(m) if !crate::sys::is_executable(program, &m) => {
            Err(format!("{PROGRAM} next to devtabd is not executable"))
        }
        Ok(_) => Ok(()),
    }
}

/// The decision at start, from the setting and where `devtab-git` should be.
pub fn decide(way: ServerGit, program: Option<PathBuf>) -> ServerGitStart {
    let problem = match (way, &program) {
        (ServerGit::Direct, _) => None,
        (ServerGit::DevtabGit, None) => Some(format!(
            "{PROGRAM} cannot be found: the folder of devtabd is unknown"
        )),
        (ServerGit::DevtabGit, Some(p)) => check(p).err(),
    }
    .map(|why| refusal(&why));
    ServerGitStart {
        way,
        program,
        problem,
    }
}

/// The server's refusal in words: why, what the setting is, how to repair it and how to switch.
fn refusal(why: &str) -> String {
    format!(
        "{why}, and [server] git = \"devtab-git\" runs the server's git only through it: the server is not started. \
         Install the companion again ({PROGRAM} is a link to devtab), or let the server run git itself: \
         `devtab server git --use direct`, then `devtab stop` and `devtab start`"
    )
}

/// The command that makes a changed setting take effect.
pub const RESTART: &str = "`devtab stop`, then `devtab start`";

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    #[cfg(unix)] // its stand-in is a shell script
    fn devtab_git_is_used_only_when_asked_for_and_present() {
        let dir = std::env::temp_dir().join(format!("devtabd-server-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join(PROGRAM);

        // Missing (no file, then a link to nothing): refused, with the way out named.
        let missing = decide(ServerGit::DevtabGit, Some(program.clone()));
        let problem = missing.problem.clone().unwrap();
        assert!(
            problem.starts_with("devtab-git is missing next to devtabd")
                && problem.contains("devtab server git --use direct")
                && problem.contains("devtab stop"),
            "{problem}"
        );
        assert_eq!(missing.openidea_git(), None);
        std::os::unix::fs::symlink(dir.join("devtab"), &program).unwrap();
        assert!(
            decide(ServerGit::DevtabGit, Some(program.clone()))
                .problem
                .is_some()
        );

        // Present but not executable, then a folder: refused.
        std::fs::write(dir.join("devtab"), "#!/bin/sh\n").unwrap();
        let not_executable = decide(ServerGit::DevtabGit, Some(program.clone()));
        assert!(
            not_executable
                .problem
                .as_deref()
                .is_some_and(|p| p.starts_with("devtab-git next to devtabd is not executable")),
            "{not_executable:?}"
        );
        assert!(
            decide(ServerGit::DevtabGit, Some(dir.clone()))
                .problem
                .is_some_and(|p| p.contains("is not a file"))
        );

        // An executable behind the link: used, by the link's own path.
        std::fs::set_permissions(dir.join("devtab"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let used = decide(ServerGit::DevtabGit, Some(program.clone()));
        assert_eq!(used.problem, None);
        assert_eq!(used.openidea_git(), Some(program.as_path()));

        // Direct: nothing is looked at, nothing named.
        let direct = decide(ServerGit::Direct, None);
        assert_eq!(
            (direct.problem.as_deref(), direct.openidea_git()),
            (None, None)
        );
        assert!(decide(ServerGit::DevtabGit, None).problem.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_is_looked_for_next_to_this_program_by_its_own_name() {
        let found = next_to_me().unwrap();
        assert_eq!(
            found.file_name().unwrap(),
            &*crate::sys::executable_name(PROGRAM)
        );
        assert_eq!(found.parent(), std::env::current_exe().unwrap().parent());
    }
}
