//! What the server is given (D5 of the design, D51): its environment, the same set of variables whether it runs
//! inside `devtabd` (which makes its own environment this set at start, before any thread) or as a test's helper
//! process — eight variables, and a ninth, `OPENIDEA_GIT`, when the server runs git through `devtab-git` (D52); and
//! its state folder with the companion's settings. Nothing else is inherited: no
//! `OPENIDEA_TRUSTED_ROOT`, no login shell.

use std::path::{Path, PathBuf};

/// The fixed `PATH` of the server.
pub const SERVER_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// The server's own settings (`<server home>/config/settings.toml`), written before every start; the companion owns
/// that folder, and a change made there by hand is overwritten.
///
/// `EditorConfig` is off. With it on, the pinned server resolves `.editorconfig` files on every `doc_open` — in the
/// project and in every folder above it, up to `/` — and takes `end_of_line` as the document's line ends: a CRLF
/// file under `end_of_line = lf` reads as `lf` and is written back with LF, a file in a project below a folder
/// whose `.editorconfig` says `crlf` gets CRLF, and new files get the `charset` BOM (`tests/editorconfig.rs` shows
/// it). A save must keep the file's own line ends and encoding, so the server keeps what it finds in the file; new
/// files are UTF-8 without a byte order mark, with LF.
pub const SERVER_SETTINGS: &str = "\
# Written by the DevTab.Dev companion before it starts the server; changes here are overwritten.
[editor.codeStyle]
editorconfig = false
";

/// Writes [`SERVER_SETTINGS`] into the server's state folder (created as needed).
pub fn prepare_home(server_home: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let config = server_home.join("config");
    std::fs::create_dir_all(&config)?;
    let file = config.join("settings.toml");
    let tmp = config.join("settings.toml.devtab-tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(SERVER_SETTINGS.as_bytes())?;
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
    fn the_server_s_settings_turn_editorconfig_off_and_are_rewritten() {
        let dir = std::env::temp_dir().join(format!("devtab-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        prepare_home(&dir).unwrap();
        let file = dir.join("config/settings.toml");
        std::fs::write(&file, "[editor.codeStyle]\neditorconfig = true\n").unwrap();
        prepare_home(&dir).unwrap();
        let table: toml::Table = toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            table["editor"]["codeStyle"]["editorconfig"],
            toml::Value::Boolean(false)
        );
        std::fs::remove_dir_all(&dir).unwrap();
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
