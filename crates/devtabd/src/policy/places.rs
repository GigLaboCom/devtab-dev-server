//! The places of open files (a file outside the added projects that a person opened): which places are secret,
//! which files run by themselves, and the mode an opening gets. The rules are applied to the canonical path (the
//! target of every symlink) and to the path as given, names compared folded (§5.2а); the stricter one wins. The
//! lists of places are the system's (`sys::folders`).
//!
//! | Place | A person's opening (`devtab open`, "Open With") | A link (anyone can make one) |
//! |---|---|---|
//! | secret | read-only (`secret`) | refused |
//! | runs by itself | writable and marked `executes`, or read-only with `[files] executes = "read"` | refused |
//! | any other | writable, unless not on a local volume, not UTF-8, not writable by the person, or asked read-only | read-only |

use super::fold::fold;
use super::secrets::SecretNames;
use crate::sys::folders;
use devtab_companion_api::methods::{FileMode, ReadReason};
use std::path::{Component, Path};

/// How an opening came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// A person chose the file: `devtab open` in the terminal, or "Open With" of the system.
    Person,
    /// A link of the URL scheme: any web page or program can make one, so it is only a request.
    Link,
}

/// What a place is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Plain,
    /// A file that runs by itself (a shell's start-up file, git's configuration, a launch agent, …).
    Executes,
    /// A secret: a secret's name, a secret folder, the browsers' data, the companion's own state.
    Secret,
}

/// Where the places are.
pub struct PlaceRules<'a> {
    /// The person's home folder, canonical.
    pub home: &'a Path,
    /// The companion's state folder, canonical.
    pub state: &'a Path,
    /// The effective list of secret names (a secret's name is a secret place; its exceptions apply to names only).
    pub secrets: &'a SecretNames,
}

fn folded(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(fold(&s.to_string_lossy())),
            _ => None,
        })
        .collect()
}

fn starts_with(path: &[String], base: &[String]) -> bool {
    path.len() >= base.len() && path[..base.len()] == *base
}

/// The place of one path.
pub fn place(path: &Path, rules: &PlaceRules<'_>) -> Place {
    let segments = folded(path);
    let home = folded(rules.home);
    let in_home = |rel: &str| {
        let mut base = home.clone();
        base.extend(folded(Path::new(rel)));
        base
    };
    let leaf_secret = path
        .file_name()
        .is_some_and(|n| rules.secrets.is_secret(&n.to_string_lossy()));
    if leaf_secret
        || starts_with(&segments, &folded(rules.state))
        || folders::SECRET_IN_HOME
            .iter()
            .any(|rel| starts_with(&segments, &in_home(rel)))
    {
        return Place::Secret;
    }
    if folders::EXECUTES_IN_HOME
        .iter()
        .any(|rel| segments == in_home(rel))
        || folders::EXECUTES_FOLDERS_IN_HOME.iter().any(|rel| {
            let base = in_home(rel);
            segments.len() > base.len() && starts_with(&segments, &base)
        })
        // Inside a repository's `.git` (its configuration, its hooks): what git runs there.
        || segments.iter().any(|s| s == ".git")
    {
        return Place::Executes;
    }
    Place::Plain
}

/// The place of a file: the stricter of its canonical path and the path it was given as.
pub fn place_of(canonical: &Path, given: &Path, rules: &PlaceRules<'_>) -> Place {
    place(canonical, rules).max(place(given, rules))
}

/// What the file itself allows, besides its place: four independent yes-or-no facts.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// On a local volume.
    pub local: bool,
    /// UTF-8 text (with or without a byte order mark).
    pub utf8: bool,
    /// The person may write it: their own file with the owner's write permission.
    pub writable: bool,
    /// The person asked for read-only.
    pub requested_read: bool,
}

/// What an opening gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Not opened (a link to a secret place or to a file that runs by itself); the answer does not say why.
    Refused,
    Open {
        mode: FileMode,
        /// Why the mode is `read`; none for `edit`, and none for a link's read-only opening.
        reason: Option<ReadReason>,
        executes: bool,
    },
}

