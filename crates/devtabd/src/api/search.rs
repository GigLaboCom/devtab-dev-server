//! `search.start` (§4.6, decided: ignored files are not searched by default): the server's `search_start` over the
//! whole project — the scope is always the project, the page cannot set it — streamed file by file; `cancel`
//! cancels it on the server; one search per connection; at most 5000 matches and 20 MiB.

use super::tree::IgnoredLookup;
use super::{Call, conn::Cancel, invalid_field, params, to_value};
use crate::policy::paths;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{SearchDone, SearchFile, SearchMatch, SearchParams};
use devtab_server_client::StreamItem;
use devtab_server_client::commands::{Command, SearchQuery};
use devtab_server_client::types::SearchEvent;
use serde_json::{Value, json};
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

fn check_masks(field: &str, masks: &[String]) -> Result<(), ErrorBody> {
    if masks.len() > 50
        || masks
            .iter()
            .any(|m| m.is_empty() || m.len() > 256 || m.chars().any(paths::is_control))
    {
        return Err(invalid_field(
            field,
            "at most 50 masks of 1 to 256 characters without control characters",
        ));
    }
    Ok(())
}

/// Releases the connection's search slot when the search ends.
struct SearchSlot<'a>(&'a Call);

impl Drop for SearchSlot<'_> {
    fn drop(&mut self) {
        self.0.conn.searches.fetch_sub(1, Ordering::SeqCst);
    }
}

// One straight sequence: check the parameters, take the slot, register the cancel, forward the stream.
#[allow(clippy::too_many_lines)]
pub fn start(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: SearchParams = params(raw)?;
    if p.pattern.is_empty() || p.pattern.len() > 1000 || p.pattern.contains('\0') {
        return Err(invalid_field(
            "pattern",
            "the pattern must be 1 to 1000 characters",
        ));
    }
    check_masks("include", &p.include)?;
    check_masks("exclude", &p.exclude)?;
    let limits = &call.sup.limits;
    let cap = u32::try_from(limits.max_search_matches).unwrap_or(5000);
    let max_matches = p.max_matches.unwrap_or(cap);
    if max_matches == 0 || max_matches > cap {
        return Err(invalid_field(
            "maxMatches",
            "maxMatches must be between 1 and 5000",
        ));
    }
    let per_conn = usize::try_from(limits.searches_per_connection).unwrap_or(1);
    if call.conn.searches.fetch_add(1, Ordering::SeqCst) >= per_conn {
        call.conn.searches.fetch_sub(1, Ordering::SeqCst);
        return Err(ErrorBody::new(
            ErrorCode::RateLimited,
            "a search is already running on this connection",
        )
        .with_data(json!({"retryAfterMs": 500})));
    }
    let _slot = SearchSlot(call);
    let project = call.project()?;
    let request = call.sup.request_id();
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: Some((request, project.window.clone())),
            },
        );
    let query = SearchQuery {
        pattern: p.pattern,
        is_regex: p.is_regex,
        case_sensitive: p.case_sensitive,
        whole_word: p.whole_word,
        include: p.include,
        exclude: p.exclude,
        max_matches,
    };
    let rx = call.invoke_stream(&Command::SearchStart { request, query })?;
    let mut ignored = IgnoredLookup::new(call)?;
    let (mut files, mut matches, mut bytes, mut truncated) = (0u32, 0u32, 0u64, false);
    let mut stopped = false;
    for item in rx {
        match item {
            StreamItem::Data(value) => {
                if stopped || call.cancelled() {
                    continue;
                }
                let file = match serde_json::from_value::<SearchEvent>(value) {
                    Ok(SearchEvent::File { file }) => file,
                    Ok(SearchEvent::Done { summary }) => {
                        truncated |= summary.limit_hit;
                        continue;
                    }
                    Err(_) => continue,
                };
                let Some(rel) = paths::server_path_to_rel(&project.root, &file.path) else {
                    continue;
                };
                if !p.include_ignored && ignored.ignored(&rel) {
                    continue;
                }
                let found = SearchFile {
                    path: rel,
                    matches: file
                        .matches
                        .into_iter()
                        .map(|m| SearchMatch {
                            line: m.line,
                            text: m.text,
                            ranges: m.ranges,
                        })
                        .collect(),
                };
                let data = to_value(&found)?;
                let size = data.to_string().len() as u64;
                let count = u32::try_from(found.matches.len()).unwrap_or(u32::MAX);
                if bytes + size > limits.max_search_bytes
                    || matches.saturating_add(count) > max_matches
                {
                    truncated = true;
                    stopped = true;
                    let _ = call.invoke(&Command::CancelRequest { request });
                    continue;
                }
                bytes += size;
                matches += count;
                files += 1;
                if !call.stream(data) {
                    stopped = true;
                    let _ = call.invoke(&Command::CancelRequest { request });
                }
            }
            StreamItem::Done(result) => {
                if call.cancelled() {
                    return Err(ErrorBody::new(
                        ErrorCode::Cancelled,
                        "the search was cancelled",
                    ));
                }
                result.map_err(|_| super::internal())?;
            }
        }
    }
    if call.cancelled() {
        return Err(ErrorBody::new(
            ErrorCode::Cancelled,
            "the search was cancelled",
        ));
    }
    to_value(&SearchDone {
        files,
        matches,
        truncated,
    })
}
