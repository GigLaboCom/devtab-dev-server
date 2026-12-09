//! Capturing the environment from the login shell (§6.3, S10): `$SHELL -ilc` prints the environment between two
//! markers, in the home folder (not where `devtab` was typed: version managers read the current folder's
//! settings), with a minimal environment, stdin from `/dev/null`, stderr dropped, within 10 seconds — then its
//! whole process group is killed. Only `PATH` (empty and relative entries dropped), `LANG`, `LC_CTYPE` and
//! `GNUPGHOME` are kept; everything else (tokens and keys live in rc files) is dropped at once: never stored,
//! never logged. The first `git` on the captured `PATH` is remembered for the companion's own git.

use crate::clock::Clock;
use crate::sys;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The variables kept.
pub const KEPT: &[&str] = &["PATH", "LANG", "LC_CTYPE", "GNUPGHOME"];

/// Names never taken from a shell or accepted from the person (S10): they change what git runs or where it looks.
/// Data, shared with the composition of git's environment (a later version) and `devtab env keep`.
pub const FORBIDDEN_PREFIXES: &[&str] = &["GIT_", "DYLD_", "SSH_ASKPASS"];
pub const FORBIDDEN_NAMES: &[&str] = &[
    "NODE_OPTIONS",
    "BASH_ENV",
    "ENV",
    "PYTHONSTARTUP",
    "PERL5OPT",
    "RUBYOPT",
    "HOME",
    "XDG_CONFIG_HOME",
];

/// The longest a capture may take.
pub const LIMIT: Duration = Duration::from_secs(10);

/// Whether a name is never taken.
pub fn forbidden(name: &str) -> bool {
    FORBIDDEN_NAMES.contains(&name) || FORBIDDEN_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// What a capture keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub path: Vec<String>,
    /// `LANG`, `LC_CTYPE`, `GNUPGHOME` when the shell set them.
    pub vars: BTreeMap<String, String>,
    pub git: Option<PathBuf>,
}

/// Why nothing was captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    NoShell,
    Start,
    TimedOut,
    NoOutput,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CaptureError::NoShell => "no login shell is known (SHELL is not an absolute path to a program)",
            CaptureError::Start => "the login shell could not be started",
            CaptureError::TimedOut => {
                "the login shell did not finish within 10 seconds; it was stopped (check your shell's startup files)"
            }
            CaptureError::NoOutput => "the login shell printed no environment",
        })
    }
}

/// The login shell to run: `SHELL` of the supervisor when it names a program, else the person's shell from the
/// user database. Never one named by a request.
pub fn login_shell() -> Option<PathBuf> {
    login_shell_from(crate::env::inherited::var_os("SHELL"))
}

/// [`login_shell`] with `shell` as the value of `SHELL` (a terminal session's start environment, `terminal::shell`).
pub fn login_shell_from(shell: Option<std::ffi::OsString>) -> Option<PathBuf> {
    shell
        .map(PathBuf::from)
        .filter(|p| usable(p))
        .or_else(|| sys::user_shell().filter(|p| usable(p)))
}

fn usable(p: &Path) -> bool {
    p.is_absolute() && std::fs::metadata(p).is_ok_and(|m| sys::is_executable(p, &m))
}

fn marker() -> String {
    let mut bytes = [0u8; 8];
    let _ = sys::random_bytes(&mut bytes);
    let hex = bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    });
    format!("__DEVTAB_ENV_{hex}__")
}

/// Runs `shell -ilc` in `home` and keeps what §6.3 names, and the names the person added (`devtab env keep NAME`).
/// `limit` is on `clock` (the supervisor's: a test moves it past the limit instead of waiting).
pub fn capture(
    shell: &Path,
    home: &Path,
    limit: Duration,
    clock: &dyn Clock,
    extra: &[String],
) -> Result<Captured, CaptureError> {
    if !usable(shell) {
        return Err(CaptureError::NoShell);
    }
    let mark = marker();
    let script = format!("printf '%s' '{mark}'; /usr/bin/env -0; printf '%s' '{mark}'");
    let mut vars: Vec<(&str, String)> = vec![
        ("HOME", home.to_string_lossy().into_owned()),
        ("SHELL", shell.to_string_lossy().into_owned()),
        ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".to_owned()),
    ];
    for name in ["USER", "LOGNAME", "TMPDIR"] {
        if let Some(v) = crate::env::inherited::var(name) {
            vars.push((name, v));
        }
    }
    let mut command = Command::new(shell);
    sys::new_process_group(&mut command);
    command
        .args(["-ilc", &script])
        .env_clear()
        .envs(vars)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = sys::spawn(&mut command).map_err(|_| CaptureError::Start)?;
    let group = i32::try_from(child.id()).unwrap_or(0);
    let Some(mut stdout) = child.stdout.take() else {
        sys::kill_group(group);
        let _ = child.wait();
        return Err(CaptureError::Start);
    };
    // Read while waiting: a large environment fills the pipe otherwise.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = (&mut stdout).take(4 << 20).read_to_end(&mut out);
        out
    });
    let deadline = clock
        .now_ms()
        .saturating_add(u64::try_from(limit.as_millis()).unwrap_or(u64::MAX));
    let finished = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if clock.now_ms() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => break false,
        }
    };
    // Whatever the shell left behind in its group (and keeps the pipe open) goes too.
    sys::kill_group(group);
    let _ = child.wait();
    let out = reader.join().unwrap_or_default();
    if !finished {
        return Err(CaptureError::TimedOut);
    }
    let pairs = between_markers(&out, &mark).ok_or(CaptureError::NoOutput)?;
    Ok(keep(&pairs, extra))
}