/// The mode an opening of a file in `place` gets.
pub fn decide(entry: Entry, place: Place, executes_policy: FileMode, facts: &Facts) -> Decision {
    let executes = place == Place::Executes;
    if entry == Entry::Link {
        return match place {
            Place::Secret | Place::Executes => Decision::Refused,
            Place::Plain => Decision::Open {
                mode: FileMode::Read,
                reason: None,
                executes,
            },
        };
    }
    let reason = if place == Place::Secret {
        Some(ReadReason::Secret)
    } else if !facts.local {
        Some(ReadReason::Remote)
    } else if !facts.utf8 {
        Some(ReadReason::NotUtf8)
    } else if !facts.writable {
        Some(ReadReason::ReadOnlyFile)
    } else if executes && executes_policy == FileMode::Read {
        Some(ReadReason::Executes)
    } else if facts.requested_read {
        Some(ReadReason::Requested)
    } else {
        None
    };
    Decision::Open {
        mode: if reason.is_some() {
            FileMode::Read
        } else {
            FileMode::Edit
        },
        reason,
        executes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/h/someone";
    #[cfg(target_os = "macos")]
    const STATE: &str = "/h/someone/Library/Application Support/DevTab.Dev";
    #[cfg(target_os = "linux")]
    const STATE: &str = "/h/someone/.local/share/devtab";
    #[cfg(target_os = "windows")]
    const STATE: &str = "/h/someone/AppData/Local/DevTab.Dev";
    /// Secret places that only this system has.
    #[cfg(target_os = "macos")]
    const SYSTEM_SECRETS: &[&str] = &[
        "/h/someone/Library/Keychains/login.keychain-db",
        "/h/someone/Library/Application Support/Google/Chrome/Default/Preferences",
        "/h/someone/Library/Application Support/DevTab.Dev/config.toml",
    ];
    #[cfg(target_os = "windows")]
    const SYSTEM_SECRETS: &[&str] = &[
        "/h/someone/AppData/Roaming/Microsoft/Credentials/ABCDEF",
        "/h/someone/AppData/Local/Google/Chrome/User Data/Default/Preferences",
        "/h/someone/AppData/Local/DevTab.Dev/config.toml",
        "/h/someone/.git-credentials",
    ];
    #[cfg(target_os = "linux")]
    const SYSTEM_SECRETS: &[&str] = &[
        "/h/someone/.local/share/keyrings/login.keyring",
        "/h/someone/.config/google-chrome/Default/Preferences",
        "/h/someone/.local/share/devtab/config.toml",
        "/h/someone/.git-credentials",
    ];
    /// A file that runs by itself and the folder holding it (itself plain), on this system.
    #[cfg(target_os = "macos")]
    const SYSTEM_EXECUTES: (&str, &str) = (
        "/h/someone/Library/LaunchAgents/com.example.plist",
        "/h/someone/Library/LaunchAgents",
    );
    #[cfg(target_os = "windows")]
    const SYSTEM_EXECUTES: (&str, &str) = (
        "/h/someone/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup/x.cmd",
        "/h/someone/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup",
    );
    #[cfg(target_os = "linux")]
    const SYSTEM_EXECUTES: (&str, &str) = (
        "/h/someone/.config/environment.d/50-x.conf",
        "/h/someone/.config/environment.d",
    );

    fn at(path: &str) -> Place {
        place(
            Path::new(path),
            &PlaceRules {
                home: Path::new(HOME),
                state: Path::new(STATE),
                secrets: &SecretNames::default(),
            },
        )
    }

    const OK: Facts = Facts {
        local: true,
        utf8: true,
        writable: true,
        requested_read: false,
    };

    #[test]
    fn secret_places_are_secret_in_every_spelling() {
        for path in [
            "/h/someone/.ssh/id_ed25519",
            "/h/someone/.ssh/config",
            "/h/someone/.SSH/known_hosts",
            "/h/someone/.gnupg/pubring.kbx",
            "/h/someone/.aws/credentials",
            "/h/someone/.kube/config",
            "/h/someone/.docker/config.json",
            "/h/someone/.config/gh/hosts.yml",
            "/h/someone/notes/.env",
            "/h/someone/notes/.ENV.local",
            "/h/someone/notes/server.pem",
            "/h/someone/notes/ID_RSA.pub",
            "/tmp/elsewhere/.netrc",
            "/h/someone/.s\u{200b}sh/id",
        ]
        .into_iter()
        .chain(SYSTEM_SECRETS.iter().copied())
        {
            assert_eq!(at(path), Place::Secret, "{path}");
        }
    }

    #[test]
    fn files_that_run_by_themselves_are_marked() {
        for path in [
            "/h/someone/.zshrc",
            "/h/someone/.ZSHRC",
            "/h/someone/.bashrc",
            "/h/someone/.profile",
            "/h/someone/.gitconfig",
            "/h/someone/.config/git/config",
            "/h/someone/.config/fish/config.fish",
            "/h/someone/.config/fish/conf.d/x.fish",
            SYSTEM_EXECUTES.0,
            "/h/someone/.config/autostart/x.desktop",
            "/h/someone/.config/systemd/user/x.service",
            "/elsewhere/repo/.git/config",
            "/elsewhere/repo/.GIT/hooks/pre-commit",
        ] {
            assert_eq!(at(path), Place::Executes, "{path}");
        }
        for path in [
            "/h/someone/notes/.zshrc.bak",
            "/h/someone/notes/todo.md",
            SYSTEM_EXECUTES.1,
            "/elsewhere/.zshrc",
            "/h/someone/project/.gitconfig",
        ] {
            assert_eq!(at(path), Place::Plain, "{path}");
        }
    }

    #[test]
    fn the_person_s_names_add_secret_places_and_exceptions_never_open_a_secret_folder() {
        let names = SecretNames::new(&["*.vault".into()], &["config".into(), ".env".into()]);
        let rules = PlaceRules {
            home: Path::new(HOME),
            state: Path::new(STATE),
            secrets: &names,
        };
        let at = |p: &str| place(Path::new(p), &rules);
        assert_eq!(at("/h/someone/notes/prod.VAULT"), Place::Secret);
        assert_eq!(at("/h/someone/notes/.env"), Place::Plain);
        assert_eq!(at("/h/someone/notes/.env.example"), Place::Plain);
        assert_eq!(at("/h/someone/.ssh/config"), Place::Secret);
        assert_eq!(at("/h/someone/.ssh/.env"), Place::Secret);
        assert_eq!(at("/h/someone/.aws/config"), Place::Secret);
        assert_eq!(at("/h/someone/notes/.env.local"), Place::Secret);
    }

    #[test]
    fn a_link_to_a_secret_is_judged_by_its_target_and_by_its_name() {
        let names = SecretNames::default();
        let rules = PlaceRules {
            home: Path::new(HOME),
            state: Path::new(STATE),
            secrets: &names,
        };
        assert_eq!(
            place_of(
                Path::new("/h/someone/.ssh/id_rsa"),
                Path::new("/h/someone/notes/innocent.txt"),
                &rules
            ),
            Place::Secret
        );
        assert_eq!(
            place_of(
                Path::new("/h/someone/notes/plain.txt"),
                Path::new("/h/someone/notes/.env"),
                &rules
            ),
            Place::Secret
        );
    }

    #[test]
    fn a_person_s_opening_is_writable_unless_a_rule_says_otherwise() {
        let open = |place, policy, facts: Facts| decide(Entry::Person, place, policy, &facts);
        assert_eq!(
            open(Place::Plain, FileMode::Edit, OK),
            Decision::Open {
                mode: FileMode::Edit,
                reason: None,
                executes: false
            }
        );
        assert_eq!(
            open(Place::Secret, FileMode::Edit, OK),
            Decision::Open {
                mode: FileMode::Read,
                reason: Some(ReadReason::Secret),
                executes: false
            }
        );
        assert_eq!(
            open(Place::Executes, FileMode::Edit, OK),
            Decision::Open {
                mode: FileMode::Edit,
                reason: None,
                executes: true
            }
        );
        assert_eq!(
            open(Place::Executes, FileMode::Read, OK),
            Decision::Open {
                mode: FileMode::Read,
                reason: Some(ReadReason::Executes),
                executes: true
            }
        );
        for (facts, reason) in [
            (Facts { local: false, ..OK }, ReadReason::Remote),
            (Facts { utf8: false, ..OK }, ReadReason::NotUtf8),
            (
                Facts {
                    writable: false,
                    ..OK
                },
                ReadReason::ReadOnlyFile,
            ),
            (
                Facts {
                    requested_read: true,
                    ..OK
                },
                ReadReason::Requested,
            ),
        ] {
            assert_eq!(
                open(Place::Plain, FileMode::Edit, facts),
                Decision::Open {
                    mode: FileMode::Read,
                    reason: Some(reason),
                    executes: false
                }
            );
        }
    }

    #[test]
    fn a_link_never_opens_a_secret_or_a_file_that_runs_and_never_gives_writing() {
        assert_eq!(
            decide(Entry::Link, Place::Secret, FileMode::Edit, &OK),
            Decision::Refused
        );
        assert_eq!(
            decide(Entry::Link, Place::Executes, FileMode::Edit, &OK),
            Decision::Refused
        );
        assert_eq!(
            decide(Entry::Link, Place::Plain, FileMode::Edit, &OK),
            Decision::Open {
                mode: FileMode::Read,
                reason: None,
                executes: false
            }
        );
    }
}
