//! One record of a log. JSON Lines, the field names short and their meaning that of the OpenTelemetry log data
//! model: `ts` (the time the companion wrote it), `level` (`SeverityText`, small letters), `target`
//! (`InstrumentationScope`), `msg` (`Body`), `pid`, then the attributes (`conn`, `call`, `method`, `outcome`, `ms`,
//! …) in the order they were given:
//!
//! ```text
//! {"ts":"2026-12-01T18:15:27.117Z","level":"debug","target":"devtabd::api","msg":"call finished","pid":50367,"conn":7,"call":42,"method":"file.save","outcome":"ok","ms":12}
//! ```
//!
//! or, with `format = "text"`, `2026-12-01T18:15:27.117Z DEBUG devtabd::api call finished conn=7 call=42 …`.
//! Nothing a record holds can forge a line: in JSON every control character and every bidirectional or invisible
//! one is written `\uXXXX`; in text they are written `\u{…}`.

use crate::config::{Format, Time};
use std::fmt::Write as _;

/// A record's level, as `tracing` has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    /// `info`, `INFO`, `warning`, … → the level.
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "trace" => Some(Self::Trace),
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warn),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    pub fn from_tracing(level: tracing::Level) -> Self {
        match level {
            tracing::Level::TRACE => Self::Trace,
            tracing::Level::DEBUG => Self::Debug,
            tracing::Level::INFO => Self::Info,
            tracing::Level::WARN => Self::Warn,
            tracing::Level::ERROR => Self::Error,
        }
    }
}

/// An attribute's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    I64(i64),
    U64(u64),
    F64(f64),
    Bool(bool),
    Null,
    /// Named values inside one attribute (the page's `fields`): an object in JSON, `name.key=value` in text.
    Object(Vec<(String, Value)>),
}

/// `value` as JSON.
fn json_value(out: &mut String, value: &Value) {
    match value {
        Value::Str(s) => json_string(out, s),
        Value::I64(n) => {
            let _ = write!(out, "{n}");
        }
        Value::U64(n) => {
            let _ = write!(out, "{n}");
        }
        Value::F64(n) if n.is_finite() => {
            let _ = write!(out, "{n}");
        }
        Value::F64(n) => json_string(out, &n.to_string()),
        Value::Bool(b) => {
            let _ = write!(out, "{b}");
        }
        Value::Null => out.push_str("null"),
        Value::Object(fields) => {
            out.push('{');
            for (i, (name, value)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(out, name);
                out.push(':');
                json_value(out, value);
            }
            out.push('}');
        }
    }
}

/// `value` as `name=value` pairs of a line of text: an object's values each under `name.key`.
fn text_pairs(name: &str, value: &Value, out: &mut Vec<(String, String)>) {
    let shown = match value {
        Value::Str(s) => s.clone(),
        Value::I64(n) => n.to_string(),
        Value::U64(n) => n.to_string(),
        Value::F64(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_owned(),
        Value::Object(fields) => {
            for (key, value) in fields {
                text_pairs(&format!("{name}.{key}"), value, out);
            }
            return;
        }
    };
    out.push((name.to_owned(), shown));
}

/// One record.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub ts: String,
    pub level: Level,
    pub target: String,
    pub msg: String,
    pub pid: u32,
    pub fields: Vec<(String, Value)>,
}

/// The time now, RFC 3339 with milliseconds: `2026-12-01T18:15:27.117Z`, or with the local offset.
pub fn now(time: Time) -> String {
    match time {
        Time::Utc => jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string(),
        Time::Local => jiff::Zoned::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string(),
    }
}

/// A time given in ms since the epoch, as [`now`] writes it; `None` for one out of range.
pub fn at_ms(ms: u64, time: Time) -> Option<String> {
    let ts = jiff::Timestamp::from_millisecond(i64::try_from(ms).ok()?).ok()?;
    Some(match time {
        Time::Utc => ts.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        Time::Local => ts
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string(),
    })
}

