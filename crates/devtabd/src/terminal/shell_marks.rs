//! The companion's marks of a shell's prompts and commands (OSC 133), when the page asks (`terminal.open` with
//! `shellMarks`): how the request of a page's shell changes so that the shell marks them, without a change to the
//! person's files. A seam (`ShellMarks`): the default writes the companion's own scripts into the state folder
//! (`shell/`) and starts the shell so that it reads them first; the marks themselves are
//! `devtab_companion_api::shell_marks`, the text `devtab shell-integration` prints.
//!
//! - zsh: `ZDOTDIR` names the companion's folder, whose `.zshenv` gives the person's `ZDOTDIR` back (or none), runs
//!   their `.zshenv` and the marks; zsh then reads the person's other files from their own `ZDOTDIR`.
//! - bash: POSIX mode with `ENV` naming the companion's script, which turns the mode off, gives `ENV` back and reads
//!   the person's files as bash would (a login shell: `/etc/profile`, then the first of `~/.bash_profile`,
//!   `~/.bash_login`, `~/.profile`). `HISTFILE` is set to bash's own default when the person has none, for POSIX
//!   mode's is another, and is no longer exported afterwards. The system's own bash that reads no `ENV`
//!   (`sys::SYSTEM_BASH_WITHOUT_ENV`: macOS's `/bin/bash`, Apple's 3.2, reads the login files in its place, still in
//!   POSIX mode) is started as no login shell, with `--rcfile` naming the same script, which then reads the login
//!   files itself (`DEVTAB_SHELL_LOGIN`); that bash is not a login shell then (`logout`, `~/.bash_logout`). It keeps
//!   `--posix` and `ENV` too, so that a bash there that does read `ENV` reads the script all the same, and once:
//!   in POSIX mode bash reads no `--rcfile`.
//! - fish: the companion's folder first in `XDG_DATA_DIRS`: fish reads its `vendor_conf.d`, which gives the person's
//!   `XDG_DATA_DIRS` back (or none).
//! - PowerShell: a command after the person's profile (`-NoExit -Command`).
//!
//! Any other shell (sh, dash, ksh, tcsh, csh, cmd) is `unsupported`: there is no way without the person's files.

use super::pty::PtyRequest;
use super::shell::{same_name, shell_name};
use devtab_companion_api::methods::ShellMarksState;
use devtab_companion_api::shell_marks::MarkedShell;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// How a page's shell is made to mark its prompts and commands.
pub trait ShellMarks: Send + Sync {
    /// Changes the request so that the shell marks them, and says whether it will: `On`, `Unsupported` (a shell
    /// without a way), `Off` (the way failed; the request is then unchanged).
    fn apply(&self, request: &mut PtyRequest) -> ShellMarksState;
}

/// No marks at all (a registry built without a state folder).
pub struct NoMarks;

impl ShellMarks for NoMarks {
    fn apply(&self, _request: &mut PtyRequest) -> ShellMarksState {
        ShellMarksState::Off
    }
}

/// The companion's own scripts in a folder of the state (`Layout::shell`), written when a shell first needs them
/// and again whenever one differs from this companion's (another version wrote it, or it was changed).
pub struct CompanionScripts {
    dir: PathBuf,
    /// The bash that reads no `ENV` in an interactive shell: the system's own (`sys::SYSTEM_BASH_WITHOUT_ENV`).
    bash_without_env: Option<PathBuf>,
}

/// The variables the companion's scripts read and remove: the person's own value of what the companion changed.
pub const BEFORE_ZDOTDIR: &str = "DEVTAB_SHELL_ZDOTDIR";
pub const BEFORE_ENV: &str = "DEVTAB_SHELL_ENV";
pub const BEFORE_XDG_DATA_DIRS: &str = "DEVTAB_SHELL_XDG_DATA_DIRS";
/// Set for bash and fish: the companion started this shell to read its script.
pub const STARTED_BASH: &str = "DEVTAB_SHELL_BASH";
pub const STARTED_FISH: &str = "DEVTAB_SHELL_FISH";
/// Set for a bash that reads no `ENV`, started with `--rcfile` in place of the login shell asked for: the script
/// reads the login files itself.
pub const STARTED_LOGIN: &str = "DEVTAB_SHELL_LOGIN";
/// Set when the companion set `HISTFILE` itself: the script stops exporting it.
pub const SET_HISTFILE: &str = "DEVTAB_SHELL_HISTFILE";

