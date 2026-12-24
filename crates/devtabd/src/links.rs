//! The entry of links: `devtab://file/<path>[?line=N[&column=M]]` (`devtab_companion_api::open::parse_link`), handed
//! over by the helper on `open.sock` (entry `url`). Any web page, message or program can make such a link, so a link
//! is only a request, and its power is bounded here, not by the browser's question (research of "Open With", §4.1,
//! §4.4):
//!
//! - links are off by default (`[integration.url] on`), and off again after three cancels in a row within ten
//!   minutes, until `devtab integrate on url`;
//! - a secret place or a file that runs by itself (`policy::places`, judged on the path as given and on the canonical
//!   path) is refused as `not-found` — the same answer as a file that does not exist, and no window;
//! - a file of an added project opens as that project's file, with the project's class, without a window: the page
//!   can open it anyway;
//! - a file already in the list of open files opens as it is there, without a window, for the same reason;
//! - any other file: refused with `[integration.url] outside = "refuse"` (the default while the companion has no
//!   window of its own); with `confirm`, only after the companion's window ("Cancel" by default, two minutes), and
//!   then read-only — only a person (`devtab open`, Finder's Open With) makes it writable;
//! - at most `limits.opensPerTenSeconds` links in ten seconds (counted apart from a person's openings), one window
//!   at a time, at most `limits.maxPendingOpens` openings waiting.
//!
//! Nothing in a link runs anything: it names a file and a place in it, and the supervisor builds everything else.
//! A link still runs nothing; a click in the terminal at `allow` may, by the person's setting (`terminal.openPath`
//! with `system`: the system's default program for the file's type).

use crate::confirm::render::{self, Subject};
use crate::confirm::{Asked, Origin, Outcome, Request};
use crate::open_files::{FileEntry, OpenOutcome, Target, mode_name, read_text_bytes, reason_name};
use crate::policy::places::{self, Decision, Entry, Facts, Place, PlaceRules};
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{LinkOutside, Opened};
use devtab_companion_api::errors::ErrorCode;
use devtab_companion_api::methods::{FileMode, OpenedVia};
use devtab_companion_api::open::parse_link;
use devtab_companion_api::platform::OPEN_WITH_MENU;
use serde_json::json;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

/// Cancels in a row …
pub const CANCELS_TO_STOP: usize = 3;
/// … within this window turn links off.
pub const CANCEL_WINDOW_MS: u64 = 10 * 60_000;

/// The links' state kept in memory: when the recent cancels were (a confirmed link clears them).
#[derive(Default)]
pub struct LinkState {
    cancels: Mutex<Vec<u64>>,
}

/// Why a link opened nothing: the code and the sentence for the helper, and what decided, for the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRefused {
    pub code: String,
    pub message: String,
    /// `invalid`, `off`, `stopped`, `flow`, `missing`, `place`, `outside`, `content`, `unavailable`, `busy`,
    /// `not-shown`, `declined`, `changed`.
    pub why: &'static str,
}

fn refused(code: &str, message: impl Into<String>, why: &'static str) -> LinkRefused {
    LinkRefused {
        code: code.to_owned(),
        message: message.into(),
        why,
    }
}

/// The one answer for a file that is not there and for a place a link never opens.
fn not_found(why: &'static str) -> LinkRefused {
    refused(ErrorCode::NotFound.as_str(), "no such file", why)
}