/// Bidirectional controls and invisible characters (S13): they would make a line read other than it is.
pub fn deceptive(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// `text` as a JSON string, quotes included.
pub fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || deceptive(c) => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `text` for a line of text: control, bidirectional and invisible characters written `\u{…}`.
pub fn text_safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || deceptive(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

impl Record {
    /// The record in `format`, without the line end.
    pub fn line(&self, format: Format) -> String {
        match format {
            Format::Json => self.json(),
            Format::Text => self.text(),
        }
    }

    /// One JSON object.
    pub fn json(&self) -> String {
        let mut out = String::with_capacity(128 + self.msg.len());
        out.push_str("{\"ts\":");
        json_string(&mut out, &self.ts);
        out.push_str(",\"level\":");
        json_string(&mut out, self.level.as_str());
        out.push_str(",\"target\":");
        json_string(&mut out, &self.target);
        out.push_str(",\"msg\":");
        json_string(&mut out, &self.msg);
        let _ = write!(out, ",\"pid\":{}", self.pid);
        for (name, value) in &self.fields {
            out.push(',');
            json_string(&mut out, name);
            out.push(':');
            json_value(&mut out, value);
        }
        out.push('}');
        out
    }

    /// One line of text: `ts LEVEL target msg name=value …` (a record of the browser: `… browser: msg …`, so that
    /// it cannot be taken for the companion's own).
    pub fn text(&self) -> String {
        let mut fields = Vec::new();
        for (name, value) in &self.fields {
            text_pairs(name, value, &mut fields);
        }
        text_line(
            &self.ts,
            self.level.as_str(),
            shown_target(&self.target),
            &self.msg,
            &fields,
        )
    }
}

/// The target as a line of text shows it: the browser's records as `browser:`.
pub fn shown_target(target: &str) -> &str {
    if target == BROWSER_TARGET {
        "browser:"
    } else {
        target
    }
}

/// The target of the records of the browser (`logs/browser.log`).
pub const BROWSER_TARGET: &str = "browser";

/// A line of text from a record's parts (also how `devtab log tail` shows a JSON record).
pub fn text_line(
    ts: &str,
    level: &str,
    target: &str,
    msg: &str,
    fields: &[(String, String)],
) -> String {
    let mut out = format!(
        "{} {:5} {} {}",
        text_safe(ts),
        level.to_ascii_uppercase(),
        text_safe(target),
        text_safe(msg)
    );
    for (name, value) in fields {
        let value = text_safe(value);
        if value.is_empty() || value.contains([' ', '=', '"']) {
            let _ = write!(
                out,
                " {}=\"{}\"",
                text_safe(name),
                value.replace('"', "\\\"")
            );
        } else {
            let _ = write!(out, " {}={value}", text_safe(name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            ts: "2026-12-01T18:15:27.117Z".into(),
            level: Level::Debug,
            target: "devtabd::api".into(),
            msg: "call finished".into(),
            pid: 50367,
            fields: vec![
                ("conn".into(), Value::U64(7)),
                ("call".into(), Value::U64(42)),
                ("method".into(), Value::Str("file.save".into())),
                ("outcome".into(), Value::Str("ok".into())),
                ("ms".into(), Value::U64(12)),
            ],
        }
    }

    #[test]
    fn a_record_is_one_json_object_in_the_given_order() {
        let line = record().json();
        assert_eq!(
            line,
            r#"{"ts":"2026-12-01T18:15:27.117Z","level":"debug","target":"devtabd::api","msg":"call finished","pid":50367,"conn":7,"call":42,"method":"file.save","outcome":"ok","ms":12}"#
        );
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["call"], 42);
    }

    #[test]
    fn a_record_is_one_line_of_text() {
        assert_eq!(
            record().text(),
            "2026-12-01T18:15:27.117Z DEBUG devtabd::api call finished conn=7 call=42 method=file.save outcome=ok ms=12"
        );
    }

    #[test]
    fn nothing_in_a_record_forges_a_line_or_hides_text() {
        let mut r = record();
        r.msg = "saved\n{\"level\":\"error\"} \u{202E}txt.exe\u{1b}[31m".into();
        r.fields = vec![("note".into(), Value::Str("a \"b\"\r\n\u{200B}".into()))];
        let json = r.json();
        assert_eq!(json.lines().count(), 1);
        assert!(
            json.contains(r#""msg":"saved\n{\"level\":\"error\"} \u202etxt.exe\u001b[31m""#),
            "{json}"
        );
        assert!(json.contains(r#""note":"a \"b\"\r\n\u200b""#), "{json}");
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["level"], "debug");
        let text = r.text();
        assert_eq!(text.lines().count(), 1);
        assert!(
            text.contains("saved\\u{a}{\"level\":\"error\"} \\u{202e}txt.exe\\u{1b}[31m"),
            "{text}"
        );
        assert!(
            text.contains(r#"note="a \"b\"\u{d}\u{a}\u{200b}""#),
            "{text}"
        );
    }

    #[test]
    fn the_time_is_rfc_3339_with_milliseconds() {
        let utc = now(Time::Utc);
        assert_eq!(utc.len(), "2026-12-01T18:15:27.117Z".len(), "{utc}");
        assert!(utc.ends_with('Z') && utc.as_bytes()[10] == b'T', "{utc}");
        let local = now(Time::Local);
        assert_eq!(
            local.len(),
            "2026-12-01T18:15:27.117+01:00".len(),
            "{local}"
        );
    }
}
