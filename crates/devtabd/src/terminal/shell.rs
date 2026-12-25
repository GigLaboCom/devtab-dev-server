//! Which program a session of the page runs, with which arguments, environment and folder. The program is the
//! person's shell by the companion's rule, never one a request names; its environment is built anew from the one
//! the companion was started with ([`Launch::now`]), not taken from the process, whose environment is the server's
//! (D51).

use super::pty::PtyRequest;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The page's theme, for `COLORFGBG`: programs that do not ask the terminal for its colours (OSC 11) read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Dark,
    Light,
}

/// Shells started as login shells (`-l`), by their name without a path and `.exe`, in any case.
pub const LOGIN_SHELLS: &[&str] = &["zsh", "bash", "sh", "fish", "ksh", "dash", "tcsh", "csh"];

/// Names of the companion's own and of the server's variables, never passed to a shell.
pub const DROPPED_PREFIXES: &[&str] = &["DEVTAB_", "OPENIDEA_"];

/// Names by which programs tell which terminal they run in. They may come from the terminal the companion was
/// started from; a session of the page is not that terminal.
pub const FOREIGN_TERMINAL_NAMES: &[&str] = &[
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "TERM_SESSION_ID",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "VTE_VERSION",
    "KITTY_WINDOW_ID",
    "KITTY_PID",
    "KITTY_PUBLIC_KEY",
    "GHOSTTY_RESOURCES_DIR",
    "GHOSTTY_BIN_DIR",
    "WEZTERM_PANE",
    "WEZTERM_UNIX_SOCKET",
    "ALACRITTY_SOCKET",
    "ALACRITTY_WINDOW_ID",
    "TMUX",
    "TMUX_PANE",
    "STY",
    "COLORFGBG",
    "FORCE_HYPERLINK",
];

/// What every session's environment sets itself. `TERM` is the common one: a name of its own would need its
/// terminfo entry on every machine, over SSH too.
pub const TERM: &str = "xterm-256color";
pub const COLORTERM: &str = "truecolor";
pub const TERM_PROGRAM: &str = "DevTab.Dev";
/// `LANG` when the start environment has none.
pub const DEFAULT_LANG: &str = "en_US.UTF-8";

/// The environment a session is built from: the one the companion was started with; on Linux the one a restart of the
/// companion would give it now.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub vars: Vec<(OsString, OsString)>,
}

impl Launch {
    /// The environment `devtabd` was started with.
    pub fn inherited() -> Self {
        Self {
            vars: crate::env::inherited::vars(),
        }
    }

    /// What a session opened now is built from. On Linux a companion that systemd started asks it anew each time: its
    /// unit starts at log-in, before the desktop's display is known there (`sys::persons_environment`).
    pub fn now() -> Self {
        #[cfg(target_os = "linux")]
        let vars = crate::sys::persons_environment();
        #[cfg(not(target_os = "linux"))]
        let vars = crate::env::inherited::vars();
        Self { vars }
    }

    fn get(&self, name: &str) -> Option<&OsStr> {
        self.vars
            .iter()
            .find(|(k, _)| same_name(k, name))
            .map(|(_, v)| v.as_os_str())
    }

    /// The home folder of the start environment (`HOME`; Windows `USERPROFILE`), not the server's.
    pub fn home(&self) -> PathBuf {
        let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        self.get(name).filter(|v| !v.is_empty()).map_or_else(
            || PathBuf::from(std::path::MAIN_SEPARATOR_STR),
            PathBuf::from,
        )
    }
}

/// The request of a page's session: the shell, its arguments and environment (from the start environment) in `cwd`.
pub fn shell_request(
    cwd: PathBuf,
    columns: u16,
    rows: u16,
    background: Option<Background>,
) -> PtyRequest {
    shell_request_in(&Launch::inherited(), cwd, columns, rows, background)
}

/// [`shell_request`] from a given start environment (the registry's, which a test sets).
pub fn shell_request_in(
    launch: &Launch,
    cwd: PathBuf,
    columns: u16,
    rows: u16,
    background: Option<Background>,
) -> PtyRequest {
    let program = shell_program(launch);
    PtyRequest {
        args: login_args(&program),
        env: environment(launch, &program, background, cfg!(windows)),
        program,
        cwd,
        columns,
        rows,
    }
}

/// The home folder of the environment `devtabd` was started with.
pub fn home_dir() -> PathBuf {
    Launch::inherited().home()
}