impl Supervisor {
    /// A link the helper handed over: checked again, judged by the rules above, opened or refused. `ready` gets the
    /// bundle identifier of the browser the page is expected in, once the opening is made and before a page is told
    /// or a browser started.
    #[allow(clippy::too_many_lines)] // the link's checks, in their order
    pub fn open_from_link(
        &self,
        raw: &str,
        ready: &dyn Fn(Option<String>),
    ) -> Result<OpenOutcome, LinkRefused> {
        let link = parse_link(raw).map_err(|m| refused("invalid-params", m, "invalid"))?;
        let url = lock(&self.config).integration.url;
        if !url.on {
            return Err(refused(
                "off",
                "links are off; `devtab integrate on url` turns them on",
                "off",
            ));
        }
        if self.links_stopped() {
            return Err(refused(
                "off",
                "links were turned off after three cancels within ten minutes; `devtab integrate on url` turns them \
                 on again",
                "stopped",
            ));
        }
        let now = self.clock.now_ms();
        self.prune_open_files();
        self.room_for_an_opening(now, crate::open_files::Counted::Link, true)
            .map_err(|e| refused(e.code.as_str(), e.message, "flow"))?;
        let home = devtab_companion_api::platform::canonicalize(&self.layout.home)
            .unwrap_or(self.layout.home.clone());
        let state = devtab_companion_api::platform::canonicalize(&self.layout.root)
            .unwrap_or(self.layout.root.clone());
        let secrets = self.secret_names();
        let rules = PlaceRules {
            home: &home,
            state: &state,
            secrets: &secrets,
        };
        let given = Path::new(&link.path);
        // The path as given first, before the file system is asked anything: a secret place answers the same
        // whether or not the file exists.
        if places::place(given, &rules) != Place::Plain {
            return Err(not_found("place"));
        }
        let canonical = devtab_companion_api::platform::canonicalize(given)
            .map_err(|_| not_found("missing"))?;
        let meta = std::fs::symlink_metadata(&canonical)
            .ok()
            .filter(|m| m.file_type().is_file())
            .ok_or_else(|| not_found("missing"))?;
        let id = crate::sys::file_id(&canonical, &meta);
        let place = places::place_of(&canonical, given, &rules);
        let any = Facts {
            local: true,
            utf8: true,
            writable: true,
            requested_read: false,
        };
        let Decision::Open { mode, .. } = places::decide(Entry::Link, place, FileMode::Edit, &any)
        else {
            return Err(not_found("place"));
        };
        let display = self.display(&canonical);
        let ready_now = |target: &Target| ready(self.activation_target(target));
        // A file of an added project: the project's class, no window.
        if let Some((project, rel)) = self
            .project_holding(&canonical)
            .map_err(|_| not_found("place"))?
        {
            let mut o = self
                .open_project_file(
                    project,
                    rel,
                    display,
                    (link.line, link.column),
                    OpenedVia::Link,
                    &ready_now,
                    now,
                )
                .map_err(|e| refused(e.code.as_str(), e.message, "flow"))?;
            o.detail["confirmed"] = json!("project");
            return Ok(o);
        }
        // A file already open: as it is in the list, no window.
        if let Some(entry) = self.open_files.at(&canonical) {
            let entry = self.open_file(&entry.id).unwrap_or(entry);
            return self.offer_listed(
                &entry,
                display,
                (link.line, link.column),
                &ready_now,
                "files-list",
            );
        }
        if url.outside == LinkOutside::Refuse {
            return Err(refused(
                "outside-projects",
                format!(
                    "links open only files of the added projects, and {display} is outside them; `devtab open` or \
                     {OPEN_WITH_MENU} opens it"
                ),
                "outside",
            ));
        }
        read_text_bytes(
            &canonical,
            self.limits.max_text_bytes,
            self.limits.binary_sniff_bytes,
        )
        .map_err(|e| match e.code {
            ErrorCode::TooLarge => refused(
                ErrorCode::TooLarge.as_str(),
                "the file is larger than the page opens (5 MiB of text)",
                "content",
            ),
            ErrorCode::Binary => refused(
                ErrorCode::Binary.as_str(),
                "the file is binary; the page opens text files only",
                "content",
            ),
            _ => not_found("missing"),
        })?;
        // The companion's window, one at a time.
        let confirmer = self.link_confirmer();
        if !confirmer.available() {
            return Err(refused(
                ErrorCode::ConfirmationUnavailable.as_str(),
                format!(
                    "the companion has no window to ask you in, so a link to a file outside the added projects is \
                     refused; `devtab open` or {OPEN_WITH_MENU} opens it"
                ),
                "unavailable",
            ));
        }
        let busy = self
            .requests
            .begin()
            .map_err(|e| refused(e.code.as_str(), e.message, "busy"))?;
        let prompt = render::prompt(
            Origin::Link,
            Asked::OpenLink,
            &Subject {
                display_path: display.clone(),
                ..Subject::default()
            },
        )
        .map_err(|e| {
            refused(
                "invalid-params",
                format!("the file cannot be shown to you: {}", e.0),
                "not-shown",
            )
        })?;
        let request = Request {
            origin: Origin::Link,
            asked: Asked::OpenLink,
            prompt,
        };
        let outcome = confirmer.confirm(&request, &AtomicBool::new(false));
        drop(busy);
        match outcome {
            Outcome::Yes { .. } => lock(&self.links.cancels).clear(),
            Outcome::No | Outcome::TimedOut => {
                let stopped = self.link_cancelled();
                return Err(refused(
                    ErrorCode::ConfirmationDeclined.as_str(),
                    if stopped {
                        "not confirmed; nothing was opened. That was the third cancel within ten minutes: links are \
                         off until `devtab integrate on url`"
                    } else {
                        "not confirmed; nothing was opened"
                    },
                    "declined",
                ));
            }
            Outcome::Cancelled | Outcome::Unavailable => {
                return Err(refused(
                    ErrorCode::ConfirmationUnavailable.as_str(),
                    "the companion's window could not ask you; nothing was opened",
                    "unavailable",
                ));
            }
        }
        // What the person confirmed must still be what opens: the same canonical path, the same file.
        let same = devtab_companion_api::platform::canonicalize(given)
            .is_ok_and(|c| c == canonical)
            && std::fs::symlink_metadata(&canonical).is_ok_and(|m| {
                m.file_type().is_file() && crate::sys::file_id(&canonical, &m) == id
            });
        if !same {
            return Err(refused(
                ErrorCode::NotFound.as_str(),
                "the file changed while you were asked; nothing was opened",
                "changed",
            ));
        }
        if let Some(entry) = self.open_files.at(&canonical) {
            return self.offer_listed(
                &entry,
                display,
                (link.line, link.column),
                &ready_now,
                "files-list",
            );
        }
        let now = self.clock.now_ms();
        let entry = self
            .keep_open_file(FileEntry {
                id: String::new(),
                path: canonical,
                dev: id.0,
                ino: id.1,
                mode,
                reason: None,
                secret: false,
                executes: false,
                via: OpenedVia::Link,
                opened_ms: now,
            })
            .map_err(|e| refused(e.code.as_str(), e.message, "flow"))?;
        self.offer_listed(
            &entry,
            display,
            (link.line, link.column),
            &ready_now,
            "window",
        )
    }

