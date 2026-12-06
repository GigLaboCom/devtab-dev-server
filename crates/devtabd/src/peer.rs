//! Who may connect (§2.4, S2). Probe D2 (2026-11-27, macOS 26) showed that file permissions do not stop a
//! sandboxed process of the same user, that several sandbox profiles coding agents use let unix sockets through,
//! and that the peer's audit token tells whether it is sandboxed. So, on every socket:
//!
//! - the peer runs as this user (a guard against wrong permissions, not authentication);
//! - the peer is not sandboxed, by its audit token (`sandbox_check_by_audit_token`, private API); when the system
//!   cannot tell, the connection is allowed and `devtab doctor` reports that detection is unavailable — but such a
//!   peer never reaches the terminal ([`terminal_allowed`]);
//! - on `browser.sock` only: the peer's executable is the relay next to this supervisor; on `open.sock` only: the
//!   peer's executable is the helper `devtab-open` (next to this supervisor, inside an assembled bundle there, or
//!   inside a bundle `devtab integrate on` placed — of "Open With" or of links). In a signed build both checks
//!   become a code-signature requirement.

use crate::sys::UnixStream;
use crate::sys::{self, PeerCred};
use std::path::{Path, PathBuf};

/// Which socket the peer came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Browser,
    Admin,
    Open,
}

/// Why a peer is refused (for the journal and the debug log; the peer is told only `peer-not-allowed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Credentials,
    OtherUser,
    Sandboxed,
    NotTheRelay,
    NotTheHelper,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Credentials => "no peer credentials",
            Refusal::OtherUser => "another user",
            Refusal::Sandboxed => "a sandboxed process",
            Refusal::NotTheRelay => "not the relay",
            Refusal::NotTheHelper => "not the helper of Open With",
        }
    }
}

/// What was learned about an accepted peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub pid: i32,
    /// `None` when the system cannot tell.
    pub sandboxed: Option<bool>,
}

/// The decision, from facts (kept apart from the system calls so that it is tested on its own). `allowed` are the
/// executables the role accepts (`browser.sock`: the relay; `open.sock`: the helpers; `admin.sock` looks at none).
pub fn decide(
    role: Role,
    cred: &PeerCred,
    my_uid: u32,
    sandboxed: Option<bool>,
    exe: Option<&Path>,
    allowed: &[PathBuf],
) -> Result<Peer, Refusal> {
    if cred.uid != my_uid {
        return Err(Refusal::OtherUser);
    }
    if sandboxed == Some(true) {
        return Err(Refusal::Sandboxed);
    }
    let canonical = |p: &Path| {
        devtab_companion_api::platform::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    };
    let one_of = || exe.is_some_and(|e| allowed.iter().any(|a| canonical(e) == canonical(a)));
    match role {
        Role::Browser if !one_of() => Err(Refusal::NotTheRelay),
        Role::Open if !one_of() => Err(Refusal::NotTheHelper),
        _ => Ok(Peer {
            pid: cred.pid,
            sandboxed,
        }),
    }
}

/// Whether this peer may use the terminal: only one the system said is not sandboxed (S2). A peer whose sandboxing
/// the system cannot tell may read and write projects as before, never reach a shell.
pub fn terminal_allowed(sandboxed: Option<bool>) -> bool {
    sandboxed == Some(false)
}

/// Checks the peer of an accepted connection against the executables its role accepts.
pub fn check(stream: &UnixStream, role: Role, allowed: &[PathBuf]) -> Result<Peer, Refusal> {
    let cred = sys::peer_cred(stream).map_err(|_| Refusal::Credentials)?;
    let sandboxed = sys::sandboxed(cred.token);
    let exe: Option<PathBuf> = if role == Role::Admin {
        None
    } else {
        sys::process_path(cred.pid)
    };
    decide(role, &cred, sys::uid(), sandboxed, exe.as_deref(), allowed)
}

/// The relay `browser.sock` accepts: `devtab-host` in the folder of the running `devtabd`.
pub fn relay_next_to_me() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let relay = me.parent()?.join(&*sys::executable_name("devtab-host"));
    devtab_companion_api::platform::canonicalize(relay).ok()
}

