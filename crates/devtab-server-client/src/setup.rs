//! What the server is given (D5 of the design, D51): its environment, the same set of variables whether it runs
//! inside `devtabd` (which makes its own environment this set at start, before any thread) or as a test's helper
//! process — eight variables, and a ninth, `OPENIDEA_GIT`, when the server runs git through `devtab-git` (D52); and
//! its state folder with the companion's settings. Nothing else is inherited: no
//! `OPENIDEA_TRUSTED_ROOT`, no login shell.

use std::path::{Path, PathBuf};

/// The fixed `PATH` of the server.
#[cfg(unix)]
pub const SERVER_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// The fixed `PATH` of the server on Windows: Git for Windows's `git` in its default place first (the server and
/// `devtab-git` look for `git` on it), then the system's own folders.
#[cfg(windows)]
pub const SERVER_PATH: &str = r"C:\Program Files\Git\cmd;C:\Windows\System32;C:\Windows;C:\Windows\System32\Wbem;C:\Windows\System32\WindowsPowerShell\v1.0";

/// The line ends of the files the server creates, as the companion names them in the server's settings
/// (`lineSeparator`). The companion's setting `[server] line_separator` decides it, `system` resolved by the companion
/// itself (`LineSeparator::crlf_on` in `devtab-companion-api`): the server is never left to pick the system's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NewLineEnds {
    /// LF, as the page sends text. The default.
    #[default]
    Lf,
    /// CRLF.
    Crlf,
}

impl NewLineEnds {
    /// `crlf` or not.
    pub fn crlf(crlf: bool) -> Self {
        if crlf { Self::Crlf } else { Self::Lf }
    }

    /// The value of `lineSeparator` in the server's settings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::Crlf => "crlf",
        }
    }
}

/// How long and how much local history the server keeps for a project, in its own units: working days
/// (`files.localHistoryDays`) and MiB of contents (`files.localHistoryMaxMb`, which the server multiplies by
/// 1024 × 1024). The companion's values in effect for the project (`[history]`, `devtab history keep`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerKeep {
    pub days: u32,
    pub max_mb: u32,
}

impl Default for ServerKeep {
    /// The server's own defaults, which are the companion's: five working days, 512 MiB.
    fn default() -> Self {
        Self {
            days: 5,
            max_mb: 512,
        }
    }
}

/// The server's own settings (`<server home>/config/settings.toml`), written before every start and before every
/// opening of a project; the companion owns that folder, and a change made there by hand is overwritten.
///
/// `EditorConfig` is off. With it on, the pinned server resolves `.editorconfig` files on every `doc_open` — in the
/// project and in every folder above it, up to `/` — and takes `end_of_line` as the document's line ends: a CRLF
/// file under `end_of_line = lf` reads as `lf` and is written back with LF, a file in a project below a folder
/// whose `.editorconfig` says `crlf` gets CRLF, and new files get the `charset` BOM (`tests/editorconfig.rs` shows
/// it). A save must keep the file's own line ends and encoding, so the server keeps what it finds in the file; new
/// files are UTF-8 without a byte order mark.
///
/// The line ends of new files are always named (`line_ends`): the server's own default is the system's, CRLF on
/// Windows. The server takes them only for a file it creates or finds empty; a file with text keeps its own. A
/// project's settings layer (`.openidea/settings.toml`) naming `lineSeparator` is stronger, as the server merges it
/// over these; the supervisor decides each new file's line ends itself (`.editorconfig` and `.gitattributes` first,
/// `devtabd::line_ends`) and tells the server when they differ.
///
/// The history's term and size are always named (`keep`), the defaults too: the server reads this file whenever it
/// opens a project and prunes that project's history by them, so the companion writes each project's values right
/// before it opens the project.
pub fn server_settings(line_ends: NewLineEnds, keep: ServerKeep) -> String {
    format!(
        "\
# Written by the DevTab.Dev companion before it starts the server and before it opens each project; changes here \
are overwritten.
[editor.codeStyle]
editorconfig = false
lineSeparator = \"{}\"

[files]
localHistoryDays = {}
localHistoryMaxMb = {}
",
        line_ends.as_str(),
        keep.days,
        keep.max_mb
    )
}

/// Writes [`server_settings`] into the server's state folder (created as needed): before the server starts.
pub fn prepare_home(
    server_home: &Path,
    line_ends: NewLineEnds,
    keep: ServerKeep,
) -> std::io::Result<()> {
    std::fs::create_dir_all(server_home.join("config"))?;
    write_settings(server_home, line_ends, keep)
}

/// Writes [`server_settings`] over the server's settings file, through a temporary file renamed over it: before the
/// companion opens a project. Only the `config` folder is made when it is missing, never the state folder itself.
pub fn write_settings(
    server_home: &Path,
    line_ends: NewLineEnds,
    keep: ServerKeep,
) -> std::io::Result<()> {
    use std::io::Write as _;
    let config = server_home.join("config");
    match std::fs::create_dir(&config) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let file = config.join("settings.toml");
    let tmp = config.join("settings.toml.devtab-tmp");
    {
        let mut f = crate::stdio::private(
            std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true),
        )
        .open(&tmp)?;
        f.write_all(server_settings(line_ends, keep).as_bytes())?;
    }
    std::fs::rename(tmp, file)
}