/// The shell: on unix the login shell (`SHELL` of the start environment when it names a program, else the account's),
/// `/bin/sh` when there is none; on Windows the server's choice (pwsh, powershell, else `COMSPEC`).
pub fn shell_program(launch: &Launch) -> PathBuf {
    #[cfg(unix)]
    {
        crate::env::capture::login_shell_from(launch.get("SHELL").map(OsStr::to_os_string))
            .unwrap_or_else(|| PathBuf::from("/bin/sh"))
    }
    #[cfg(windows)]
    {
        let _ = launch;
        PathBuf::from(ide_terminal::default_shell_path())
    }
}

/// The shell's name: its file name without `.exe`.
pub fn shell_name(program: &Path) -> String {
    let whole = program.to_string_lossy();
    // Either separator: a Windows path is named the same on every system.
    let name = whole
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned();
    match name.len().checked_sub(4) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") => {
            name[..cut].to_owned()
        }
        _ => name,
    }
}

/// `-l` for the shells of [`LOGIN_SHELLS`], nothing for the others.
pub fn login_args(program: &Path) -> Vec<OsString> {
    let name = shell_name(program);
    if LOGIN_SHELLS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
        vec![OsString::from("-l")]
    } else {
        Vec::new()
    }
}

/// The session's whole environment: the start environment without the companion's, the server's and other
/// terminals' names, then what a session sets itself; on Windows the defaults of Git Bash and PowerShell. Nothing of
/// `env::capture::forbidden` is removed: the person sets those in their terminal themselves.
pub fn environment(
    launch: &Launch,
    program: &Path,
    background: Option<Background>,
    windows: bool,
) -> Vec<(OsString, OsString)> {
    let lang_set = launch.get("LANG").is_some_and(|v| !v.is_empty());
    let mut own: Vec<(&str, String)> = vec![
        ("TERM", TERM.to_owned()),
        ("COLORTERM", COLORTERM.to_owned()),
        ("TERM_PROGRAM", TERM_PROGRAM.to_owned()),
        (
            "TERM_PROGRAM_VERSION",
            devtab_companion_api::COMPANION_VERSION.to_owned(),
        ),
    ];
    if let Some(background) = background {
        let value = match background {
            Background::Dark => "15;0",
            Background::Light => "0;15",
        };
        own.push(("COLORFGBG", value.to_owned()));
    }
    if !lang_set {
        own.push(("LANG", DEFAULT_LANG.to_owned()));
    }
    if !windows {
        own.push(("SHELL", program.to_string_lossy().into_owned()));
    }
    let name = shell_name(program).to_ascii_lowercase();
    let unset = |n: &str| launch.get(n).is_none_or(OsStr::is_empty);
    if windows && matches!(name.as_str(), "bash" | "sh") {
        if unset("MSYSTEM") {
            own.push(("MSYSTEM", "MINGW64".to_owned()));
        }
        if unset("CHERE_INVOKING") {
            own.push(("CHERE_INVOKING", "1".to_owned()));
        }
    }
    if windows && name == "pwsh" && unset("POWERSHELL_UPDATECHECK") {
        own.push(("POWERSHELL_UPDATECHECK", "Off".to_owned()));
    }
    let mut env: Vec<(OsString, OsString)> = launch
        .vars
        .iter()
        .filter(|(k, _)| {
            let text = k.to_string_lossy();
            !DROPPED_PREFIXES.iter().any(|p| starts_with_name(&text, p))
                && !FOREIGN_TERMINAL_NAMES.iter().any(|n| same_name(k, n))
                && !own.iter().any(|(n, _)| same_name(k, n))
        })
        .cloned()
        .collect();
    env.extend(
        own.into_iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    env
}

/// Whether two variable names are one: Windows ignores their case.
pub(crate) fn same_name(name: &OsStr, other: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(other)
    } else {
        name == other
    }
}

