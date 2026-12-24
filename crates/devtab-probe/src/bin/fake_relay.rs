//! `devtab-probe-fake-relay`: a stand-in for the relay and the companion behind it, for the tool's own tests. It
//! answers `hello` with a `welcome` offering the methods in `DEVTAB_PROBE_FAKE_METHODS` (separated by commas),
//! `companion.state` with a fixed state, and every other call with `unknown-method`. It is never a companion.

#![forbid(unsafe_code)]

use devtab_companion_api::envelope::{ClientFrame, ServerFrame, Welcome};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::limits::Limits;
use serde_json::json;
use std::io::Write as _;

fn send(frame: &ServerFrame) -> bool {
    let Ok(body) = serde_json::to_vec(frame) else {
        return false;
    };
    let mut out = std::io::stdout().lock();
    write_frame(&mut out, &body, 1 << 20).is_ok() && out.flush().is_ok()
}

fn main() {
    let methods: Vec<String> = std::env::var("DEVTAB_PROBE_FAKE_METHODS")
        .unwrap_or_default()
        .split(',')
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    let mut stdin = std::io::stdin().lock();
    while let Ok(Some(bytes)) = read_frame(&mut stdin, 64 << 20) {
        let reply = match serde_json::from_slice::<ClientFrame>(&bytes) {
            Ok(ClientFrame::Hello { .. }) => ServerFrame::Welcome(Welcome {
                companion: "0.0.0-fake".to_owned(),
                api: 1,
                server: "none".to_owned(),
                platform: std::env::consts::OS.to_owned(),
                methods: methods.clone(),
                events: Vec::new(),
                limits: Limits::default().announced(),
                profile: None,
            }),
            Ok(ClientFrame::Call { id, method, .. })
                if method == "companion.state" && methods.contains(&method) =>
            {
                ServerFrame::Result {
                    id,
                    result: json!({
                        "companion": "0.0.0-fake",
                        "server": {"state": "running", "version": "none"},
                        "env": {"path": [], "capturedAt": null},
                        "paused": false,
                        "problems": [],
                        "deletePolicy": "unavailable",
                        "openFiles": {"executes": "edit"}
                    }),
                }
            }
            Ok(ClientFrame::Call { id, method, .. }) => ServerFrame::Error {
                id: Some(id),
                error: ErrorBody::new(ErrorCode::UnknownMethod, "the fake relay offers nothing")
                    .with_data(json!({"method": method})),
            },
            Ok(ClientFrame::Cancel { .. }) => continue,
            Err(_) => ServerFrame::Error {
                id: None,
                error: ErrorBody::new(ErrorCode::InvalidParams, "not a frame"),
            },
        };
        if !send(&reply) {
            break;
        }
    }
}
