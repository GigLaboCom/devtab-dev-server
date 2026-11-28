//! One opening on `open.sock`: connect (asking launchd to start the supervisor when it is not running), send the
//! one request, call back with the browser to yield activation to once the supervisor accepted, return what
//! happened.

use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::open::{
    ENTRY_FILE, ENTRY_URL, MAX_ANSWER_BYTES, MAX_REQUEST_BYTES, OPEN_SOCKET, OpenAnswer,
    OpenRequest, valid_bundle_id,
};
use std::time::Duration;

pub const EXIT_FAILED: u8 = 1;
pub const EXIT_REFUSED: u8 = 3;

/// How long the supervisor may take to answer: starting a browser and waiting for the page takes up to ten seconds.
const ANSWER_WAIT: Duration = Duration::from_secs(30);

/// For a link, also the two minutes the companion's window may wait for the person.
const LINK_ANSWER_WAIT: Duration = Duration::from_secs(150);

/// What is handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What<'a> {
    /// A file's absolute path ("Open With").
    File(&'a str),
    /// A link of the companion's scheme.
    Link(&'a str),
}

/// Why nothing was opened: the exit code and the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub exit: u8,
    pub message: String,
}

fn failed(message: &str) -> Failure {
    Failure {
        exit: EXIT_FAILED,
        message: message.to_owned(),
    }
}

/// Hands a file or a link to the supervisor. `accepted` gets the bundle identifier of the browser to yield
/// activation to (checked to have a bundle identifier's shape), when the supervisor names one. Returns the
/// supervisor's sentence.
pub fn open(
    layout: &Layout,
    what: What<'_>,
    accepted: &mut dyn FnMut(Option<&str>),
) -> Result<String, Failure> {
    let Some(mut stream) = devtab_host::start::connect(layout, OPEN_SOCKET) else {
        return Err(failed(
            "the DevTab.Dev companion is not running and could not be started; run `devtab doctor`",
        ));
    };
    let lost = || failed("the companion did not answer; run `devtab doctor`");
    let (request, wait) = match what {
        What::File(path) => (
            OpenRequest {
                entry: ENTRY_FILE.into(),
                raw: path.to_owned(),
            },
            ANSWER_WAIT,
        ),
        What::Link(link) => (
            OpenRequest {
                entry: ENTRY_URL.into(),
                raw: link.to_owned(),
            },
            LINK_ANSWER_WAIT,
        ),
    };
    let body = serde_json::to_vec(&request).map_err(|_| lost())?;
    write_frame(&mut stream, &body, MAX_REQUEST_BYTES).map_err(|_| lost())?;
    let _ = stream.set_read_timeout(Some(wait));
    loop {
        let frame = read_frame(&mut stream, MAX_ANSWER_BYTES)
            .ok()
            .flatten()
            .ok_or_else(lost)?;
        match serde_json::from_slice::<OpenAnswer>(&frame).map_err(|_| lost())? {
            OpenAnswer::Accepted { activate } => {
                accepted(activate.as_deref().filter(|b| valid_bundle_id(b)));
            }
            OpenAnswer::Done { message, .. } => return Ok(message),
            OpenAnswer::Refused { code, message } => {
                let exit = if matches!(code.as_str(), "internal" | "failed") {
                    EXIT_FAILED
                } else {
                    EXIT_REFUSED
                };
                return Err(Failure { exit, message });
            }
        }
    }
}
