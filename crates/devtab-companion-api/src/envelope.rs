//! Frames between the extension and the supervisor (§4.2–§4.4 of the design): the handshake, calls, results,
//! errors, streams, cancellation, events and chunks. Each frame is one JSON object with a `type`.

use crate::errors::ErrorBody;
use crate::limits::AnnouncedLimits;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A frame from the extension.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ClientFrame {
    /// The first frame of every connection: the extension's version and the API versions it speaks. `install`: the
    /// page's install number, a random string (16 to 64 characters `A–Z a–z 0–9 - _`) the page keeps in its own
    /// `chrome.storage.local`; the companion looks for it in the extension's own settings folder of each browser
    /// profile to tell which profile holds this installation. Optional: older pages omit it; a malformed one is
    /// ignored.
    ///
    /// `languages`: the languages of the page's editor (D34, D62) — each its id, its name as the page shows it and
    /// its file extensions — the list a scratch's language is chosen from. The companion keeps the last list a page
    /// sent (the menu bar's New Scratch… shows it, `devtab scratch languages` prints it). Optional: without it the
    /// companion keeps the list it has (or its built-in one); a list that breaks a rule or a limit
    /// (`limits.maxScratchLanguages`, `maxScratchLanguageLabelChars`, `maxScratchLanguageExtensions`) is not kept
    /// and the connection goes on.
    ///
    /// `profile`: the page can ask the person which browser profile it is (`welcome.profile` may then answer
    /// `choose`), and the name the person gave it. Optional: a page without it is an older one, which gets every
    /// project and scratch when its install number is new. A name that breaks a rule is not kept and the connection
    /// goes on.
    ///
    /// `address`: the address of the extension's pages in Firefox, `moz-extension://<uuid>/`, another in every browser
    /// profile. The companion keeps the last ones pages of the extension's id in Firefox named, and starts Firefox on it
    /// when an opening finds no page connected. One of another shape, or from another browser, is not kept and the
    /// connection goes on. Optional: other browsers' pages do not send it.
    Hello {
        extension: String,
        api: Vec<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 16, max = 64), regex(pattern = r"^[A-Za-z0-9_-]+$"))]
        install: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        languages: Option<Vec<crate::scratch::ScratchLanguage>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<crate::profile::HelloProfile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(regex(
            pattern = r"^moz-extension://[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}/$"
        ))]
        address: Option<String>,
    },
    /// A method call; `id` is chosen by the extension and echoed in the answer.
    Call {
        id: u64,
        method: String,
        #[serde(default)]
        params: Value,
    },
    /// Cancels a running call (`search.start`); the call ends with `error {code: "cancelled"}`.
    Cancel { id: u64 },
}

/// The relay's own first frame on `browser.sock`, before any frame of the extension: the extension's origin
/// (in Firefox its id), which the relay checked against `host.toml`. Not part of the extension's API: the extension
/// never sends it, and the
/// supervisor takes it only as the very first frame of a connection (the socket takes only the relay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum RelayFrame {
    Relay { origin: String },
}

/// A frame from the supervisor (or, for `error` with code `not-running` / `peer-not-allowed`, from the relay).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ServerFrame {
    /// The answer to `hello`.
    Welcome(Welcome),
    /// The result of a call.
    Result { id: u64, result: Value },
    /// A failed call; `id` is null when the error is not about a call (handshake, connection).
    Error { id: Option<u64>, error: ErrorBody },
    /// One part of a streaming method's answer; a `result` with the same `id` ends the stream.
    Stream { id: u64, seq: u64, data: Value },
    /// An event about a project the connection subscribed to, or about the companion (`project` null).
    Event {
        name: String,
        project: Option<String>,
        data: Value,
    },
    /// One piece of a message longer than the frame limit: the message as a JSON string, cut at character
    /// boundaries; join `data` by `seq` until `last` and parse the joined string as a frame.
    Chunk {
        id: Option<u64>,
        seq: u64,
        last: bool,
        data: String,
    },
}

/// The answer to `hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Welcome {
    /// The companion's version.
    pub companion: String,
    /// The API version chosen: the highest both sides speak.
    pub api: u32,
    /// The version of the pinned server the companion runs.
    pub server: String,
    /// The system the companion runs on: `macos`, `linux` or `windows`.
    pub platform: String,
    /// The methods this companion offers; the extension hides what is missing.
    pub methods: Vec<String>,
    /// The events this companion sends (`scratch.changed` among them: the page need not ask `scratch.list` on a
    /// timer). A companion older than this field sent none.
    pub events: Vec<String>,
    /// Every limit, with the value this companion enforces.
    pub limits: Box<AnnouncedLimits>,
    /// Which browser profile the companion takes this page for. Absent for a page that named no install number: it
    /// sees every project and scratch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Box<crate::profile::WelcomeProfile>>,
}

/// Picks the highest API version both sides speak.
pub fn negotiate(offered: &[u32], supported: &[u32]) -> Option<u32> {
    offered
        .iter()
        .copied()
        .filter(|v| supported.contains(v))
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_parse_strictly() {
        let f: ClientFrame =
            serde_json::from_str(r#"{"type":"call","id":3,"method":"tree.list","params":{}}"#)
                .unwrap();
        assert_eq!(
            f,
            ClientFrame::Call {
                id: 3,
                method: "tree.list".into(),
                params: serde_json::json!({})
            }
        );
        assert!(
            serde_json::from_str::<ClientFrame>(r#"{"type":"call","id":3,"method":"x","extra":1}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<ClientFrame>(r#"{"type":"invoke","id":3}"#).is_err());
        let h: ClientFrame =
            serde_json::from_str(r#"{"type":"hello","extension":"1.4.0","api":[1]}"#).unwrap();
        assert!(matches!(h, ClientFrame::Hello { .. }));
    }

    #[test]
    fn negotiation_takes_the_highest_common_version() {
        assert_eq!(negotiate(&[1, 2], &[1]), Some(1));
        assert_eq!(negotiate(&[2, 3], &[1]), None);
        assert_eq!(negotiate(&[], &[1]), None);
    }

    #[test]
    fn server_frames_serialise_with_their_type() {
        let e = ServerFrame::Event {
            name: "git.changed".into(),
            project: Some("p_x".into()),
            data: serde_json::json!({}),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"event","name":"git.changed","project":"p_x","data":{}}"#
        );
    }
}
