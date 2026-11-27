//! Who may connect (§2.4, S2). Probe D2 (2026-11-27, macOS 26) showed that file permissions do not stop a
//! sandboxed process of the same user, that several sandbox profiles coding agents use let unix sockets through,
//! and that the peer's audit token tells whether it is sandboxed. So, on both sockets:
//!
//! - the peer runs as this user (a guard against wrong permissions, not authentication);
//! - the peer is not sandboxed, by its audit token (`sandbox_check_by_audit_token`, private API); when the system
//!   cannot tell, the connection is allowed and `devtab doctor` reports that detection is unavailable;
//! - on `browser.sock` only: the peer's executable is the relay next to this supervisor (in a signed build this
//!   becomes a code-signature requirement).

use crate::sys::{self, PeerCred};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Which socket the peer came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Browser,
    Admin,
}

/// Why a peer is refused (for the journal and the debug log; the peer is told only `peer-not-allowed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Credentials,
    OtherUser,
    Sandboxed,
    NotTheRelay,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Credentials => "no peer credentials",
            Refusal::OtherUser => "another user",
            Refusal::Sandboxed => "a sandboxed process",
            Refusal::NotTheRelay => "not the relay",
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

/// The decision, from facts (kept apart from the system calls so that it is tested on its own).
pub fn decide(
    role: Role,
    cred: &PeerCred,
    my_uid: u32,
    sandboxed: Option<bool>,
    exe: Option<&Path>,
    relay: Option<&Path>,
) -> Result<Peer, Refusal> {
    if cred.uid != my_uid {
        return Err(Refusal::OtherUser);
    }
    if sandboxed == Some(true) {
        return Err(Refusal::Sandboxed);
    }
    if role == Role::Browser {
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let same = matches!((exe, relay), (Some(e), Some(r)) if canonical(e) == canonical(r));
        if !same {
            return Err(Refusal::NotTheRelay);
        }
    }
    Ok(Peer {
        pid: cred.pid,
        sandboxed,
    })
}

/// Checks the peer of an accepted connection.
pub fn check(stream: &UnixStream, role: Role, relay: Option<&Path>) -> Result<Peer, Refusal> {
    let cred = sys::peer_cred(stream).map_err(|_| Refusal::Credentials)?;
    let sandboxed = sys::sandboxed(cred.token);
    let exe: Option<PathBuf> = if role == Role::Browser {
        sys::process_path(cred.pid)
    } else {
        None
    };
    decide(role, &cred, sys::uid(), sandboxed, exe.as_deref(), relay)
}

/// The relay `browser.sock` accepts: `devtab-host` in the folder of the running `devtabd`.
pub fn relay_next_to_me() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let relay = me.parent()?.join("devtab-host");
    std::fs::canonicalize(relay).ok()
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

    #[test]
    fn another_user_is_refused_on_both_sockets() {
        for role in [Role::Browser, Role::Admin] {
            assert_eq!(
                decide(role, &cred(7), 501, Some(false), None, None),
                Err(Refusal::OtherUser)
            );
        }
    }

    #[test]
    fn a_sandboxed_peer_is_refused_on_both_sockets() {
        let relay = Path::new("/x/devtab-host");
        for role in [Role::Browser, Role::Admin] {
            assert_eq!(
                decide(role, &cred(501), 501, Some(true), Some(relay), Some(relay)),
                Err(Refusal::Sandboxed)
            );
        }
    }

    #[test]
    fn the_browser_socket_takes_only_the_relay() {
        let relay = Path::new("/x/devtab-host");
        assert!(
            decide(
                Role::Browser,
                &cred(501),
                501,
                Some(false),
                Some(relay),
                Some(relay)
            )
            .is_ok()
        );
        assert_eq!(
            decide(
                Role::Browser,
                &cred(501),
                501,
                Some(false),
                Some(Path::new("/usr/bin/python3")),
                Some(relay)
            ),
            Err(Refusal::NotTheRelay)
        );
        assert_eq!(
            decide(
                Role::Browser,
                &cred(501),
                501,
                Some(false),
                None,
                Some(relay)
            ),
            Err(Refusal::NotTheRelay)
        );
        assert_eq!(
            decide(
                Role::Browser,
                &cred(501),
                501,
                Some(false),
                Some(relay),
                None
            ),
            Err(Refusal::NotTheRelay)
        );
        // The command line's socket does not look at the executable.
        assert!(decide(Role::Admin, &cred(501), 501, Some(false), None, None).is_ok());
    }

    #[test]
    fn undetectable_sandboxing_is_allowed_and_reported_as_unknown() {
        let peer = decide(Role::Admin, &cred(501), 501, None, None, None).unwrap();
        assert_eq!(peer.sandboxed, None);
    }

    #[test]
    fn a_process_that_is_not_the_relay_is_refused_on_a_real_socket() {
        let (a, _b) = UnixStream::pair().unwrap();
        let relay = Path::new("/nonexistent/devtab-host");
        assert_eq!(
            check(&a, Role::Browser, Some(relay)),
            Err(Refusal::NotTheRelay)
        );
        assert!(check(&a, Role::Admin, Some(relay)).is_ok());
    }
}