/// The defaults of `XDG_DATA_DIRS` by its specification, kept after the companion's folder when the person has none.
const XDG_DATA_DIRS_DEFAULT: &str = "/usr/local/share:/usr/share";

const START_BASH: &str = include_str!("shell_marks/start.bash");
const ZSHENV: &str = include_str!("shell_marks/zshenv.zsh");
const START_FISH: &str = include_str!("shell_marks/start.fish");

impl CompanionScripts {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            bash_without_env: crate::sys::SYSTEM_BASH_WITHOUT_ENV.map(PathBuf::from),
        }
    }

    /// The same, with `bash` taken for the bash that reads no `ENV` in place of the system's own: a test's way to
    /// start a bash as macOS's own is started, on every system.
    #[cfg(test)]
    pub fn with_bash_without_env(dir: PathBuf, bash: Option<PathBuf>) -> Self {
        Self {
            dir,
            bash_without_env: bash,
        }
    }

    /// Whether `program` is the bash that reads no `ENV`: that path, or a symlink to it.
    fn reads_no_env(&self, program: &Path) -> bool {
        self.bash_without_env.as_deref().is_some_and(|bash| {
            program == bash || std::fs::canonicalize(program).is_ok_and(|real| real == bash)
        })
    }

    /// The files of one shell: each one's path under the folder and its text.
    pub fn files(shell: MarkedShell) -> Vec<(&'static str, String)> {
        match shell {
            MarkedShell::Bash => vec![(
                "bash/devtab.bash",
                format!("{START_BASH}\n{}", MarkedShell::Bash.marks()),
            )],
            MarkedShell::Zsh => vec![
                ("zsh/.zshenv", ZSHENV.to_owned()),
                ("zsh/devtab.zsh", MarkedShell::Zsh.marks().to_owned()),
            ],
            MarkedShell::Fish => vec![(
                "xdg/fish/vendor_conf.d/devtab.fish",
                format!("{START_FISH}\n{}", MarkedShell::Fish.marks()),
            )],
            MarkedShell::Pwsh => vec![("pwsh/devtab.ps1", MarkedShell::Pwsh.marks().to_owned())],
        }
    }

    /// Writes the shell's files that are missing or differ: every folder 0700, every file 0600.
    pub fn ensure(&self, shell: MarkedShell) -> io::Result<()> {
        crate::dirs::ensure_private_dir(&self.dir)?;
        for (relative, text) in Self::files(shell) {
            let path = self.dir.join(relative);
            let mut folder = self.dir.clone();
            let parts: Vec<&str> = relative.split('/').collect();
            for part in &parts[..parts.len() - 1] {
                folder.push(part);
                crate::dirs::ensure_private_dir(&folder)?;
            }
            if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
                crate::dirs::write_private(&path, text.as_bytes())?;
            }
        }
        Ok(())
    }
}

