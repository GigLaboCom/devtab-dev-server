//! One request on `admin.sock`, as `devtab` sends it, and its answer; and the one connection the program keeps, on
//! which the supervisor asks for the window to choose a folder ([`FolderWindow`]). The worker's and the folder window's
//! threads call it: reaching the socket by its name makes `run/` the process's current folder (`layout::connect_in`),
//! the same for both, and nothing else here uses that folder.

use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use devtab_companion_api::folder_window::{FOLDER_FRAME_BYTES, FolderAnswer, FolderAsk};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout, connect_in};
use devtab_companion_api::platform::net::UnixStream;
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
    send(layout, request).map(|(_, result)| result)
}

/// The connection on which the supervisor asks for the window to choose a folder (`folder-window`). While it is open,
/// a page may ask for the window; dropping it says that there is none.
pub struct FolderWindow(UnixStream);

impl FolderWindow {
    /// Tells the supervisor that the program can show the window. An older one refuses the request.
    pub fn open(layout: &Layout) -> Result<Self, Failure> {
        let (stream, _) = send(layout, &AdminRequest::FolderWindow)?;
        // A page may ask in a minute or never.
        stream
            .set_read_timeout(None)
            .map_err(|_| Failure::NotRunning)?;
        Ok(Self(stream))
    }

    /// The next request, waited for; `None` once the companion is gone.
    pub fn asked(&mut self) -> Option<FolderAsk> {
        let frame = read_frame(&mut self.0, FOLDER_FRAME_BYTES).ok()??;
        serde_json::from_slice(&frame).ok()
    }

    /// How the window ended; false when the companion is gone.
    pub fn answer(&mut self, answer: &FolderAnswer) -> bool {
        serde_json::to_vec(answer)
            .is_ok_and(|body| write_frame(&mut self.0, &body, FOLDER_FRAME_BYTES).is_ok())
    }
}

fn send(layout: &Layout, request: &AdminRequest) -> Result<(UnixStream, Value), Failure> {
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
        Ok(AdminResponse::Ok { result }) => Ok((stream, result)),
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

    /// A supervisor that answers one request after another, each on a connection of its own as `ask` makes them,
    /// noting each request's command in `log` before it answers.
    fn answers(
        layout: &Layout,
        answers: Vec<AdminResponse>,
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) -> std::thread::JoinHandle<Vec<Value>> {
        std::fs::create_dir_all(layout.run()).unwrap();
        std::env::set_current_dir(layout.run()).unwrap();
        let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
        std::thread::spawn(move || {
            let mut requests = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let request: Value =
                    serde_json::from_slice(&read_frame(&mut stream, MAX_REQUEST).unwrap().unwrap())
                        .unwrap();
                log.lock()
                    .unwrap()
                    .push(request["command"].as_str().unwrap().to_owned());
                requests.push(request);
                let body = serde_json::to_vec(&answer).unwrap();
                write_frame(&mut stream, &body, MAX_ANSWER).unwrap();
            }
            requests
        })
    }

    // One test: reaching the socket changes the process's current folder.
    #[test]
    #[allow(clippy::too_many_lines)] // the requests one after another, on the one socket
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
                profile: None,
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
        // A click on a terminal's notification: the browser the page is in gets the activation first, then the
        // request of `devtab terminal reveal` with the notification's id. A page gone is no notification.
        std::fs::remove_file(layout.admin_socket()).unwrap();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let server = answers(
            &layout,
            vec![
                AdminResponse::Error {
                    code: "not-found".into(),
                    message: "no browser detected".into(),
                },
                AdminResponse::Ok {
                    result: serde_json::json!({"kind": "chrome", "whenClosed": "start", "devBuild": false}),
                },
                AdminResponse::Ok {
                    result: serde_json::json!({"revealed": false}),
                },
            ],
            log.clone(),
        );
        let shared = std::sync::Mutex::new(crate::worker::Shared::default());
        let yielded = log.clone();
        crate::worker::reveal(&layout, &shared, "n_q2x7aak3m9", &|bundle| {
            yielded.lock().unwrap().push(format!("yield {bundle}"));
        });
        let requests = server.join().unwrap();
        let bundle = devtab_companion_api::platform::browser_bundle_id(
            devtab_companion_api::admin::BrowserKind::Chrome,
        );
        assert_eq!(
            *log.lock().unwrap(),
            [
                "browser-detect".to_owned(),
                "browser-show".to_owned(),
                format!("yield {bundle}"),
                "terminal-reveal".to_owned()
            ]
        );
        assert_eq!(
            requests[2],
            serde_json::json!({"command": "terminal-reveal", "notice": "n_q2x7aak3m9"})
        );
        assert!(crate::worker::lock(&shared).notices.is_empty());
        // Out of the folder first: Windows removes no folder that is a process's current one.
        std::env::set_current_dir(std::env::temp_dir()).unwrap();
        let _ = std::fs::remove_dir_all(&home);
    }
}