/// What the server's environment is made of.
#[derive(Debug, Clone)]
pub struct ServerEnv {
    /// `HOME` of the server (the person's home in production; a temporary one in tests).
    pub home: PathBuf,
    /// `TMPDIR`.
    pub tmpdir: PathBuf,
    /// `OPENIDEA_SERVER_HOME`: the server's own state (history, index, an always-empty trust list).
    pub server_home: PathBuf,
    /// `OPENIDEA_GIT`: the program the server runs as git — `devtab-git` next to `devtabd` when `[server] git` is
    /// `devtab-git` (D52); absent, the server finds `git` on its `PATH` itself (`/usr/bin/git`). The server reads it
    /// once (`ide_vcs::cli::detected_git`) and keeps it for the whole process; it takes it only when it names a file.
    pub git: Option<PathBuf>,
}

impl ServerEnv {
    /// The complete environment of the server, in order: what its code reads, and what every program it starts
    /// (git, a language server) inherits — `OPENIDEA_GIT` too, when it is set.
    pub fn vars(&self) -> Vec<(&'static str, String)> {
        let mut vars = vec![
            ("PATH", SERVER_PATH.to_owned()),
            ("HOME", self.home.to_string_lossy().into_owned()),
            ("TMPDIR", self.tmpdir.to_string_lossy().into_owned()),
            ("LANG", "en_US.UTF-8".to_owned()),
            (
                "OPENIDEA_SERVER_HOME",
                self.server_home.to_string_lossy().into_owned(),
            ),
            ("OPENIDEA_SKIP_SHELL_ENV", "1".to_owned()),
            ("OPENIDEA_LIFECYCLE_DONE", "1".to_owned()),
            ("OPENIDEA_LOG", "warn".to_owned()),
        ];
        if let Some(git) = &self.git {
            vars.push(("OPENIDEA_GIT", git.to_string_lossy().into_owned()));
        }
        vars
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_s_settings_turn_editorconfig_off_name_the_line_ends_and_are_rewritten() {
        let dir = std::env::temp_dir().join(format!("devtab-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("config/settings.toml");
        let read =
            || -> toml::Table { toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap() };
        prepare_home(&dir, NewLineEnds::Lf, ServerKeep::default()).unwrap();
        std::fs::write(
            &file,
            "[editor.codeStyle]\neditorconfig = true\nlineSeparator = \"system\"\n",
        )
        .unwrap();
        for (ends, value) in [(NewLineEnds::Crlf, "crlf"), (NewLineEnds::Lf, "lf")] {
            prepare_home(&dir, ends, ServerKeep::default()).unwrap();
            let table = read();
            assert_eq!(
                table["editor"]["codeStyle"]["editorconfig"],
                toml::Value::Boolean(false)
            );
            assert_eq!(
                table["editor"]["codeStyle"]["lineSeparator"],
                toml::Value::String(value.into())
            );
        }
        assert_eq!(NewLineEnds::default(), NewLineEnds::Lf);
        assert_eq!(
            (NewLineEnds::crlf(true), NewLineEnds::crlf(false)),
            (NewLineEnds::Crlf, NewLineEnds::Lf)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_server_s_settings_name_the_history_term_and_size() {
        let dir = std::env::temp_dir().join(format!("devtab-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("config/settings.toml");
        let read =
            || -> toml::Table { toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap() };
        let int = |v: i64| toml::Value::Integer(v);
        // Named at the defaults too.
        prepare_home(&dir, NewLineEnds::Crlf, ServerKeep::default()).unwrap();
        let table = read();
        assert_eq!(table["files"]["localHistoryDays"], int(5));
        assert_eq!(table["files"]["localHistoryMaxMb"], int(512));
        assert_eq!(
            table["editor"]["codeStyle"]["lineSeparator"],
            toml::Value::String("crlf".into())
        );
        // Before an opening: another project's values, the other keys as they were; nothing else is left.
        write_settings(
            &dir,
            NewLineEnds::Crlf,
            ServerKeep {
                days: 30,
                max_mb: 1024,
            },
        )
        .unwrap();
        let table = read();
        assert_eq!(table["files"]["localHistoryDays"], int(30));
        assert_eq!(table["files"]["localHistoryMaxMb"], int(1024));
        assert_eq!(
            table["editor"]["codeStyle"]["editorconfig"],
            toml::Value::Boolean(false)
        );
        assert_eq!(
            table["editor"]["codeStyle"]["lineSeparator"],
            toml::Value::String("crlf".into())
        );
        let names: Vec<_> = std::fs::read_dir(dir.join("config"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["settings.toml"]);
        // The state folder is not made by a write before an opening.
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(write_settings(&dir, NewLineEnds::Lf, ServerKeep::default()).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn the_environment_is_explicit_and_never_trusts() {
        let env = ServerEnv {
            home: "/h".into(),
            tmpdir: "/t".into(),
            server_home: "/s".into(),
            git: None,
        };
        let vars = env.vars();
        let names: Vec<_> = vars.iter().map(|(k, _)| *k).collect();
        assert!(names.contains(&"OPENIDEA_SKIP_SHELL_ENV"));
        assert!(names.contains(&"OPENIDEA_LIFECYCLE_DONE"));
        assert!(!names.iter().any(|n| n.contains("TRUSTED")));
        assert_eq!(vars[0], ("PATH", SERVER_PATH.to_owned()));
        assert_eq!(vars.len(), 8);
        assert!(!names.contains(&"OPENIDEA_GIT"));
        let through = ServerEnv {
            git: Some("/b/devtab-git".into()),
            ..env
        };
        assert_eq!(
            through.vars().last(),
            Some(&("OPENIDEA_GIT", "/b/devtab-git".to_owned()))
        );
        assert_eq!(through.vars().len(), 9);
    }
}