impl ShellMarks for CompanionScripts {
    fn apply(&self, request: &mut PtyRequest) -> ShellMarksState {
        let Some(shell) = MarkedShell::of_program(&shell_name(&request.program)) else {
            return ShellMarksState::Unsupported;
        };
        if let Err(e) = self.ensure(shell) {
            tracing::warn!("terminal: the scripts of the shell's marks could not be written: {e}");
            return ShellMarksState::Off;
        }
        let dir = &self.dir;
        match shell {
            MarkedShell::Zsh => {
                let before = take(&mut request.env, "ZDOTDIR");
                set(
                    &mut request.env,
                    "ZDOTDIR",
                    dir.join("zsh").into_os_string(),
                );
                if let Some(before) = before {
                    set(&mut request.env, BEFORE_ZDOTDIR, before);
                }
            }
            MarkedShell::Bash => {
                let script = dir.join("bash").join("devtab.bash").into_os_string();
                if self.reads_no_env(&request.program) {
                    // A login shell would read the login files and nothing of the companion's: no login shell, but
                    // the script as its `--rcfile`, and the script reads the login files when one was asked for.
                    let login = request.args.len();
                    request.args.retain(|a| a != "-l");
                    if request.args.len() != login {
                        set(&mut request.env, STARTED_LOGIN, OsString::from("1"));
                    }
                    request.args.splice(
                        0..0,
                        [
                            OsString::from("--posix"),
                            OsString::from("--rcfile"),
                            script.clone(),
                        ],
                    );
                } else {
                    request.args.insert(0, OsString::from("--posix"));
                }
                let before = take(&mut request.env, "ENV");
                set(&mut request.env, "ENV", script);
                set(&mut request.env, STARTED_BASH, OsString::from("1"));
                if let Some(before) = before {
                    set(&mut request.env, BEFORE_ENV, before);
                }
                // POSIX mode's history is `~/.sh_history`; the person's is bash's own unless they chose one.
                if get(&request.env, "HISTFILE").is_none()
                    && let Some(home) = get(&request.env, "HOME").filter(|h| !h.is_empty())
                {
                    let file = Path::new(home).join(".bash_history").into_os_string();
                    set(&mut request.env, "HISTFILE", file);
                    set(&mut request.env, SET_HISTFILE, OsString::from("1"));
                }
            }
            MarkedShell::Fish => {
                let before = take(&mut request.env, "XDG_DATA_DIRS");
                let rest = before
                    .clone()
                    .filter(|b| !b.is_empty())
                    .unwrap_or_else(|| OsString::from(XDG_DATA_DIRS_DEFAULT));
                let mut dirs = dir.join("xdg").into_os_string();
                dirs.push(":");
                dirs.push(rest);
                set(&mut request.env, "XDG_DATA_DIRS", dirs);
                set(&mut request.env, STARTED_FISH, OsString::from("1"));
                if let Some(before) = before {
                    set(&mut request.env, BEFORE_XDG_DATA_DIRS, before);
                }
            }
            MarkedShell::Pwsh => {
                let script = dir.join("pwsh").join("devtab.ps1");
                // A single-quoted string of PowerShell: a quote inside is written twice.
                let quoted = script.to_string_lossy().replace('\'', "''");
                request.args.extend(
                    ["-NoLogo", "-NoExit", "-Command"]
                        .into_iter()
                        .map(OsString::from),
                );
                request.args.push(OsString::from(format!(". '{quoted}'")));
            }
        }
        ShellMarksState::On
    }
}

fn get<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    env.iter()
        .find(|(k, _)| same_name(k, name))
        .map(|(_, v)| v.as_os_str())
}

fn take(env: &mut Vec<(OsString, OsString)>, name: &str) -> Option<OsString> {
    let at = env.iter().position(|(k, _)| same_name(k, name))?;
    let (_, value) = env.remove(at);
    env.retain(|(k, _)| !same_name(k, name));
    Some(value)
}

