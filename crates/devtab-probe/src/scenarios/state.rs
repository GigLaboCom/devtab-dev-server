//! `state`: the handshake and what the companion says of itself; the handshake's refusals.

use crate::port::{Hello, Next};
use crate::scenario::{Cx, Flow, Kind, Meta, Scenario};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::time::Duration;

pub struct State;

impl Scenario for State {
    fn meta(&self) -> Meta {
        Meta::new(
            "state",
            None,
            Kind::Auto,
            "handshake, companion.state, locations.list, projects.list; a version not shared; hello twice; a first frame that is not hello",
        )
        .methods(&["companion.state", "locations.list", "projects.list"])
        .tags(&["basic"])
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let w = cx.welcome()?.clone();
        cx.check(
            "welcome names API version 1",
            w.api == 1,
            format!("api {}", w.api),
        );
        cx.check(
            "welcome lists methods",
            !w.methods.is_empty(),
            format!("{} methods", w.methods.len()),
        );
        let limits = serde_json::to_value(&w.limits).unwrap_or(Value::Null);
        cx.check(
            "welcome announces the frame limit",
            limits
                .get("maxFrameBytes")
                .and_then(Value::as_u64)
                .is_some(),
            format!("maxFrameBytes {}", limits["maxFrameBytes"]),
        );
        let state = cx.ok("companion.state", json!({}))?;
        cx.check(
            "companion.state names the same companion as welcome",
            state["companion"] == json!(w.companion),
            format!("{} / {}", state["companion"], w.companion),
        );
        if cx.target.has_server {
            cx.check(
                "the server runs",
                state["server"]["state"] == "running",
                format!("server {}", state["server"]),
            );
        }
        cx.note(format!(
            "deletePolicy {}, paused {}, problems {}",
            state["deletePolicy"], state["paused"], state["problems"]
        ));
        cx.ok("locations.list", json!({}))?;
        let projects = cx.ok("projects.list", json!({}))?;
        cx.check("projects.list is a list", projects.is_array(), "");

        // A version the companion does not speak.
        let mut port = cx.new_port()?;
        let hello = port.hello("probe", &[99], None, Duration::from_secs(10));
        cx.cover_hello(&hello);
        let (ok, detail) = match &hello {
            Hello::Error(e) => (
                e.code.as_str() == "unsupported-version"
                    && e.data.as_ref().is_some_and(|d| {
                        d["supported"]
                            .as_array()
                            .is_some_and(|s| s.contains(&json!(1)))
                    }),
                format!(
                    "{} {}",
                    e.code.as_str(),
                    e.data.clone().unwrap_or(Value::Null)
                ),
            ),
            other => (false, format!("{other:?}")),
        };
        cx.check(
            "hello with api [99] is unsupported-version, naming 1",
            ok,
            detail,
        );
        let closed = matches!(port.next(Duration::from_secs(5)), Next::Closed);
        cx.check("the connection closes after it", closed, "");
        drop(port);

        // An install number: well-formed and not; welcome either way.
        for (label, install) in [
            ("a well-formed install number", "probe-install-0123456789"),
            ("a malformed one", "bad install!"),
        ] {
            let mut port = cx.new_port()?;
            let hello = port.hello("probe", &[1], Some(install), Duration::from_secs(10));
            cx.cover_hello(&hello);
            cx.check(
                format!("hello with {label} is welcomed"),
                matches!(hello, Hello::Welcome(_)),
                format!("{hello:?}").chars().take(120).collect::<String>(),
            );
        }

        // hello twice on one connection, and a frame that is not a message: invalid-params with a null id, and
        // the connection stays open.
        let mut port = cx.new_port()?;
        cx.hello_on(&mut port)?;
        for (label, frame) in [
            (
                "a second hello",
                json!({"type": "hello", "extension": "probe", "api": [1]}),
            ),
            (
                "a frame that is not a message",
                json!({"type": "invoke", "id": 9}),
            ),
        ] {
            let _ = port.send_value(&frame);
            let (ok, detail) = match port.next(Duration::from_secs(5)) {
                Next::Frame(r) => match &r.frame {
                    ServerFrame::Error { id: None, error } => {
                        cx.cover_error(error.code.as_str());
                        (
                            error.code.as_str() == "invalid-params",
                            error.message.clone(),
                        )
                    }
                    other => (false, format!("{other:?}")),
                },
                other => (false, format!("{other:?}")),
            };
            cx.check(
                format!("{label} after hello is invalid-params with a null id"),
                ok,
                detail,
            );
            let ex = cx.call_on(&mut port, "companion.state", json!({}));
            cx.check(
                format!("…and the connection stays open after {label}"),
                ex.result().is_some(),
                ex.summary(),
            );
        }
        drop(port);

        // A first frame that is not hello.
        let mut port = cx.new_port()?;
        let _ = port.send_value(
            &json!({"type": "call", "id": 1, "method": "companion.state", "params": {}}),
        );
        let (ok, detail) = match port.next(Duration::from_secs(10)) {
            Next::Frame(r) => match &r.frame {
                ServerFrame::Error { error, .. } => (
                    error.code.as_str() == "invalid-params",
                    error.code.as_str().to_owned(),
                ),
                other => (false, format!("{other:?}")),
            },
            other => (false, format!("{other:?}")),
        };
        cx.check("a call before hello is invalid-params", ok, detail);
        let closed = matches!(port.next(Duration::from_secs(5)), Next::Closed);
        cx.check("the connection closes after it", closed, "");
        Ok(())
    }
}
