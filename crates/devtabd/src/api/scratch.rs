//! The methods of scratches on disk: `scratch.list`, `scratch.read`, `scratch.write`, `scratch.rename`,
//! `scratch.delete` (see `crate::scratches` for the folder and `devtab_companion_api::scratch` for the rules). No
//! project, no server: the supervisor reads and writes only its own folder of scratches, by ids it gave.
//!
//! A write, in this order (writing not paused, checked by the dispatcher first): its parameters (an id not of the
//! companion's shape is `not-found`; a name or a language against the rules is `invalid-params`); the text's size
//! (`too-large`); the write rate; free space on the state's volume (`disk-low`); then the folder, one operation at a
//! time: the scratch is there (`not-found`), the count (`too-many-scratches`), the version (`conflict`). The journal
//! names the scratch by its id, never its name or text; a write of the text alone leaves no line. Each change is
//! told to every page that sees the scratch after the answer (`scratch.changed`, `crate::scratch_events`).
//!
//! Which scratches a page sees is its browser profile's (`crate::profiles`): another's id is `not-found` before any
//! of this (`super::profiles::refused`), a new one belongs to the page's profile, and a delete takes it out of that
//! profile only while another holds it.

use super::{Call, internal, invalid_field, params, to_value};
use crate::changes::ChangeError;
use crate::profiles::{Holder, Thing};
use crate::scratches::{Entry, Refused};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{Empty, NoParams};
use devtab_companion_api::scratch::{
    ScratchParams, ScratchRenameParams, ScratchSummary, ScratchText, ScratchWriteParams,
    check_name, valid_id, valid_language,
};
use serde_json::{Value, json};

pub fn not_found() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such scratch")
}

fn refused(call: &Call, e: Refused) -> ErrorBody {
    match e {
        Refused::NotFound => not_found(),
        Refused::Conflict(current) => ErrorBody::new(
            ErrorCode::Conflict,
            "the scratch changed since that version; nothing was written",
        )
        .with_data(json!({"currentVersion": current})),
        Refused::TooMany => ErrorBody::new(
            ErrorCode::TooManyScratches,
            "the companion keeps as many scratches as it allows; delete one first",
        )
        .with_data(json!({"limit": call.sup.limits.max_scratches})),
        Refused::Io(e) => {
            tracing::warn!(
                "{}: the scratches' folder failed: {}",
                call.rule.name,
                e.kind()
            );
            internal()
        }
    }
}

/// An id named by the page: one not of the companion's shape is no scratch.
fn check_id(id: &str) -> Result<(), ErrorBody> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(not_found())
    }
}

fn check_language(language: &str) -> Result<(), ErrorBody> {
    if valid_language(language) {
        Ok(())
    } else {
        Err(invalid_field(
            "language",
            "a language is a lowercase word of at most 32 characters (a–z, 0–9, _ and -)",
        ))
    }
}

fn check_scratch_name(call: &Call, name: &str) -> Result<(), ErrorBody> {
    check_name(name, call.sup.limits.max_scratch_name_chars)
        .map_err(|why| invalid_field("name", why))
}

/// Room to write: free space on the state's volume above `limits.diskFloorBytes`.
fn check_room(call: &Call) -> Result<(), ErrorBody> {
    let sup = &call.sup;
    let free = crate::sys::free_bytes(&sup.scratches.dir())
        .or_else(|_| crate::sys::free_bytes(&sup.layout.root))
        .unwrap_or(0);
    if free < sup.limits.disk_floor_bytes {
        let used = sup.scratches.usage().map_or(0, |(_, bytes)| bytes);
        return Err(ErrorBody::new(
            ErrorCode::DiskLow,
            "there is not enough free disk space to write the scratch safely",
        )
        .with_data(json!({
            "freeBytes": free,
            "floorBytes": sup.limits.disk_floor_bytes,
            "usedBytes": used,
            "budgetBytes": sup.limits.max_scratches.saturating_mul(sup.limits.max_scratch_bytes),
        })));
    }
    Ok(())
}

fn summary(entry: Entry) -> ScratchSummary {
    entry.summary
}

/// Tells every page of the scratch (`scratch.changed`) once this call's answer is queued.
fn tell_after(call: &Call, summary: &ScratchSummary) {
    let sup = call.sup.clone();
    let summary = summary.clone();
    call.after_reply(move || sup.scratch_saw(&summary));
}

pub fn list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let all = call
        .sup
        .scratches_seen(&call.sup.holder(&call.conn))
        .map_err(|e| refused(call, Refused::Io(e)))?;
    to_value(&all.into_iter().map(summary).collect::<Vec<_>>())
}

