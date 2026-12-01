//! `log.write`: the page's diagnostics, written to `logs/browser.log` (`devtab_log::browser`). The method exists only
//! while the person accepts the page's records (`[browser] accept`, `devtab log browser on`): otherwise the dispatcher
//! answers `unknown-method` and `welcome.methods` does not list it. The page chooses nothing of the companion's: not
//! the file, not the level, not its connection's number — `conn` is the connection the batch came on.
//!
//! Order: the batch's own shape (`invalid-params`: an unknown field, a `visit` outside its pattern, no record or more
//! than 50, more than 32 KiB of JSON); free space below `limits.diskFloorBytes` (`disk-low`, nothing written); then
//! each record on its own — one not of the schema's shape is dropped and counted, the others go to the intake (level,
//! rate for the whole companion, cleaning, cutting). No line in the journal of actions (`allowlist::UNJOURNALED`).

use super::{Call, invalid_field, params, to_value};
use crate::state::Supervisor;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    BrowserLogAccepts, BrowserLogContext, BrowserLogLevel, BrowserLogRecord, BrowserLogValue,
    LOG_MAX_BATCH_BYTES, LOG_MAX_FIELDS, LOG_MAX_RECORDS, LogWriteResult,
};
use devtab_log::browser::{Dropped, Entry, Field, Refused};
use devtab_log::record::Level;
use serde::Deserialize;
use serde_json::{Value, json};

/// The method's name.
pub const METHOD: &str = "log.write";

/// The batch, its records not looked at yet: a record of the wrong shape drops itself, not the batch.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    visit: String,
    records: Vec<Value>,
}

/// A level as `companion.state.log.browser` and the answer name it.
pub fn accepts(level: Option<Level>) -> BrowserLogAccepts {
    match level {
        None => BrowserLogAccepts::Off,
        Some(Level::Trace | Level::Debug) => BrowserLogAccepts::Debug,
        Some(Level::Info) => BrowserLogAccepts::Info,
        Some(Level::Warn) => BrowserLogAccepts::Warn,
        Some(Level::Error) => BrowserLogAccepts::Error,
    }
}

/// The same, as a word (`devtab status`, `devtab log status`, `devtab doctor`).
pub fn level_name(level: Option<Level>) -> &'static str {
    match accepts(level) {
        BrowserLogAccepts::Debug => "debug",
        BrowserLogAccepts::Info => "info",
        BrowserLogAccepts::Warn => "warn",
        BrowserLogAccepts::Error => "error",
        BrowserLogAccepts::Off => "off",
    }
}

fn level_of(level: BrowserLogLevel) -> Level {
    match level {
        BrowserLogLevel::Debug => Level::Debug,
        BrowserLogLevel::Info => Level::Info,
        BrowserLogLevel::Warn => Level::Warn,
        BrowserLogLevel::Error => Level::Error,
    }
}

fn context_name(ctx: BrowserLogContext) -> &'static str {
    match ctx {
        BrowserLogContext::Page => "page",
        BrowserLogContext::Worker => "worker",
        BrowserLogContext::Popup => "popup",
        BrowserLogContext::Viewer => "viewer",
    }
}

/// One record, if it is of the schema's shape (its lengths aside: a long text is cut, not refused).
fn entry(raw: Value) -> Option<Entry> {
    let r: BrowserLogRecord = serde_json::from_value(raw).ok()?;
    if !devtab_log::browser::valid_category(&r.cat) {
        return None;
    }
    let fields = r.fields.unwrap_or_default();
    if fields.len() > LOG_MAX_FIELDS
        || !fields
            .keys()
            .all(|k| devtab_log::browser::valid_field_name(k))
    {
        return None;
    }
    Some(Entry {
        level: level_of(r.level),
        cat: r.cat,
        msg: r.msg,
        ctx: context_name(r.ctx),
        call: r.call,
        page_ms: r.t,
        fields: fields
            .into_iter()
            .map(|(name, value)| {
                let value = match value {
                    None => Field::Null,
                    Some(BrowserLogValue::Text(s)) => Field::Text(s),
                    Some(BrowserLogValue::Number(n)) => Field::Number(n),
                    Some(BrowserLogValue::Flag(b)) => Field::Flag(b),
                };
                (name, value)
            })
            .collect(),
        fatal: r.fatal == Some(true),
    })
}

/// `log.write`.
pub fn write(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let sup = &call.sup;
    let bytes = raw.to_string().len();
    let batch: Batch = params(raw)?;
    if !devtab_log::browser::valid_visit(&batch.visit) {
        return Err(invalid_field(
            "visit",
            "`visit` is 8 to 16 characters A–Z a–z 0–9 - _",
        ));
    }
    if batch.records.is_empty() || batch.records.len() > LOG_MAX_RECORDS {
        return Err(invalid_field("records", "a batch holds 1 to 50 records"));
    }
    if bytes > LOG_MAX_BATCH_BYTES {
        return Err(invalid_field(
            "records",
            "a batch holds at most 32 KiB of JSON",
        ));
    }
    let count = batch.records.len() as u64;
    if let Some(free) = disk_low(sup) {
        sup.browser_log.count(Dropped {
            disk: count,
            ..Dropped::default()
        });
        summarize(sup);
        return Err(ErrorBody::new(
            ErrorCode::DiskLow,
            "there is not enough free disk space to write the page's records",
        )
        .with_data(json!({"freeBytes": free, "floorBytes": sup.limits.disk_floor_bytes})));
    }
    let mut misshapen = 0u32;
    let entries: Vec<Entry> = batch
        .records
        .into_iter()
        .filter_map(|r| {
            let e = entry(r);
            if e.is_none() {
                misshapen += 1;
            }
            e
        })
        .collect();
    let outcome = sup.browser_log.write(
        call.conn.id,
        &batch.visit,
        entries,
        misshapen,
        sup.clock.now_ms(),
    );
    summarize(sup);
    match outcome {
        Ok(w) => to_value(&LogWriteResult {
            accepted: w.accepted,
            dropped: w.dropped,
            level: accepts(w.level),
            retry_after_ms: w.retry_after_ms,
        }),
        Err(Refused::Rate { retry_after_ms }) => Err(ErrorBody::new(
            ErrorCode::RateLimited,
            "too many records from the browser; retry later",
        )
        .with_data(json!({ "retryAfterMs": retry_after_ms }))),
        // The person turned it off between the dispatcher's look and now.
        Err(Refused::Off) => Err(ErrorBody::new(
            ErrorCode::UnknownMethod,
            "this companion does not offer that method",
        )
        .with_data(json!({ "method": METHOD }))),
    }
}

/// The free space of the state's volume, when it is below the floor.
fn disk_low(sup: &Supervisor) -> Option<u64> {
    let floor = sup.limits.disk_floor_bytes;
    if floor == 0 {
        return None;
    }
    let free = crate::sys::free_bytes(&sup.layout.root).unwrap_or(0);
    (free < floor).then_some(free)
}

/// Says in the debug log what of the page's records was dropped, at most once a minute.
pub fn summarize(sup: &Supervisor) {
    if let Some(d) = sup.browser_log.tick(sup.clock.now_ms()) {
        tracing::warn!(
            target: "devtabd::browser",
            shape = d.shape,
            level = d.level,
            rate = d.rate,
            disk = d.disk,
            "{} record(s) from the browser dropped",
            d.total()
        );
    }
}
