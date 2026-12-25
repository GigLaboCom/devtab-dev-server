//! The handshake (§4.2): the first frame must be `hello`; the companion answers `welcome` with the API version
//! both speak, its methods and limits — or `unsupported-version` and closes. An install number in `hello` is noted
//! for the origin the relay named, and so are the languages of the page's editor (`hello.languages`, D62): the last
//! list is what the menu bar's New Scratch… offers. The number is also the page's browser profile
//! (`crate::profiles`), settled before the answer: `welcome.profile` says which, or that the person has to choose.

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
    let ClientFrame::Hello {
        api,
        install,
        languages,
        extension,
        profile,
        address,
    } = frame
    else {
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
    // Kept only for an origin the relay named; a malformed number is no number.
    let install = install.filter(|i| conn.origin().is_some() && crate::browser::valid_install(i));
    let profile = install
        .as_deref()
        .map(|i| Box::new(sup.profile_arrived(conn, i, profile)));
    conn.send(&ServerFrame::Welcome(Welcome {
        companion: COMPANION_VERSION.to_owned(),
        api: chosen,
        server,
        platform: crate::sys::PLATFORM.to_owned(),
        methods: sup.offered_methods(),
        events: devtab_companion_api::events::event_names(),
        limits: sup.limits.announced(),
        profile,
    }));
    conn.greeted.store(true, Ordering::SeqCst);
    sup.hub.register(conn);
    // The install number tells which browser profile holds this page's extension (`crate::browser`); Firefox's page
    // names its address too (`crate::firefox`).
    if let Some(origin) = conn.origin() {
        sup.saw_page(&origin, install.as_deref(), address.as_deref());
        if let Some(install) = install {
            sup.saw_install(&origin, &install);
        }
    }
    // The page is the source of truth of its languages (D34): the last list a page of a named origin sent is kept.
    // A list that breaks a rule is not kept, and the connection goes on, as for an old page that sends none.
    if let (Some(languages), Some(_)) = (languages, conn.origin())
        && let Err(why) =
            sup.scratch_languages
                .saw(&extension, languages, sup.clock.now_ms(), &sup.limits)
    {
        tracing::warn!("hello.languages was not kept: {why}");
    }
    Flow::Continue
}
