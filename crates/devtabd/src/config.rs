//! `config.toml` (0600): the projects with their canonical roots and classes, the ids of removed projects (a
//! project added again gets its id back), the server binary and the deletion policy. Versioned.

use devtab_companion_api::layout::Layout;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{ProjectClass, Via};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    /// How deletions from the browser happen. The only value in this version is `trash`.
    #[serde(default = "default_delete")]
    pub delete: String,
    #[serde(default)]
    pub server: ServerSection,
    /// Overrides of the API limits (the defaults are documented in docs/api.md).
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub projects: Vec<ProjectEntry>,
    #[serde(default)]
    pub removed: Vec<RemovedEntry>,
}

fn default_delete() -> String {
    "trash".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSection {
    /// The pinned `openidea-server`; default `bin/openidea-server` in the state directory.
    #[serde(default)]
    pub binary: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectEntry {
    pub id: String,
    /// Canonical root.
    pub root: PathBuf,
    pub class: ProjectClass,
    pub via: Via,
    pub added_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovedEntry {
    pub id: String,
    pub root: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            delete: default_delete(),
            server: ServerSection::default(),
            limits: Limits::default(),
            projects: Vec::new(),
            removed: Vec::new(),
        }
    }
}

/// Why the configuration was not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Config {
    /// Parses and checks a configuration.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Config = toml::from_str(text)
            .map_err(|e| ConfigError(format!("config.toml does not parse: {}", e.message())))?;
        if config.version != CONFIG_VERSION {
            return Err(ConfigError(format!(
                "config.toml has version {}, this companion reads {CONFIG_VERSION}",
                config.version
            )));
        }
        if config.delete != "trash" {
            return Err(ConfigError(format!(
                "config.toml: delete = \"{}\": only \"trash\" is supported in this version",
                config.delete
            )));
        }
        Ok(config)
    }

    /// Reads `config.toml`; a missing file is the default configuration.
    pub fn load(layout: &Layout) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(layout.config()) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ConfigError(format!("config.toml cannot be read: {e}"))),
        }
    }

    pub fn save(&self, layout: &Layout) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let header = "# The companion's configuration. `devtab` changes it; see `devtab help`.\n";
        crate::dirs::write_private(&layout.config(), format!("{header}{text}").as_bytes())
    }

    pub fn server_binary(&self, layout: &Layout) -> PathBuf {
        self.server
            .binary
            .clone()
            .unwrap_or_else(|| layout.bin().join("openidea-server"))
    }

    pub fn project(&self, id: &str) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn project_by_root(&self, root: &Path) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.root == root)
    }

    /// The id a root had before it was removed.
    pub fn removed_id(&self, root: &Path) -> Option<String> {
        self.removed
            .iter()
            .find(|r| r.root == root)
            .map(|r| r.id.clone())
    }
}

/// A new project id: `p_` and 10 base32 characters from the system's random source.
pub fn new_project_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    use std::io::Read as _;
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut random = std::fs::File::open("/dev/urandom")?;
    loop {
        let mut bytes = [0u8; 10];
        random.read_exact(&mut bytes)?;
        let id: String = std::iter::once("p_".to_owned())
            .chain(
                bytes
                    .iter()
                    .map(|b| char::from(ALPHABET[usize::from(b % 32)]).to_string()),
            )
            .collect();
        if !taken(&id) {
            return Ok(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_round_trips() {
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn delete_other_than_trash_stops_with_a_named_reason() {
        let err = Config::parse("version = 1\ndelete = \"permanent\"\n").unwrap_err();
        assert!(
            err.0
                .contains("only \"trash\" is supported in this version"),
            "{err}"
        );
    }

    #[test]
    fn unknown_keys_and_versions_are_refused() {
        assert!(Config::parse("version = 1\nsurprise = true\n").is_err());
        assert!(Config::parse("version = 2\n").is_err());
        assert!(Config::parse("not toml at all [").is_err());
    }

    #[test]
    fn project_ids_have_the_documented_shape() {
        let id = new_project_id(&|_| false).unwrap();
        assert!(
            devtab_server_client::Window::for_project(&id).is_some(),
            "{id}"
        );
    }
}
