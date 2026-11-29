//! `limits`: the limits `welcome` announces, met as the page would meet them — a long answer in chunks, a request
//! above the limit, a burst of reads, the connections, the openings and the open files.

use crate::port::Next;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::json;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Limits;

impl Scenario for Limits {
    fn meta(&self) -> Meta {
        Meta::new(
            "limits",
            None,
            Kind::Auto,
            "limits from welcome: frame size and chunks, request size, reads per second, connections, openings per ten seconds, open files",
        )
        .methods(&["file.read", "search.start", "openFile.claim", "openFile.list", "page.activity"])
        .needs(&["server"])
        .tags(&["limits"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let max_frame = cx.limit("maxFrameBytes")?;
        let max_request = cx.limit("maxRequestBytes")?;
        let reads = cx.limit("readsPerSecond")?;
        let connections = cx.limit("maxBrowserConnections")?;
        let repo = cx.repo("big")?;
        let text = "ab\u{e9}\"\n".repeat(600_000);
        repo.write("large.txt", &text).or_fail()?;
        repo.write("small.txt", "small\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        let p = cx.add(&repo, true)?;

        // A 3.6 MB answer: chunks, each frame within the limit, joined back whole.
        let ex = cx.call("file.read", json!({"project": p, "path": "large.txt"}))?;
        let joined = ex.result().and_then(|r| r["text"].as_str()).map(str::len);
        cx.check(
            "the long text comes back whole",
            joined == Some(text.len()),
            format!("{joined:?} of {}", text.len()),
        );
        cx.check(
            "it came in chunks",
            ex.chunks() > 1,
            format!("{} chunks", ex.chunks()),
        );
        cx.check(
            "no frame above maxFrameBytes",
            u64::try_from(ex.largest_frame()).unwrap_or(u64::MAX) <= max_frame,
            format!("largest {} B, limit {max_frame} B", ex.largest_frame()),
        );

        // A streaming call cancelled at once: it ends with cancelled.
        let opts = crate::port::CallOpts {
            timeout: Duration::from_secs(30),
            cancel_after: Some(0),
        };
        let ex = cx.exchange("search.start", json!({"project": p, "pattern": "ab"}), opts)?;
        if ex.result().is_some() {
            cx.record_exchange(
                &ex,
                crate::scenario::StepStatus::Info,
                Some("the search finished before the cancel arrived".to_owned()),
            );
        } else {
            cx.judge(&ex, &crate::scenario::Expect::error("cancelled"));
        }

        // A request above maxRequestBytes.
        let read = cx.ok("file.read", json!({"project": p, "path": "small.txt"}))?;
        let huge = "x".repeat(usize::try_from(max_request).unwrap_or(8 << 20) + 1024);
        let opts = crate::port::CallOpts::default();
        let ex = cx.exchange(
            "file.save",
            json!({"project": p, "path": "small.txt", "baseHash": read["hash"], "text": huge}),
            opts,
        )?;
        let closing = match &ex.outcome {
            crate::port::Outcome::Closed(Some(e)) | crate::port::Outcome::Error(e) => {
                Some(e.code.as_str())
            }
            _ => None,
        };
        cx.record_exchange(
            &ex,
            if closing == Some("invalid-params") {
                crate::scenario::StepStatus::Pass
            } else {
                crate::scenario::StepStatus::Fail
            },
            Some("expected invalid-params".to_owned()),
        );
        cx.note(format!(
            "after a frame above maxRequestBytes the connection {}",
            if matches!(ex.outcome, crate::port::Outcome::Closed(_)) {
                "is closed (the page must connect again)"
            } else {
                "stays open"
            }
        ));
        cx.close_port();

        // A burst of reads above readsPerSecond, sent without waiting as a busy page could.
        let burst = usize::try_from(reads).unwrap_or(50) + 20;
        let port = cx.port()?;
        let mut ids = Vec::new();
        for _ in 0..burst {
            if let Ok(id) = port.send_call("file.read", json!({"project": p, "path": "small.txt"}))
            {
                ids.push(id);
            }
        }
        let (mut ok, mut limited, mut retry) = (0, 0, None);
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut answered = 0;
        while answered < ids.len() && Instant::now() < deadline {
            match port.next(Duration::from_secs(5)) {
                Next::Frame(r) => match r.frame {
                    ServerFrame::Result { id, .. } if ids.contains(&id) => {
                        ok += 1;
                        answered += 1;
                    }
                    ServerFrame::Error {
                        id: Some(id),
                        error,
                    } if ids.contains(&id) => {
                        answered += 1;
                        if error.code.as_str() == "rate-limited" {
                            limited += 1;
                            retry = error.data.map(|d| d["retryAfterMs"].clone());
                        }
                    }
                    _ => {}
                },
                Next::Timeout | Next::Closed => break,
                Next::Bad(_) => {}
            }
        }
        if limited > 0 {
            cx.cover_error("rate-limited");
        }
        cx.check(
            format!("{burst} reads at once: some answered rate-limited with retryAfterMs"),
            limited > 0 && retry.is_some(),
            format!("{ok} results, {limited} rate-limited, retryAfterMs {retry:?}"),
        );
        std::thread::sleep(Duration::from_millis(1100));

        // Connections: this one and three more; the next is refused.
        let mut others = Vec::new();
        let extra = usize::try_from(connections).unwrap_or(4).saturating_sub(1);
        for _ in 0..extra {
            let mut port = cx.new_port()?;
            cx.hello_on(&mut port)?;
            others.push(port);
        }
        let mut over = cx.new_port()?;
        let hello = over.hello("probe", &[1], None, Duration::from_secs(10));
        cx.cover_hello(&hello);
        cx.check(
            format!("connection {} is too-many-connections", connections + 1),
            matches!(&hello, crate::port::Hello::Error(e) if e.code.as_str() == "too-many-connections"),
            format!("{hello:?}").chars().take(160).collect::<String>(),
        );
        drop(over);
        drop(others);
        std::thread::sleep(Duration::from_millis(300));

        openings(cx)
    }
}

/// `opensPerTenSeconds` and `maxOpenFiles`, with `devtab open` as the person would run it (isolated only: it opens
/// many files).
fn openings(cx: &mut Cx) -> Flow<()> {
    if !cx.target.is_isolated() {
        cx.note("the limits of openings are checked only in the isolated home (they need many `devtab open`)");
        return Ok(());
    }
    let per_ten = usize::try_from(cx.limit("opensPerTenSeconds")?).unwrap_or(5);
    let max_open = usize::try_from(cx.limit("maxOpenFiles")?).unwrap_or(20);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
    cx.ok("page.activity", json!({"visible": true, "focusedAt": now}))?;
    let notes = cx.folder("many")?;
    for i in 0..=max_open {
        std::fs::write(notes.join(format!("n{i:02}.txt")), format!("note {i}\n")).or_fail()?;
    }
    // One more than the rate allows, at once.
    let mut refused = None;
    for i in 0..=per_ten {
        let out = cx.target.devtab(&["open", &format!("n{i:02}.txt")], &notes);
        if out.code != 0 {
            refused = Some((i, out));
            break;
        }
    }
    let detail = refused.as_ref().map_or_else(
        || "none refused".to_owned(),
        |(i, out)| format!("opening {} refused: {}", i + 1, out.text().trim()),
    );
    cx.check(
        format!("opening {} within ten seconds is refused", per_ten + 1),
        refused
            .as_ref()
            .is_some_and(|(i, out)| *i == per_ten && out.code == 3),
        detail,
    );
    claim_all(cx)?;
    // Up to one more than maxOpenFiles, at the rate allowed; the first is forgotten.
    let mut opened = per_ten;
    while opened <= max_open {
        std::thread::sleep(Duration::from_millis(10_500));
        for i in opened..(opened + per_ten).min(max_open + 1) {
            let out = cx.target.devtab(&["open", &format!("n{i:02}.txt")], &notes);
            if out.code != 0 {
                return cx.fail(format!("opening n{i:02}.txt: {}", out.text().trim()));
            }
        }
        opened = (opened + per_ten).min(max_open + 1);
        claim_all(cx)?;
    }
    let list = cx.ok("openFile.list", json!({}))?;
    let n = list["files"]
        .as_array()
        .or(list.as_array())
        .map_or(0, Vec::len);
    cx.check(
        format!("openFile.list keeps at most {max_open}"),
        n == max_open,
        format!("{n} files"),
    );
    cx.check(
        "the one opened first was forgotten",
        !list.to_string().contains("n00.txt"),
        "",
    );
    Ok(())
}

/// Claims every waiting opening of this page.
fn claim_all(cx: &mut Cx) -> Flow<()> {
    let pending = cx.ok("openFile.pending", json!({}))?;
    for token in pending["tokens"].as_array().into_iter().flatten() {
        let token = token
            .as_str()
            .or_else(|| token["token"].as_str())
            .unwrap_or_default()
            .to_owned();
        let opts = crate::port::CallOpts::default();
        let ex = cx.exchange("openFile.claim", json!({"token": token}), opts)?;
        if ex.result().is_none() {
            cx.record_exchange(
                &ex,
                crate::scenario::StepStatus::Fail,
                Some("expected a result".to_owned()),
            );
        }
    }
    cx.port()?.drain_events(Duration::from_millis(200));
    Ok(())
}