pub fn read(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ScratchParams = params(raw)?;
    check_id(&p.id)?;
    let max = call.sup.limits.max_scratch_bytes;
    let (entry, bytes) = call
        .sup
        .scratches
        .read(&p.id, max)
        .map_err(|e| refused(call, e))?;
    let Some(bytes) = bytes else {
        return Err(super::files::too_large(entry.summary.size, max));
    };
    // UTF-8 byte for byte; a file changed outside the page into something else is read as `windows-1252`.
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => super::history::copy_text(e.as_bytes()).0,
    };
    let s = entry.summary;
    to_value(&ScratchText {
        id: s.id,
        name: s.name,
        language: s.language,
        size: s.size,
        created: s.created,
        modified: s.modified,
        version: s.version,
        text,
    })
}

pub fn write(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ScratchWriteParams = params(raw)?;
    if let Some(id) = &p.id {
        check_id(id)?;
    }
    if let Some(name) = &p.name {
        check_scratch_name(call, name)?;
    }
    if let Some(language) = &p.language {
        check_language(language)?;
    }
    let sup = &call.sup;
    let max = sup.limits.max_scratch_bytes;
    if p.text.len() as u64 > max {
        return Err(super::files::too_large(p.text.len() as u64, max));
    }
    let made = match (&p.id, &p.base_version) {
        (None, None) => {
            let name = p
                .name
                .as_deref()
                .ok_or_else(|| invalid_field("name", "a new scratch needs a name"))?;
            let language = p
                .language
                .as_deref()
                .ok_or_else(|| invalid_field("language", "a new scratch needs a language"))?;
            sup.writes.take()?;
            check_room(call)?;
            let entry = sup
                .scratch_made(&sup.targets_of(&call.conn), || {
                    sup.scratches.create(
                        name,
                        language,
                        p.text.as_bytes(),
                        sup.limits.max_scratches,
                        sup.clock.now_ms(),
                    )
                })
                .map_err(|e| refused(call, e))?;
            call.journal_detail(json!({"scratch": entry.summary.id, "new": true}));
            entry
        }
        (None, Some(_)) => {
            return Err(invalid_field(
                "baseVersion",
                "a new scratch has no version yet: send baseVersion only with id",
            ));
        }
        (Some(_), None) => {
            return Err(invalid_field(
                "baseVersion",
                "a write of a scratch needs the version it started from (scratch.read, scratch.list)",
            ));
        }
        (Some(id), Some(base)) => {
            sup.writes.take()?;
            check_room(call)?;
            let entry = sup
                .scratches
                .write(
                    id,
                    base,
                    p.text.as_bytes(),
                    p.name.as_deref(),
                    p.language.as_deref(),
                )
                .map_err(|e| refused(call, e))?;
            if p.name.is_some() || p.language.is_some() {
                call.journal_detail(json!({"scratch": id, "renamed": true}));
            } else {
                // Saved every second or so while the person types: no line each time.
                call.journal_skip();
            }
            entry
        }
    };
    tell_after(call, &made.summary);
    to_value(&summary(made))
}

pub fn rename(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ScratchRenameParams = params(raw)?;
    check_id(&p.id)?;
    check_scratch_name(call, &p.name)?;
    if let Some(language) = &p.language {
        check_language(language)?;
    }
    call.sup.writes.take()?;
    let entry = call
        .sup
        .scratches
        .rename(&p.id, &p.name, p.language.as_deref())
        .map_err(|e| refused(call, e))?;
    call.journal_detail(json!({"scratch": p.id}));
    tell_after(call, &entry.summary);
    to_value(&summary(entry))
}

pub fn delete(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ScratchParams = params(raw)?;
    check_id(&p.id)?;
    call.sup.writes.take()?;
    let sup = call.sup.clone();
    if let Holder::Of(profile) = sup.holder(&call.conn) {
        sup.scratches.find(&p.id).map_err(|e| refused(call, e))?;
        let still = sup
            .profiles
            .let_go(&profile, Thing::Scratch, &p.id)
            .map_err(ChangeError::for_page)?;
        if !still.is_empty() {
            call.journal_detail(
                json!({"scratch": p.id, "profile": profile, "stillIn": still.len()}),
            );
            call.after_reply(move || sup.scratch_left(&p.id, &profile));
            return to_value(&Empty {});
        }
    }
    sup.scratches
        .delete(&p.id, sup.clock.now_ms())
        .map_err(|e| refused(call, e))?;
    call.journal_detail(json!({"scratch": p.id}));
    call.after_reply(move || sup.scratch_gone(&p.id));
    to_value(&Empty {})
}