fn set(env: &mut Vec<(OsString, OsString)>, name: &str, value: OsString) {
    env.retain(|(k, _)| !same_name(k, name));
    env.push((OsString::from(name), value));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("devtabd-marks-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn request(program: &str, env: &[(&str, &str)]) -> PtyRequest {
        PtyRequest {
            program: PathBuf::from(program),
            args: vec![OsString::from("-l")],
            cwd: PathBuf::from("/"),
            env: env
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v)))
                .collect(),
            columns: 80,
            rows: 24,
        }
    }

    fn var<'a>(r: &'a PtyRequest, name: &str) -> Option<&'a str> {
        get(&r.env, name).and_then(OsStr::to_str)
    }

    #[test]
    fn a_shell_without_a_way_is_unsupported_and_its_request_unchanged() {
        let folder = Folder::new("none");
        let scripts = CompanionScripts::new(folder.0.join("shell"));
        for program in [
            "/bin/sh",
            "/bin/dash",
            "/bin/ksh",
            "/bin/tcsh",
            "/bin/csh",
            "cmd.exe",
        ] {
            let mut r = request(program, &[("HOME", "/h")]);
            let before = r.clone();
            assert_eq!(
                scripts.apply(&mut r),
                ShellMarksState::Unsupported,
                "{program}"
            );
            assert_eq!(r, before);
        }
        // Nothing was written for them.
        assert!(!folder.0.exists());
        let mut r = request("/bin/zsh", &[]);
        assert_eq!(NoMarks.apply(&mut r), ShellMarksState::Off);
    }

    #[test]
    fn the_scripts_are_private_and_written_again_when_they_differ() {
        let folder = Folder::new("write");
        let dir = folder.0.join("shell");
        let scripts = CompanionScripts::new(dir.clone());
        for shell in MarkedShell::ALL {
            scripts.ensure(shell).unwrap();
            for (relative, text) in CompanionScripts::files(shell) {
                let path = dir.join(relative);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
                #[cfg(unix)]
                assert_eq!(crate::dirs::mode(&path), Some(0o600), "{relative}");
            }
        }
        #[cfg(unix)]
        for folder in [
            "",
            "zsh",
            "bash",
            "xdg",
            "xdg/fish",
            "xdg/fish/vendor_conf.d",
            "pwsh",
        ] {
            assert_eq!(
                crate::dirs::mode(&dir.join(folder)),
                Some(0o700),
                "{folder}"
            );
        }
        let marks = dir.join("zsh/devtab.zsh");
        std::fs::write(&marks, "changed").unwrap();
        scripts.ensure(MarkedShell::Zsh).unwrap();
        assert_eq!(
            std::fs::read_to_string(&marks).unwrap(),
            MarkedShell::Zsh.marks()
        );
    }

    #[test]
    fn a_folder_that_cannot_be_written_leaves_the_marks_off() {
        let folder = Folder::new("blocked");
        std::fs::create_dir_all(&folder.0).unwrap();
        // A file where the folder would be.
        std::fs::write(folder.0.join("shell"), "").unwrap();
        let scripts = CompanionScripts::new(folder.0.join("shell"));
        let mut r = request("/bin/bash", &[("HOME", "/h")]);
        let before = r.clone();
        assert_eq!(scripts.apply(&mut r), ShellMarksState::Off);
        assert_eq!(r, before);
    }

    #[test]
    fn each_shell_reads_the_companion_s_script_and_keeps_the_person_s_setting_to_give_back() {
        let folder = Folder::new("apply");
        let dir = folder.0.join("shell");
        // Here every bash is taken for one that reads `ENV`, `/bin/bash` on macOS too (the other way: below).
        let scripts = CompanionScripts::with_bash_without_env(dir.clone(), None);

        let mut zsh = request(
            "/usr/bin/zsh",
            &[("HOME", "/h"), ("ZDOTDIR", "/h/.config/zsh")],
        );
        assert_eq!(scripts.apply(&mut zsh), ShellMarksState::On);
        assert_eq!(zsh.args, vec![OsString::from("-l")]);
        assert_eq!(var(&zsh, "ZDOTDIR"), dir.join("zsh").to_str());
        assert_eq!(var(&zsh, BEFORE_ZDOTDIR), Some("/h/.config/zsh"));
        let mut zsh = request("/usr/bin/zsh", &[("HOME", "/h")]);
        scripts.apply(&mut zsh);
        assert_eq!(var(&zsh, BEFORE_ZDOTDIR), None);

        let mut bash = request("/bin/bash", &[("HOME", "/h"), ("ENV", "/h/.env.sh")]);
        assert_eq!(scripts.apply(&mut bash), ShellMarksState::On);
        assert_eq!(
            bash.args,
            vec![OsString::from("--posix"), OsString::from("-l")]
        );
        assert_eq!(
            var(&bash, "ENV"),
            dir.join("bash").join("devtab.bash").to_str()
        );
        assert_eq!(var(&bash, BEFORE_ENV), Some("/h/.env.sh"));
        assert_eq!(var(&bash, STARTED_BASH), Some("1"));
        assert_eq!(
            var(&bash, "HISTFILE"),
            Path::new("/h").join(".bash_history").to_str()
        );
        assert_eq!(var(&bash, SET_HISTFILE), Some("1"));
        let mut bash = request("/bin/bash", &[("HOME", "/h"), ("HISTFILE", "/h/hist")]);
        scripts.apply(&mut bash);
        assert_eq!(var(&bash, "HISTFILE"), Some("/h/hist"));
        assert_eq!(var(&bash, SET_HISTFILE), None);
        assert_eq!(var(&bash, BEFORE_ENV), None);

        let mut fish = request("/usr/bin/fish", &[("XDG_DATA_DIRS", "/opt/share")]);
        assert_eq!(scripts.apply(&mut fish), ShellMarksState::On);
        let want = format!("{}:/opt/share", dir.join("xdg").display());
        assert_eq!(var(&fish, "XDG_DATA_DIRS"), Some(want.as_str()));
        assert_eq!(var(&fish, BEFORE_XDG_DATA_DIRS), Some("/opt/share"));
        let mut fish = request("/usr/bin/fish", &[]);
        scripts.apply(&mut fish);
        let want = format!("{}:{XDG_DATA_DIRS_DEFAULT}", dir.join("xdg").display());
        assert_eq!(var(&fish, "XDG_DATA_DIRS"), Some(want.as_str()));
        assert_eq!(var(&fish, BEFORE_XDG_DATA_DIRS), None);

        let mut pwsh = request("/usr/bin/pwsh", &[]);
        pwsh.args.clear();
        assert_eq!(scripts.apply(&mut pwsh), ShellMarksState::On);
        assert_eq!(&pwsh.args[..3], ["-NoLogo", "-NoExit", "-Command"]);
        assert_eq!(
            pwsh.args[3],
            OsString::from(format!(
                ". '{}'",
                dir.join("pwsh").join("devtab.ps1").display()
            ))
        );
    }

    #[test]
    fn a_bash_that_reads_no_env_gets_the_script_as_its_rcfile_and_reads_the_login_files_from_it() {
        let folder = Folder::new("rcfile");
        let dir = folder.0.join("shell");
        assert_eq!(
            CompanionScripts::new(dir.clone())
                .bash_without_env
                .as_deref(),
            crate::sys::SYSTEM_BASH_WITHOUT_ENV.map(Path::new)
        );
        let scripts =
            CompanionScripts::with_bash_without_env(dir.clone(), Some(PathBuf::from("/bin/bash")));
        let script = dir.join("bash").join("devtab.bash");

        let mut bash = request("/bin/bash", &[("HOME", "/h"), ("ENV", "/h/.env.sh")]);
        assert_eq!(scripts.apply(&mut bash), ShellMarksState::On);
        // No `-l`: a login shell would read the login files and not the script.
        assert_eq!(
            bash.args,
            vec![
                OsString::from("--posix"),
                OsString::from("--rcfile"),
                script.clone().into_os_string()
            ]
        );
        assert_eq!(var(&bash, STARTED_LOGIN), Some("1"));
        // `ENV` too, for a bash there that does read it (in POSIX mode bash reads no `--rcfile`).
        assert_eq!(var(&bash, "ENV"), script.to_str());
        assert_eq!(var(&bash, BEFORE_ENV), Some("/h/.env.sh"));
        assert_eq!(var(&bash, STARTED_BASH), Some("1"));
        assert_eq!(
            var(&bash, "HISTFILE"),
            Path::new("/h").join(".bash_history").to_str()
        );
        assert_eq!(var(&bash, SET_HISTFILE), Some("1"));

        // No login shell asked for: none for the script to stand in for.
        let mut plain = request("/bin/bash", &[("HOME", "/h")]);
        plain.args.clear();
        scripts.apply(&mut plain);
        assert_eq!(plain.args.len(), 3);
        assert_eq!(var(&plain, STARTED_LOGIN), None);

        // Another bash reads `ENV` as a login shell.
        let mut other = request("/opt/bash/bin/bash", &[("HOME", "/h")]);
        scripts.apply(&mut other);
        assert_eq!(
            other.args,
            vec![OsString::from("--posix"), OsString::from("-l")]
        );
        assert_eq!(var(&other, STARTED_LOGIN), None);

        // A symlink to that bash is that bash.
        #[cfg(unix)]
        {
            let real = folder.0.join("real");
            std::fs::create_dir_all(&real).unwrap();
            std::fs::write(real.join("bash"), "").unwrap();
            let link = folder.0.join("link");
            std::fs::create_dir_all(&link).unwrap();
            crate::sys::symlink_file(&real.join("bash"), &link.join("bash")).unwrap();
            let scripts = CompanionScripts::with_bash_without_env(
                dir.clone(),
                Some(real.join("bash").canonicalize().unwrap()),
            );
            let mut linked = request(link.join("bash").to_str().unwrap(), &[("HOME", "/h")]);
            scripts.apply(&mut linked);
            assert_eq!(linked.args[1], "--rcfile");
            assert_eq!(var(&linked, STARTED_LOGIN), Some("1"));
        }
    }

    #[test]
    fn a_quote_in_powershell_s_path_is_written_twice() {
        let folder = Folder::new("quote");
        let scripts = CompanionScripts::new(folder.0.join("it's"));
        let mut pwsh = request("pwsh.exe", &[]);
        pwsh.args.clear();
        assert_eq!(scripts.apply(&mut pwsh), ShellMarksState::On);
        let arg = pwsh.args[3].to_string_lossy().into_owned();
        assert!(arg.contains("it''s"), "{arg}");
        assert!(arg.starts_with(". '") && arg.ends_with('\''), "{arg}");
    }
}