fn starts_with_name(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len()).is_some_and(|start| {
        if cfg!(windows) {
            start.eq_ignore_ascii_case(prefix)
        } else {
            start == prefix
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(pairs: &[(&str, &str)]) -> Launch {
        Launch {
            vars: pairs
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v)))
                .collect(),
        }
    }

    fn get<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a str> {
        env.iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| v.to_str())
    }

    #[test]
    fn login_shells_get_dash_l_and_others_nothing() {
        for shell in [
            "/bin/zsh",
            "/usr/local/bin/fish",
            "/bin/sh",
            "C:\\Git\\bin\\bash.exe",
            "BASH.EXE",
        ] {
            assert_eq!(
                login_args(Path::new(shell)),
                vec![OsString::from("-l")],
                "{shell}"
            );
        }
        for shell in ["/usr/bin/nu", "/usr/local/bin/pwsh", "cmd.exe", "/bin/zsh5"] {
            assert!(login_args(Path::new(shell)).is_empty(), "{shell}");
        }
        assert_eq!(shell_name(Path::new("/opt/pwsh.exe")), "pwsh");
    }

    #[test]
    fn foreign_terminal_names_dropped() {
        let l = launch(&[
            ("PATH", "/usr/bin:/bin"),
            ("TERM_PROGRAM", "iTerm.app"),
            ("TERM", "xterm-ghostty"),
            ("LC_TERMINAL", "iTerm2"),
            ("ITERM_SESSION_ID", "w0t0p0"),
            ("WT_SESSION", "1"),
            ("TMUX", "/tmp/tmux-501/default,1,0"),
            ("COLORFGBG", "0;15"),
            ("FORCE_HYPERLINK", "1"),
            ("DEVTAB_TEST_CLOCK", "/x"),
            ("OPENIDEA_SKIP_SHELL_ENV", "1"),
            ("GIT_DIR", "/kept/as/the/person/set/it"),
        ]);
        let env = environment(&l, Path::new("/bin/zsh"), None, false);
        for name in [
            "LC_TERMINAL",
            "ITERM_SESSION_ID",
            "WT_SESSION",
            "TMUX",
            "COLORFGBG",
            "FORCE_HYPERLINK",
            "DEVTAB_TEST_CLOCK",
            "OPENIDEA_SKIP_SHELL_ENV",
        ] {
            assert_eq!(get(&env, name), None, "{name}");
        }
        assert_eq!(get(&env, "TERM_PROGRAM"), Some("DevTab.Dev"));
        assert_eq!(get(&env, "TERM"), Some("xterm-256color"));
        assert_eq!(get(&env, "PATH"), Some("/usr/bin:/bin"));
        assert_eq!(get(&env, "GIT_DIR"), Some("/kept/as/the/person/set/it"));
        assert_eq!(get(&env, "SHELL"), Some("/bin/zsh"));
        assert_eq!(get(&env, "LANG"), Some("en_US.UTF-8"));
        let names: Vec<&OsString> = env.iter().map(|(k, _)| k).collect();
        let mut unique = names.clone();
        unique.dedup();
        assert_eq!(names.len(), unique.len(), "each name once: {names:?}");
        let dark = environment(&l, Path::new("/bin/zsh"), Some(Background::Dark), false);
        assert_eq!(get(&dark, "COLORFGBG"), Some("15;0"));
    }

    #[test]
    fn colorfgbg_by_background() {
        let l = launch(&[("LANG", "de_DE.UTF-8")]);
        let with = |b| environment(&l, Path::new("/bin/sh"), b, false);
        assert_eq!(
            get(&with(Some(Background::Light)), "COLORFGBG"),
            Some("0;15")
        );
        assert_eq!(
            get(&with(Some(Background::Dark)), "COLORFGBG"),
            Some("15;0")
        );
        assert_eq!(get(&with(None), "COLORFGBG"), None);
        assert_eq!(get(&with(None), "LANG"), Some("de_DE.UTF-8"));
    }

    #[test]
    fn windows_defaults_of_git_bash_and_powershell() {
        let l = launch(&[("Path", "C:\\Windows")]);
        let bash = environment(&l, Path::new("C:\\Git\\bin\\bash.exe"), None, true);
        assert_eq!(get(&bash, "MSYSTEM"), Some("MINGW64"));
        assert_eq!(get(&bash, "CHERE_INVOKING"), Some("1"));
        assert_eq!(get(&bash, "SHELL"), None);
        let pwsh = environment(&l, Path::new("C:\\pwsh\\pwsh.exe"), None, true);
        assert_eq!(get(&pwsh, "POWERSHELL_UPDATECHECK"), Some("Off"));
        assert_eq!(get(&pwsh, "MSYSTEM"), None);
        let chosen = launch(&[("MSYSTEM", "UCRT64")]);
        let bash = environment(&chosen, Path::new("bash.exe"), None, true);
        assert_eq!(get(&bash, "MSYSTEM"), Some("UCRT64"));
        assert_eq!(
            get(
                &environment(&l, Path::new("/bin/bash"), None, false),
                "MSYSTEM"
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_shell_is_the_start_environment_s_and_the_home_its_own() {
        let l = launch(&[("SHELL", "/bin/sh"), ("HOME", "/home-of-the-start")]);
        let request = shell_request_in(&l, l.home(), 80, 24, None);
        assert_eq!(request.program, PathBuf::from("/bin/sh"));
        assert_eq!(request.args, vec![OsString::from("-l")]);
        assert_eq!(request.cwd, PathBuf::from("/home-of-the-start"));
        assert_eq!(get(&request.env, "HOME"), Some("/home-of-the-start"));
        // A SHELL that is no program is not taken: the account's shell, or /bin/sh.
        let odd = launch(&[("SHELL", "sh")]);
        assert!(shell_program(&odd).is_absolute());
    }
}
