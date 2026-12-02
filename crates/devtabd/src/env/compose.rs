//! The environment of the companion's own git and of the hooks it runs (§6.3, S10), composed for every run from
//! three parts and nothing else:
//!
//! 1. what was captured from the login shell (`PATH`, `LANG`, `LC_CTYPE`, `GNUPGHOME`, and the names the person
//!    added with `devtab env keep NAME`), or the default `PATH` when nothing was captured;
//! 2. what the person added: folders in front of `PATH` (`devtab env path-add [--project]`) and, for one project,
//!    variables with their values (`devtab env keep --project NAME=VALUE`);
//! 3. what the supervisor sets itself, last, so that nothing above can change it: `HOME` (the state's home
//!    folder), `USER`, `LOGNAME`, `SHELL`, `TMPDIR` and `SSH_AUTH_SOCK` from its own environment (the launchd
//!    agent's), `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=:`, `GIT_PAGER=cat`, `SSH_ASKPASS_REQUIRE=never`.
//!
//! Forbidden names (`capture::forbidden`: `GIT_*`, `DYLD_*`, `NODE_OPTIONS`, `BASH_ENV`, `HOME`, `XDG_CONFIG_HOME`,
//! …) are dropped at every step, also from a `config.toml` edited by hand. `PATH` keeps only absolute entries,
//! once each; captured entries inside an added project are dropped (hooks run in the project's root and would
//! find programs among its files), an added one is kept only when the person said so (`--inside-project`).
//! `LC_ALL` is not set. The git that runs is the first `git` of the captured `PATH`, else the system's default.

use crate::config::{CapturedEnv, GlobalEnv, ProjectEnv};
use crate::env::capture::forbidden;
use crate::sys;
use std::path::{Path, PathBuf};

/// The names the supervisor sets itself: never taken from the login shell or from the person.
pub const SET_BY_SUPERVISOR: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "SSH_AUTH_SOCK",
    "GIT_TERMINAL_PROMPT",
    "GIT_EDITOR",
    "GIT_PAGER",
    "SSH_ASKPASS_REQUIRE",
];

/// The values the supervisor gives git and its hooks so that nothing waits for an answer nobody can give.
pub const FIXED: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_EDITOR", ":"),
    ("GIT_PAGER", "cat"),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// Taken from the supervisor's own environment (the launchd agent's, as `devtabd` was started:
/// `env::inherited`) when set.
pub const FROM_SUPERVISOR: &[&str] = &["USER", "LOGNAME", "SHELL", "TMPDIR", "SSH_AUTH_SOCK"];

/// What the supervisor takes from itself: the home folder of its state, and the variables of
/// [`FROM_SUPERVISOR`] from its process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    pub home: PathBuf,
    pub from_process: Vec<(String, String)>,
    /// Set only by a test (never from the configuration, the page or `devtab`): variables that keep the test's
    /// git away from the machine's own configuration (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`).
    pub test_only: Vec<(String, String)>,
}

impl Base {
    /// The supervisor's own: `home` and its process's variables.
    pub fn from_process(home: &Path) -> Self {
        let from_process = FROM_SUPERVISOR
            .iter()
            .filter_map(|name| {
                let value = crate::env::inherited::var(name)?;
                (!value.is_empty() && !value.chars().any(char::is_control))
                    .then(|| ((*name).to_owned(), value))
            })
            .collect();
        Self {
            home: home.to_path_buf(),
            from_process,
            test_only: Vec::new(),
        }
    }
}

/// The environment of one run of git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composed {
    /// The git to run.
    pub git: PathBuf,
    /// The folders of `PATH`, in order.
    pub path: Vec<String>,
    /// Every variable, `PATH` included; nothing else reaches git or a hook.
    pub vars: Vec<(String, String)>,
    /// When the environment was captured; `None` when the default `PATH` is used.
    pub captured_ms: Option<u64>,
}