    /// Offers an open file as it is in the list: told to a page, or the browser started.
    fn offer_listed(
        &self,
        entry: &FileEntry,
        display: String,
        (line, column): (Option<u32>, Option<u32>),
        ready: &dyn Fn(&Target),
        confirmed: &str,
    ) -> Result<OpenOutcome, LinkRefused> {
        let now = self.clock.now_ms();
        let (delivered, token) = self
            .offer(&Target::File(entry.id.clone()), line, column, ready, now)
            .map_err(|e| refused(e.code.as_str(), e.message, "flow"))?;
        let browser = (!delivered).then(|| self.start_browser_for(&token, None));
        let (mode, reason) = self.file_mode(entry);
        let mut detail = json!({"entry": "link", "target": "file", "mode": mode_name(mode),
                                "confirmed": confirmed, "delivered": delivered});
        if let Some(r) = reason {
            detail["reason"] = json!(reason_name(r));
        }
        if let Some(b) = &browser {
            detail["browser"] = json!(b.outcome);
        }
        Ok(OpenOutcome {
            answer: Opened {
                target: "file".into(),
                id: entry.id.clone(),
                display_path: display,
                mode: mode_name(mode).into(),
                reason: reason.map(|r| reason_name(r).to_owned()),
                executes: entry.executes,
                delivered,
                wait_ms: self.limits.open_token_ms,
                browser,
            },
            file: Some(entry.id.clone()),
            project: None,
            detail,
        })
    }

    /// A cancel (or a window not answered in time): the third in a row within ten minutes turns links off. Returns
    /// whether it did.
    fn link_cancelled(&self) -> bool {
        let now = self.clock.now_ms();
        let mut cancels = lock(&self.links.cancels);
        cancels.retain(|at| now.saturating_sub(*at) < CANCEL_WINDOW_MS);
        cancels.push(now);
        if cancels.len() < CANCELS_TO_STOP {
            return false;
        }
        cancels.clear();
        drop(cancels);
        self.stop_links();
        self.journal.record_detail(
            "link",
            "stop",
            None,
            "ok",
            0,
            Some(json!({"why": "three cancels within ten minutes"})),
        );
        true
    }
}