/// Windows, where no login shell prints an environment: the supervisor's own start environment, which Windows built
/// at login from the person's variables and the system's (the registry's `Environment` keys), kept as a shell's
/// would be. Hooks then see the `PATH` a new terminal sees.
pub fn from_inherited(extra: &[String]) -> Captured {
    keep(&windows_pairs(crate::env::inherited::vars()), extra)
}

/// The pairs of an environment, `Path` (Windows writes any case) named `PATH` as [`keep`] knows it.
fn windows_pairs(vars: Vec<(std::ffi::OsString, std::ffi::OsString)>) -> Vec<(String, String)> {
    vars.into_iter()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .map(|(k, v)| {
            if k.eq_ignore_ascii_case("PATH") {
                ("PATH".to_owned(), v)
            } else {
                (k, v)
            }
        })
        .collect()
}

/// The `NAME=value` pairs printed by `env -0` between the two markers.
pub fn between_markers(out: &[u8], mark: &str) -> Option<Vec<(String, String)>> {
    let mark = mark.as_bytes();
    let start = out.windows(mark.len()).position(|w| w == mark)? + mark.len();
    let len = out[start..].windows(mark.len()).position(|w| w == mark)?;
    Some(
        out[start..start + len]
            .split(|&b| b == 0)
            .filter_map(|entry| {
                let text = std::str::from_utf8(entry).ok()?;
                let (k, v) = text.split_once('=')?;
                (!k.is_empty()).then(|| (k.to_owned(), v.to_owned()))
            })
            .collect(),
    )
}

/// Keeps the named variables (§6.3 and `extra`, the names the person added), cleans `PATH`, finds `git`. A
/// forbidden name or one the supervisor sets itself is never kept, whatever `extra` says.
pub fn keep(pairs: &[(String, String)], extra: &[String]) -> Captured {
    let mut vars = BTreeMap::new();
    let mut path = Vec::new();
    for (k, v) in pairs {
        let named = KEPT.contains(&k.as_str()) || extra.iter().any(|e| e == k);
        if !named
            || forbidden(k)
            || crate::env::compose::SET_BY_SUPERVISOR.contains(&k.as_str())
            || v.chars().any(char::is_control)
        {
            continue;
        }
        if k == "PATH" {
            path = clean_path(v);
        } else {
            vars.insert(k.clone(), v.clone());
        }
    }
    let git = find_git(&path);
    Captured { path, vars, git }
}

/// `PATH` without empty, relative and repeated entries (hooks run in the project's root and would find programs
/// among its files).
pub fn clean_path(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in std::env::split_paths(raw) {
        let Some(entry) = entry.to_str() else {
            continue;
        };
        if std::path::Path::new(entry).is_absolute() && !out.iter().any(|e| e == entry) {
            out.push(entry.to_owned());
        }
    }
    out
}

/// The first executable `git` on a `PATH`.
pub fn find_git(path: &[String]) -> Option<PathBuf> {
    let git = sys::executable_name("git");
    path.iter()
        .map(|d| Path::new(d).join(&*git))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| sys::is_executable(p, &m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_path_in_any_case_is_kept_as_path() {
        let pairs = windows_pairs(vec![
            ("Path".into(), "x".into()),
            ("LANG".into(), "de_DE".into()),
        ]);
        assert_eq!(pairs[0], ("PATH".to_owned(), "x".to_owned()));
        assert_eq!(pairs[1].0, "LANG");
    }

    #[test]
    #[cfg(unix)] // a unix PATH (`:` between folders)
    fn only_the_named_variables_are_kept_and_path_is_cleaned() {
        let pairs: Vec<(String, String)> = [
            ("PATH", "/opt/x/bin::relative/bin:/usr/bin:.:/opt/x/bin"),
            ("LANG", "en_US.UTF-8"),
            ("LC_CTYPE", "UTF-8"),
            ("API_TOKEN", "not-to-be-kept"),
            ("GIT_CONFIG_COUNT", "1"),
            ("DYLD_INSERT_LIBRARIES", "/x.dylib"),
            ("NODE_OPTIONS", "--require /x.js"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let c = keep(&pairs, &[]);
        assert_eq!(c.path, ["/opt/x/bin", "/usr/bin"]);
        assert_eq!(
            c.vars.keys().collect::<Vec<_>>(),
            ["LANG", "LC_CTYPE"],
            "only the named variables"
        );
        // Windows looks for `git.exe` and finds none in these folders.
        #[cfg(unix)]
        assert_eq!(c.git.as_deref(), Some(Path::new("/usr/bin/git")));
    }

    #[test]
    fn forbidden_names_are_data() {
        for name in [
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GIT_SSH_COMMAND",
            "DYLD_LIBRARY_PATH",
            "NODE_OPTIONS",
            "BASH_ENV",
            "XDG_CONFIG_HOME",
            "SSH_ASKPASS_REQUIRE",
            "HOME",
        ] {
            assert!(forbidden(name), "{name}");
        }
        for name in KEPT {
            assert!(!forbidden(name), "{name}");
        }
    }

    #[test]
    fn the_environment_is_read_between_the_markers_only() {
        let out = b"motd noise\n__M__PATH=/usr/bin\0LANG=C\0X\0=bad\0__M__trailing";
        let pairs = between_markers(out, "__M__").unwrap();
        assert_eq!(
            pairs,
            [
                ("PATH".to_owned(), "/usr/bin".to_owned()),
                ("LANG".to_owned(), "C".to_owned())
            ]
        );
        assert!(between_markers(b"no markers", "__M__").is_none());
    }
}