impl Composed {
    /// The value of a variable.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Whether a variable may come from the shell or the person: a well-formed name, not forbidden, not one the
/// supervisor sets, not `PATH` (composed separately), and a value without control characters.
fn may_pass(name: &str, value: &str) -> bool {
    check_name(name).is_ok() && check_value(value).is_ok()
}

fn executable(p: &Path) -> bool {
    p.is_absolute() && std::fs::metadata(p).is_ok_and(|m| crate::sys::is_executable(p, &m))
}

/// Whether `entry` lies inside one of `roots` (canonical roots of added projects).
pub fn inside_a_project(entry: &str, roots: &[PathBuf]) -> bool {
    let path = Path::new(entry);
    let canonical =
        devtab_companion_api::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    roots
        .iter()
        .any(|r| canonical.starts_with(r) || path.starts_with(r))
}

/// Composes the environment of git for one project (`project` holds its additions; `roots` every added project's
/// canonical root).
pub fn compose(
    captured: Option<&CapturedEnv>,
    global: &GlobalEnv,
    project: &ProjectEnv,
    roots: &[PathBuf],
    base: &Base,
) -> Composed {
    let mut path: Vec<String> = Vec::new();
    let push = |entry: &str, path: &mut Vec<String>| {
        if check_folder_text(entry).is_ok() && !path.iter().any(|e| e == entry) {
            path.push(entry.to_owned());
        }
    };
    // The person's additions were checked when added (inside a project only with `--inside-project`).
    for entry in project.path_add.iter().chain(&global.path_add) {
        push(entry, &mut path);
    }
    match captured {
        Some(env) => {
            for entry in &env.path {
                if !inside_a_project(entry, roots) {
                    push(entry, &mut path);
                }
            }
        }
        None => {
            for entry in sys::folders::DEFAULT_TOOL_PATH {
                push(entry, &mut path);
            }
        }
    }
    let mut vars: Vec<(String, String)> = Vec::new();
    let set = |name: &str, value: &str, vars: &mut Vec<(String, String)>| {
        vars.retain(|(k, _)| k != name);
        vars.push((name.to_owned(), value.to_owned()));
    };
    if let Some(env) = captured {
        for (k, v) in &env.vars {
            if may_pass(k, v) {
                set(k, v, &mut vars);
            }
        }
    }
    for (k, v) in &project.keep {
        if may_pass(k, v) {
            set(k, v, &mut vars);
        }
    }
    set("PATH", &path.join(sys::PATH_SEPARATOR), &mut vars);
    // The supervisor's own, last.
    set("HOME", &base.home.to_string_lossy(), &mut vars);
    for (k, v) in &base.from_process {
        if FROM_SUPERVISOR.contains(&k.as_str()) {
            set(k, v, &mut vars);
        }
    }
    for (k, v) in FIXED {
        set(k, v, &mut vars);
    }
    for (k, v) in &base.test_only {
        set(k, v, &mut vars);
    }
    let git = captured
        .and_then(|e| e.git.clone())
        .filter(|g| executable(g))
        .unwrap_or_else(|| PathBuf::from(sys::folders::DEFAULT_GIT));
    Composed {
        git,
        path,
        vars,
        captured_ms: captured.map(|e| e.captured_ms),
    }
}

/// Why a name or a folder is refused, in words for the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

/// A name `devtab env keep` accepts.
pub fn check_name(name: &str) -> Result<(), Refused> {
    let well_formed = !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !well_formed {
        return Err(Refused(format!(
            "`{}` is not a variable name (letters, digits and _, not starting with a digit)",
            name.chars().take(64).collect::<String>()
        )));
    }
    if name == "PATH" {
        return Err(Refused(
            "PATH is composed by the companion: add folders with `devtab env path-add`".into(),
        ));
    }
    if SET_BY_SUPERVISOR.contains(&name) {
        return Err(Refused(format!(
            "{name} is set by the companion itself and cannot be changed"
        )));
    }
    if forbidden(name) {
        return Err(Refused(format!(
            "{name} is never kept: it changes what git runs, where git looks or what a program loads"
        )));
    }
    Ok(())
}

/// A value `devtab env keep --project NAME=VALUE` accepts.
pub fn check_value(value: &str) -> Result<(), Refused> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(Refused(
            "a value has at most 4096 bytes and no control characters".into(),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn check_folder_text(entry: &str) -> Result<(), Refused> {
    let normal = entry.starts_with('/')
        && entry.len() <= 4096
        && !entry.contains(':')
        && !entry.chars().any(char::is_control)
        && (entry == "/"
            || entry[1..]
                .trim_end_matches('/')
                .split('/')
                .all(|s| !matches!(s, "" | "." | "..")));
    if normal {
        Ok(())
    } else {
        Err(Refused(
            "a PATH folder is an absolute path without `:`, `.` or `..` segments and control characters".into(),
        ))
    }
}

/// Windows: a drive's absolute path (`devtab_companion_api::platform::check_absolute`), without `;` (the separator
/// of `PATH`), `.` or `..` segments and control characters.
#[cfg(windows)]
fn check_folder_text(entry: &str) -> Result<(), Refused> {
    let root = 3.min(entry.len());
    let normal = devtab_companion_api::platform::check_absolute(entry).is_ok()
        && entry.as_bytes().get(1) == Some(&b':')
        && entry.len() <= 4096
        && !entry.contains(';')
        && !entry.chars().any(char::is_control)
        && (entry.len() == root
            || entry[root..]
                .trim_end_matches(['\\', '/'])
                .split(['\\', '/'])
                .all(|s| !matches!(s, "" | "." | "..")));
    if normal {
        Ok(())
    } else {
        Err(Refused(
            "a PATH folder is a drive's absolute path without `;`, `.` or `..` segments and control characters".into(),
        ))
    }
}

/// A folder `devtab env path-add` accepts: absolute and normal; inside an added project only with
/// `inside_project` (hooks run in the project's root and would run programs from its files).
pub fn check_folder(entry: &str, roots: &[PathBuf], inside_project: bool) -> Result<(), Refused> {
    check_folder_text(entry)?;
    if inside_a_project(entry, roots) && !inside_project {
        return Err(Refused(
            "the folder is inside an added project: hooks would run programs from the project's own files; add \
             `--inside-project` if that is what you want"
                .into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::collections::BTreeMap;

    fn base() -> Base {
        Base {
            home: "/h".into(),
            from_process: vec![
                ("USER".into(), "u".into()),
                ("TMPDIR".into(), "/t".into()),
                ("SSH_AUTH_SOCK".into(), "/s".into()),
            ],
            test_only: Vec::new(),
        }
    }

    #[cfg(unix)]
    fn names(c: &Composed) -> Vec<&str> {
        let mut n: Vec<&str> = c.vars.iter().map(|(k, _)| k.as_str()).collect();
        n.sort_unstable();
        n
    }

    #[test]
    #[cfg(unix)] // unix folders
    fn only_the_listed_variables_and_the_supervisor_s_own_win() {
        let captured = CapturedEnv {
            captured_ms: 7,
            path: vec!["/opt/x/bin".into(), "/usr/bin".into(), "/r/proj/bin".into()],
            vars: BTreeMap::from([
                ("LANG".to_owned(), "en_US.UTF-8".to_owned()),
                // Hand-edited config.toml: none of these may pass.
                ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
                ("DYLD_INSERT_LIBRARIES".to_owned(), "/x.dylib".to_owned()),
                ("HOME".to_owned(), "/elsewhere".to_owned()),
                ("PATH".to_owned(), "/evil".to_owned()),
            ]),
            git: None,
        };
        let project = ProjectEnv {
            path_add: vec!["/opt/node/bin".into()],
            keep: BTreeMap::from([
                ("NODE_ENV".to_owned(), "test".to_owned()),
                ("GIT_SSH_COMMAND".to_owned(), "evil".to_owned()),
                ("USER".to_owned(), "someone-else".to_owned()),
                ("GIT_TERMINAL_PROMPT".to_owned(), "1".to_owned()),
            ]),
        };
        let global = GlobalEnv {
            path_add: vec!["/opt/shared/bin".into(), "relative/bin".into()],
            keep: Vec::new(),
        };
        let c = compose(
            Some(&captured),
            &global,
            &project,
            &[PathBuf::from("/r/proj")],
            &base(),
        );
        assert_eq!(
            c.path,
            ["/opt/node/bin", "/opt/shared/bin", "/opt/x/bin", "/usr/bin"]
        );
        assert_eq!(
            names(&c),
            [
                "GIT_EDITOR",
                "GIT_PAGER",
                "GIT_TERMINAL_PROMPT",
                "HOME",
                "LANG",
                "NODE_ENV",
                "PATH",
                "SSH_ASKPASS_REQUIRE",
                "SSH_AUTH_SOCK",
                "TMPDIR",
                "USER"
            ]
        );
        assert_eq!(c.get("HOME"), Some("/h"));
        assert_eq!(c.get("USER"), Some("u"));
        assert_eq!(c.get("GIT_TERMINAL_PROMPT"), Some("0"));
        assert_eq!(c.get("GIT_EDITOR"), Some(":"));
        assert_eq!(c.get("LC_ALL"), None);
        assert_eq!(c.captured_ms, Some(7));
    }

    #[test]
    fn without_a_capture_the_default_path_and_git() {
        let c = compose(
            None,
            &GlobalEnv::default(),
            &ProjectEnv::default(),
            &[],
            &base(),
        );
        assert_eq!(c.path, sys::folders::DEFAULT_TOOL_PATH);
        assert_eq!(c.git, PathBuf::from(sys::folders::DEFAULT_GIT));
        assert_eq!(c.captured_ms, None);
    }

    #[test]
    fn env_keep_refuses_what_changes_git_or_the_supervisor_s_own() {
        for name in [
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_VALUE_0",
            "GIT_CONFIG_PARAMETERS",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_EXEC_PATH",
            "GIT_SSH",
            "GIT_SSH_COMMAND",
            "GIT_ASKPASS",
            "GIT_TRACE",
            "GIT_TRACE2_EVENT",
            "GIT_CURL_VERBOSE",
            "DYLD_INSERT_LIBRARIES",
            "DYLD_LIBRARY_PATH",
            "NODE_OPTIONS",
            "BASH_ENV",
            "ENV",
            "PYTHONSTARTUP",
            "PERL5OPT",
            "RUBYOPT",
            "XDG_CONFIG_HOME",
            "SSH_ASKPASS",
            "SSH_ASKPASS_REQUIRE",
            "HOME",
            "USER",
            "LOGNAME",
            "SHELL",
            "TMPDIR",
            "SSH_AUTH_SOCK",
            "GIT_TERMINAL_PROMPT",
            "GIT_EDITOR",
            "GIT_PAGER",
            "PATH",
            "",
            "1X",
            "A-B",
            "A=B",
        ] {
            assert!(check_name(name).is_err(), "{name}");
        }
        for name in ["NODE_ENV", "JAVA_HOME", "_X", "LC_ALL", "VOLTA_HOME"] {
            assert!(check_name(name).is_ok(), "{name}");
        }
        assert!(check_value("a\nb").is_err());
        assert!(check_value("plain value").is_ok());
    }

    #[test]
    #[cfg(unix)] // unix folders
    fn path_add_takes_absolute_folders_and_inside_a_project_only_when_told() {
        let roots = [PathBuf::from("/r/proj")];
        for bad in ["", "bin", "./bin", "/a/../b", "/a/./b", "/a:b", "/a\n"] {
            assert!(check_folder(bad, &roots, true).is_err(), "{bad:?}");
        }
        assert!(check_folder("/opt/node/bin", &roots, false).is_ok());
        assert!(check_folder("/r/proj/node_modules/.bin", &roots, false).is_err());
        assert!(check_folder("/r/proj/node_modules/.bin", &roots, true).is_ok());
        assert!(check_folder("/r/project-other/bin", &roots, false).is_ok());
    }
}
