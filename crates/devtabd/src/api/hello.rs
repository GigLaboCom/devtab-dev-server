//! The handshake (§4.2): the first frame must be `hello`; the companion answers `welcome` with the API version
//! both speak, its methods and limits — or `unsupported-version` and closes. An install number in `hello` is noted
//! for the origin the relay named.

use super::Flow;
use super::conn::Conn;
use crate::state::Supervisor;
use devtab_companion_api::envelope::{ClientFrame, ServerFrame, Welcome, negotiate};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::{API_VERSION, COMPANION_VERSION};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub fn handle(sup: &Arc<Supervisor>, conn: &Arc<Conn>, frame: ClientFrame) -> Flow {
    let ClientFrame::Hello { api, install, .. } = frame else {
        conn.send(&ServerFrame::Error {
            id: None,
            error: ErrorBody::new(ErrorCode::InvalidParams, "the first frame must be hello"),
        });
        return Flow::Close;
    };
    let Some(chosen) = negotiate(&api, &[API_VERSION]) else {
        conn.send(&ServerFrame::Error {
            id: None,
            error: ErrorBody::new(
                ErrorCode::UnsupportedVersion,
                "no API version in common with this companion",
            )
            .with_data(json!({ "supported": [API_VERSION] })),
        });
        return Flow::Close;
    };
    let server = sup
        .server
        .status()
        .version
        .unwrap_or_else(|| devtab_server_client::pin::Pin::pinned().version);
    conn.send(&ServerFrame::Welcome(Welcome {
        companion: COMPANION_VERSION.to_owned(),
        api: chosen,
        server,
        platform: crate::sys::PLATFORM.to_owned(),
        methods: sup.offered_methods(),
        limits: sup.limits.announced(),
    }));
    conn.greeted.store(true, Ordering::SeqCst);
    sup.hub.register(conn);
    // The install number tells which browser profile holds this page's extension (`crate::browser`); kept only for
    // an origin the relay named.
    if let (Some(install), Some(origin)) = (install, conn.origin()) {
        sup.saw_install(&origin, &install);
    }
    Flow::Continue
}