/// The helpers `open.sock` accepts in the folder of the running `devtabd`: `devtab-open`, and the ones inside the
/// assembled bundles there (the ones `devtab integrate on` placed are added by the supervisor).
pub fn helpers_next_to_me() -> Vec<PathBuf> {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|me| me.parent().map(Path::to_path_buf))
    else {
        return Vec::new();
    };
    let assembled = dir.join(sys::integration::ASSEMBLED_IN);
    [
        dir.join(&*sys::executable_name("devtab-open")),
        sys::integration::helper_in(&assembled.join(sys::integration::OPEN_WITH_ITEM)),
        sys::integration::helper_in(&assembled.join(sys::integration::LINK_ITEM)),
    ]
    .into_iter()
    .filter_map(|p| devtab_companion_api::platform::canonicalize(p).ok())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::AuditToken;

    fn cred(uid: u32) -> PeerCred {
        PeerCred {
            uid,
            pid: 42,
            token: AuditToken::default(),
        }
    }

    fn list(p: &str) -> Vec<PathBuf> {
        vec![PathBuf::from(p)]
    }

    #[test]
    fn another_user_is_refused_on_every_socket() {
        for role in [Role::Browser, Role::Admin, Role::Open] {
            assert_eq!(
                decide(role, &cred(7), 501, Some(false), None, &[]),
                Err(Refusal::OtherUser)
            );
        }
    }

    #[test]
    fn a_sandboxed_peer_is_refused_on_every_socket() {
        let exe = Path::new("/x/devtab-host");
        for role in [Role::Browser, Role::Admin, Role::Open] {
            assert_eq!(
                decide(
                    role,
                    &cred(501),
                    501,
                    Some(true),
                    Some(exe),
                    &list("/x/devtab-host")
                ),
                Err(Refusal::Sandboxed)
            );
        }
    }

    #[test]
    fn the_browser_socket_takes_only_the_relay() {
        let relay = Path::new("/x/devtab-host");
        let ok = |exe: Option<&Path>, allowed: &[PathBuf]| {
            decide(Role::Browser, &cred(501), 501, Some(false), exe, allowed)
        };
        assert!(ok(Some(relay), &list("/x/devtab-host")).is_ok());
        assert_eq!(
            ok(Some(Path::new("/usr/bin/python3")), &list("/x/devtab-host")),
            Err(Refusal::NotTheRelay)
        );
        assert_eq!(ok(None, &list("/x/devtab-host")), Err(Refusal::NotTheRelay));
        assert_eq!(ok(Some(relay), &[]), Err(Refusal::NotTheRelay));
        // The command line's socket does not look at the executable.
        assert!(decide(Role::Admin, &cred(501), 501, Some(false), None, &[]).is_ok());
    }

    #[test]
    fn the_open_socket_takes_only_the_helpers() {
        let helpers = vec![
            PathBuf::from("/x/devtab-open"),
            PathBuf::from(
                "/h/Applications/DevTab.Dev/DevTab.Dev Open.app/Contents/MacOS/devtab-open",
            ),
        ];
        let ok =
            |exe: Option<&Path>| decide(Role::Open, &cred(501), 501, Some(false), exe, &helpers);
        assert!(ok(Some(Path::new("/x/devtab-open"))).is_ok());
        assert!(
            ok(Some(Path::new(
                "/h/Applications/DevTab.Dev/DevTab.Dev Open.app/Contents/MacOS/devtab-open"
            )))
            .is_ok()
        );
        for other in ["/x/devtab-host", "/usr/bin/nc", "/tmp/devtab-open"] {
            assert_eq!(
                ok(Some(Path::new(other))),
                Err(Refusal::NotTheHelper),
                "{other}"
            );
        }
        assert_eq!(ok(None), Err(Refusal::NotTheHelper));
        // A helper is not the relay.
        assert_eq!(
            decide(
                Role::Browser,
                &cred(501),
                501,
                Some(false),
                Some(Path::new("/x/devtab-open")),
                &list("/x/devtab-host")
            ),
            Err(Refusal::NotTheRelay)
        );
    }

    #[test]
    fn undetectable_sandboxing_is_allowed_and_reported_as_unknown() {
        let peer = decide(Role::Admin, &cred(501), 501, None, None, &[]).unwrap();
        assert_eq!(peer.sandboxed, None);
    }

    #[test]
    fn terminal_needs_a_known_peer() {
        assert!(terminal_allowed(Some(false)));
        assert!(!terminal_allowed(Some(true)));
        assert!(!terminal_allowed(None));
    }

    #[test]
    fn a_process_that_is_not_the_relay_or_the_helper_is_refused_on_a_real_socket() {
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(
            check(&a, Role::Browser, &list("/nonexistent/devtab-host")),
            Err(Refusal::NotTheRelay)
        );
        assert_eq!(
            check(&a, Role::Open, &list("/nonexistent/devtab-open")),
            Err(Refusal::NotTheHelper)
        );
        assert!(check(&a, Role::Admin, &[]).is_ok());
        // This test's own executable, named as a helper, is accepted.
        let me = std::env::current_exe().unwrap();
        assert!(check(&a, Role::Open, &[me]).is_ok());
    }
}
