//! One request on `admin.sock`, as `devtab` sends it, and its answer. Only the worker's thread calls it: reaching the
//! socket by its name changes the process's current folder (`layout::connect_in`), which nothing else here uses.

use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout, connect_in};
use serde_json::Value;
use std::time::Duration;

/// How long the supervisor may take to answer (choosing a browser reads a few folders).
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// The largest request and answer.
const MAX_REQUEST: usize = 1 << 20;
const MAX_ANSWER: usize = 16 << 20;

/// Why a request got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Nothing listens on the socket: the companion is not running.
    NotRunning,
    /// The supervisor answered with a refusal or an error: its sentence.
    Said(String),
}

/// Sends one request and returns the supervisor's answer. A request that asks for a confirmation is given up (the
/// connection closes, which cancels it): the menu bar never confirms anything; none of its requests asks.
pub fn ask(layout: &Layout, request: &AdminRequest) -> Result<Value, Failure> {
    let mut stream = connect_in(&layout.run(), ADMIN_SOCKET).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Failure::Said("this process may not reach the companion's socket".into())
        } else {
            Failure::NotRunning
        }
    })?;
    let _ = stream.set_read_timeout(Some(ANSWER_WAIT));
    let _ = stream.set_write_timeout(Some(ANSWER_WAIT));
    let body = serde_json::to_vec(request).map_err(|e| Failure::Said(e.to_string()))?;
    write_frame(&mut stream, &body, MAX_REQUEST).map_err(|_| Failure::NotRunning)?;
    let frame = read_frame(&mut stream, MAX_ANSWER)
        .ok()
        .flatten()
        .ok_or(Failure::NotRunning)?;
    match serde_json::from_slice::<AdminResponse>(&frame) {
        Ok(AdminResponse::Ok { result }) => Ok(result),
        Ok(AdminResponse::Error { message, .. }) => Err(Failure::Said(message)),
        Ok(AdminResponse::Confirm { .. }) => Err(Failure::Said(
            "this needs a confirmation in the terminal: use `devtab`".into(),
        )),
        Err(_) => Err(Failure::Said(
            "the companion's answer was not understood; is it the same version? (`devtab about`)"
                .into(),
        )),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;
    use devtab_companion_api::platform::net::UnixListener;

    fn temp_home(label: &str) -> std::path::PathBuf {
        // Short: a socket's path holds 104 bytes, and it is reached by its name inside its folder anyway.
        let home = std::env::temp_dir().join(format!("dtmb-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    /// A supervisor that answers one request with `answer` and returns what it was sent.
    fn one_answer(layout: &Layout, answer: AdminResponse) -> std::thread::JoinHandle<Value> {
        std::fs::create_dir_all(layout.run()).unwrap();
        // By its name inside its folder, as the supervisor binds it: the full path is longer than a socket's.
        std::env::set_current_dir(layout.run()).unwrap();
        let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_frame(&mut stream, MAX_REQUEST).unwrap().unwrap();
            let body = serde_json::to_vec(&answer).unwrap();
            write_frame(&mut stream, &body, MAX_ANSWER).unwrap();
            serde_json::from_slice(&request).unwrap()
        })
    }

    // One test: reaching the socket changes the process's current folder.
    #[test]
    fn a_request_gets_the_answer_a_refusal_its_sentence_and_no_socket_means_not_running() {
        let home = temp_home("client");
        let layout = Layout::for_home(&home);
        assert_eq!(
            ask(&layout, &AdminRequest::MenuBar),
            Err(Failure::NotRunning)
        );
        let server = one_answer(
            &layout,
            AdminResponse::Ok {
                result: serde_json::json!({"paused": true}),
            },
        );
        assert_eq!(
            ask(&layout, &AdminRequest::Pause).unwrap(),
            serde_json::json!({"paused": true})
        );
        assert_eq!(
            server.join().unwrap(),
            serde_json::json!({"command": "pause"})
        );
        std::fs::remove_file(layout.admin_socket()).unwrap();
        let server = one_answer(
            &layout,
            AdminResponse::Error {
                code: "not-started".into(),
                message: "No supported browser was found".into(),
            },
        );
        assert_eq!(
            ask(&layout, &AdminRequest::BrowserOpen),
            Err(Failure::Said("No supported browser was found".into()))
        );
        assert_eq!(
            server.join().unwrap(),
            serde_json::json!({"command": "browser-open"})
        );
        std::fs::remove_file(layout.admin_socket()).unwrap();
        let server = one_answer(
            &layout,
            AdminResponse::Confirm {
                lines: vec!["Type yes".into()],
                answer: "yes".into(),
            },
        );
        assert!(matches!(
            ask(&layout, &AdminRequest::Resume),
            Err(Failure::Said(m)) if m.contains("`devtab`")
        ));
        server.join().unwrap();
        // A new scratch of the window of New Scratch… names its language; the answer of the supervisor comes back.
        std::fs::remove_file(layout.admin_socket()).unwrap();
        let server = one_answer(
            &layout,
            AdminResponse::Ok {
                result: serde_json::json!({"opened": true}),
            },
        );
        ask(
            &layout,
            &AdminRequest::ScratchNew {
                open: true,
                language: Some("python".into()),
            },
        )
        .unwrap();
        assert_eq!(
            server.join().unwrap(),
            serde_json::json!({"command": "scratch-new", "open": true, "language": "python"})
        );
        // A refusal of a choice of the menu (a raise of the terminal from a process the supervisor cannot tell) is
        // posted as a notification with the supervisor's sentence.
        std::fs::remove_file(layout.admin_socket()).unwrap();
        let server = one_answer(
            &layout,
            AdminResponse::Error {
                code: "terminal-unsafe-peer".into(),
                message: "the companion cannot tell whether this process is sandboxed".into(),
            },
        );
        let shared = std::sync::Mutex::new(crate::worker::Shared::default());
        crate::worker::act(&layout, &shared, crate::model::Action::TerminalAllow);
        assert_eq!(
            server.join().unwrap(),
            serde_json::json!({"command": "terminal-set", "position": "allow", "via": "menu-bar"})
        );
        let notices = std::mem::take(&mut crate::worker::lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0].body,
            "the companion cannot tell whether this process is sandboxed"
        );
        // Out of the folder first: Windows removes no folder that is a process's current one.
        std::env::set_current_dir(std::env::temp_dir()).unwrap();
        let _ = std::fs::remove_dir_all(&home);
    }
}
