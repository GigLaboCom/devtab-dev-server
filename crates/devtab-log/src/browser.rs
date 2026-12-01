//! Records from the extension's pages (`log.write`): untrusted input, taken only while the person turned it on
//! (`[browser] accept`), written to `logs/browser.log` and nowhere else.
//!
//! - **What is taken:** a record at the level in effect or above — the strictest of `[browser] level` (or the level
//!   `[browser] categories` gives its category) and of a directive that names the target `browser` (the bare level
//!   of the directives does not count: it is for the companion's own records).
//! - **How much:** `[browser] records_per_minute` for all pages together, a token bucket for the whole process (more
//!   connections buy nothing, S16); a batch that finds no room is refused whole ([`Refused::Rate`]), one that finds
//!   room for part of it writes that part and drops the rest.
//! - **What is written:** the companion's time, the connection it came on (`conn`, never the record's), `src:
//!   "browser"`, the target `browser`; the page's fields inside `fields`. Every value is cleaned as the companion's
//!   own ([`Cleaner`]); a path in the message is always `<path>`. A text above [`MAX_TEXT_CHARS`] is cut, and a
//!   record above `[browser] max_record` loses fields from the end, then half its message, until it fits; either
//!   marks it `cut: true`.
//! - **Where:** `browser.log`, which rotates by itself (a quarter of `[browser] max_bytes`, three rotated files kept)
//!   and never removes another log's files — the companion's own log cannot be pushed out by the page.
//! - **What is dropped** is counted by reason and said once a minute ([`Intake::tick`]), never record by record.

use crate::clean::Cleaner;
use crate::config::{Format, LogConfig, Time};
use crate::directives::Named;
use crate::record::{self, BROWSER_TARGET, Level, Record, Value};
use crate::redact::{Home, MASK};
use crate::writer::{Limits, Opener, Rotating};
use std::path::Path;
use std::sync::{Mutex, PoisonError, RwLock};

/// The records of the browser inside the logs folder.
pub const BROWSER_LOG: &str = "browser.log";
/// The most characters of a message or of a field's text once cleaned; the rest is cut.
pub const MAX_TEXT_CHARS: usize = 200;
/// Rotated files of `browser.log` kept.
const KEEP: usize = 3;
/// The least time between two summaries of what was dropped.
pub const SUMMARY_EVERY_MS: u64 = 60_000;

/// A field's value from the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Text(String),
    Number(serde_json::Number),
    Flag(bool),
    Null,
}

/// One record of the page, its shape already checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub level: Level,
    pub cat: String,
    pub msg: String,
    /// `page`, `worker`, `popup` or `viewer`.
    pub ctx: &'static str,
    pub call: Option<u64>,
    /// The page's time, ms since the epoch.
    pub page_ms: u64,
    pub fields: Vec<(String, Field)>,
    pub fatal: bool,
}

/// Records not written, by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dropped {
    /// Not of the schema's shape.
    pub shape: u64,
    /// Below the level in effect.
    pub level: u64,
    /// Over the rate of the whole companion.
    pub rate: u64,
    /// Free space below the floor.
    pub disk: u64,
}

impl Dropped {
    pub fn total(&self) -> u64 {
        self.shape + self.level + self.rate + self.disk
    }

    fn add(&mut self, other: Dropped) {
        self.shape += other.shape;
        self.level += other.level;
        self.rate += other.rate;
        self.disk += other.disk;
    }
}

/// Why a batch was not taken at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The person has not turned the records of the browser on.
    Off,
    /// No room in the rate: nothing written; send the batch again after this many ms.
    Rate { retry_after_ms: u64 },
}

/// What a batch came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub accepted: u32,
    /// Of this batch: of a wrong shape (as the caller counted them), below the level, over the rate.
    pub dropped: u32,
    /// The level in effect after it (`None`: off).
    pub level: Option<Level>,
    /// Set when records were dropped over the rate.
    pub retry_after_ms: Option<u64>,
}

/// `[browser] categories`: `category=level` pairs, comma-separated; the category as the page names them, the level
/// one of `[browser] level`'s (`None` for `off`).
pub fn categories(text: &str) -> Result<Vec<(String, Option<Level>)>, String> {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((cat, level)) = part.split_once('=') else {
            return Err(format!("`{part}`: expected category=level"));
        };
        let (cat, level) = (cat.trim(), level.trim());
        if !valid_category(cat) {
            return Err(format!(
                "`{cat}`: a category is up to four dotted words of a–z, 0–9 and _"
            ));
        }
        out.push((cat.to_owned(), browser_level(level)?));
    }
    Ok(out)
}

/// A level of `[browser] level`: `None` for `off`.
fn browser_level(text: &str) -> Result<Option<Level>, String> {
    match text {
        "off" => Ok(None),
        "debug" | "info" | "warn" | "error" => Ok(Level::parse(text)),
        other => Err(format!(
            "`{other}` is not a level of the browser ({})",
            crate::config::BROWSER_LEVELS.join(", ")
        )),
    }
}

/// A category as the page names them: `^[a-z][a-z0-9_]{0,23}(\.[a-z][a-z0-9_]{0,23}){0,3}$`.
pub fn valid_category(cat: &str) -> bool {
    let words: Vec<&str> = cat.split('.').collect();
    words.len() <= 4
        && words.iter().all(|w| {
            let b = w.as_bytes();
            (1..=24).contains(&b.len())
                && b[0].is_ascii_lowercase()
                && b.iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
        })
}

/// A field's name as the page names them: `^[a-z][a-zA-Z0-9]{0,31}$`.
pub fn valid_field_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter().all(u8::is_ascii_alphanumeric)
}

/// A visit: `^[A-Za-z0-9_-]{8,16}$`.
pub fn valid_visit(visit: &str) -> bool {
    (8..=16).contains(&visit.len())
        && visit
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// The stricter of two levels, `None` (off) the strictest.
fn stricter(a: Option<Level>, b: Option<Level>) -> Option<Level> {
    Some(a?.max(b?))
}

/// What `logging.toml` and the directives say of the browser's records.
#[derive(Debug, Clone, PartialEq)]
struct Setting {
    accept: bool,
    base: Option<Level>,
    categories: Vec<(String, Option<Level>)>,
    /// What a directive naming `browser` gives (`None`: no such directive).
    cap: Option<Named>,
    max_record: u64,
    per_minute: u64,
    max_bytes: u64,
    format: Format,
    time: Time,
}

impl Setting {
    fn new(config: &LogConfig, directives: &str) -> Self {
        let b = &config.browser;
        Self {
            accept: b.accept,
            base: browser_level(&b.level).unwrap_or(Some(Level::Warn)),
            categories: b
                .categories
                .as_deref()
                .and_then(|c| categories(c).ok())
                .unwrap_or_default(),
            cap: crate::directives::named_level(directives, BROWSER_TARGET),
            max_record: b.max_record,
            per_minute: b.records_per_minute.max(1),
            max_bytes: b.max_bytes,
            format: config.format,
            time: config.time,
        }
    }

    fn capped(&self, level: Option<Level>) -> Option<Level> {
        match self.cap {
            Some(Named::From(cap)) => stricter(level, Some(cap)),
            Some(Named::Off) => None,
            None => level,
        }
    }

    /// The level for a category: of the longest category of `[browser] categories` it is or lies under, else
    /// `[browser] level`; then the directive.
    fn threshold(&self, cat: &str) -> Option<Level> {
        let named = self
            .categories
            .iter()
            .filter(|(c, _)| {
                cat == c
                    || (cat.starts_with(c.as_str()) && cat.as_bytes().get(c.len()) == Some(&b'.'))
            })
            .max_by_key(|(c, _)| c.len())
            .map(|(_, level)| *level);
        self.capped(named.unwrap_or(self.base))
    }

    /// The most detail taken from any category (`None`: nothing at all).
    fn level(&self) -> Option<Level> {
        if !self.accept {
            return None;
        }
        std::iter::once(self.base)
            .chain(self.categories.iter().map(|(_, l)| *l))
            .filter_map(|l| self.capped(l))
            .min()
    }

    fn limits(&self) -> Limits {
        Limits {
            rotate_at: (self.max_bytes / (KEEP as u64 + 1)).max(crate::config::MIN_ROTATE_AT / 4),
            keep: KEEP,
            max_total: u64::MAX,
        }
    }
}

struct State {
    setting: Setting,
    /// The rate's bucket: tokens now, and when it was last filled.
    tokens: f64,
    filled_ms: Option<u64>,
    /// Dropped since the last summary, and since the start.
    pending: Dropped,
    total: Dropped,
    accepted: u64,
    summary_ms: Option<u64>,
}

impl State {
    #[allow(clippy::cast_precision_loss)]
    fn fill(&mut self, now_ms: u64) {
        let full = self.setting.per_minute as f64;
        self.tokens = match self.filled_ms {
            None => full,
            Some(last) => {
                (self.tokens + now_ms.saturating_sub(last) as f64 * full / 60_000.0).min(full)
            }
        };
        self.filled_ms = Some(now_ms);
    }

    /// The time until the bucket holds `want` tokens (at most a full bucket), in whole seconds.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn wait_for(&self, want: usize) -> u64 {
        let full = self.setting.per_minute as f64;
        let want = (want as f64).min(full).max(1.0);
        let ms = ((want - self.tokens).max(0.0) * 60_000.0 / full).ceil() as u64;
        ms.div_ceil(1000).max(1) * 1000
    }
}

/// The intake of the browser's records: one per process.
pub struct Intake {
    file: Rotating,
    cleaner: RwLock<Cleaner>,
    state: Mutex<State>,
}

impl Intake {
    /// Off until [`Self::apply`] says otherwise.
    pub fn new(dir: &Path, opener: Opener, home: Home) -> Self {
        let config = LogConfig::default();
        let setting = Setting::new(&config, &config.directives);
        Self {
            file: Rotating::new(dir.join(BROWSER_LOG), setting.limits(), opener),
            cleaner: RwLock::new(Cleaner::new(home, config.paths)),
            state: Mutex::new(State {
                setting,
                tokens: 0.0,
                filled_ms: None,
                pending: Dropped::default(),
                total: Dropped::default(),
                accepted: 0,
                summary_ms: None,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the setting of `logging.toml` and the directives in effect.
    pub fn apply(&self, config: &LogConfig, directives: &str) {
        let setting = Setting::new(config, directives);
        self.file.set_limits(setting.limits());
        self.cleaner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_paths(config.paths);
        let mut state = self.state();
        #[allow(clippy::cast_precision_loss)]
        let full = setting.per_minute as f64;
        state.tokens = state.tokens.min(full);
        state.setting = setting;
    }

    /// The added projects, `(root, id)`: a path in a field inside one is written `p_<id>:<relative>`.
    pub fn set_projects(&self, projects: Vec<(String, String)>) {
        self.cleaner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_projects(projects);
    }

    /// Whether the person turned the records of the browser on.
    pub fn accepting(&self) -> bool {
        self.state().setting.accept
    }

    /// The most detail taken now; `None` while off (or when every level is off).
    pub fn level(&self) -> Option<Level> {
        self.state().setting.level()
    }

    /// Records the caller dropped before the intake saw them (free space below the floor).
    pub fn count(&self, dropped: Dropped) {
        let mut state = self.state();
        state.pending.add(dropped);
        state.total.add(dropped);
    }

    /// What was dropped since the start, and how many records were written.
    pub fn totals(&self) -> (Dropped, u64) {
        let state = self.state();
        (state.total, state.accepted)
    }

    /// The path of `browser.log`.
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// Writes a batch that came on connection `conn`: `entries` (their shape checked), and `misshapen` records the
    /// caller dropped for their shape.
    pub fn write(
        &self,
        conn: u64,
        visit: &str,
        entries: Vec<Entry>,
        misshapen: u32,
        now_ms: u64,
    ) -> Result<Written, Refused> {
        let mut state = self.state();
        if !state.setting.accept {
            return Err(Refused::Off);
        }
        state.fill(now_ms);
        if state.tokens < 1.0 {
            return Err(Refused::Rate {
                retry_after_ms: state.wait_for(entries.len()),
            });
        }
        let mut dropped = Dropped {
            shape: u64::from(misshapen),
            ..Dropped::default()
        };
        let mut taken = Vec::new();
        for entry in entries {
            match state.setting.threshold(&entry.cat) {
                Some(min) if entry.level >= min => taken.push(entry),
                _ => dropped.level += 1,
            }
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let room = state.tokens.floor() as usize;
        let mut retry_after_ms = None;
        if taken.len() > room {
            let over = taken.split_off(room);
            dropped.rate = over.len() as u64;
            #[allow(clippy::cast_precision_loss)]
            {
                state.tokens -= room as f64;
            }
            retry_after_ms = Some(state.wait_for(over.len()));
        } else {
            #[allow(clippy::cast_precision_loss)]
            {
                state.tokens -= taken.len() as f64;
            }
        }
        state.pending.add(dropped);
        state.total.add(dropped);
        state.accepted += taken.len() as u64;
        let setting = state.setting.clone();
        drop(state);
        let cleaner = self.cleaner.read().unwrap_or_else(PoisonError::into_inner);
        let mut lines = String::new();
        for entry in &taken {
            lines.push_str(&line(&setting, &cleaner, conn, visit, entry));
            lines.push('\n');
        }
        drop(cleaner);
        if !lines.is_empty() {
            self.file.append(lines.as_bytes());
        }
        Ok(Written {
            accepted: u32::try_from(taken.len()).unwrap_or(u32::MAX),
            dropped: u32::try_from(dropped.total()).unwrap_or(u32::MAX),
            level: setting.level(),
            retry_after_ms,
        })
    }

    /// What was dropped since the last summary, once [`SUMMARY_EVERY_MS`] passed since it (and something was).
    pub fn tick(&self, now_ms: u64) -> Option<Dropped> {
        let mut state = self.state();
        if state.pending.total() == 0
            || state
                .summary_ms
                .is_some_and(|at| now_ms.saturating_sub(at) < SUMMARY_EVERY_MS)
        {
            return None;
        }
        state.summary_ms = Some(now_ms);
        Some(std::mem::take(&mut state.pending))
    }
}

/// The first `max` characters of `text`; whether it was cut.
fn cut_to(text: String, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((at, _)) => (text[..at].to_owned(), true),
        None => (text, false),
    }
}

/// A field's value, cleaned: a value whose name says secret is `***` whatever it is.
fn field_value(cleaner: &Cleaner, name: &str, value: &Field, cut: &mut bool) -> Value {
    if crate::clean::secret_name(name) && *value != Field::Null {
        return Value::Str(MASK.into());
    }
    match value {
        Field::Text(s) => {
            let (s, was) = cut_to(cleaner.clean_field(name, s), MAX_TEXT_CHARS);
            *cut |= was;
            Value::Str(s)
        }
        Field::Number(n) => n
            .as_u64()
            .map(Value::U64)
            .or_else(|| n.as_i64().map(Value::I64))
            .unwrap_or_else(|| Value::F64(n.as_f64().unwrap_or(0.0))),
        Field::Flag(b) => Value::Bool(*b),
        Field::Null => Value::Null,
    }
}

/// One record as its line in `browser.log` (without the line end).
fn line(setting: &Setting, cleaner: &Cleaner, conn: u64, visit: &str, entry: &Entry) -> String {
    let mut cut = false;
    let (mut msg, was) = cut_to(cleaner.clean_without_paths(&entry.msg), MAX_TEXT_CHARS);
    cut |= was;
    let mut fields: Vec<(String, Value)> = entry
        .fields
        .iter()
        .map(|(name, value)| (name.clone(), field_value(cleaner, name, value, &mut cut)))
        .collect();
    let max = usize::try_from(setting.max_record).unwrap_or(usize::MAX);
    loop {
        let record = record_of(setting, conn, visit, entry, &msg, &fields, cut);
        let text = record.line(setting.format);
        if text.len() <= max {
            return text;
        }
        if !cut {
            cut = true;
        } else if fields.pop().is_none() {
            if msg.is_empty() {
                return text;
            }
            let half = msg.chars().count() / 2;
            msg = cut_to(msg, half).0;
        }
    }
}

fn record_of(
    setting: &Setting,
    conn: u64,
    visit: &str,
    entry: &Entry,
    msg: &str,
    fields: &[(String, Value)],
    cut: bool,
) -> Record {
    let mut attrs = vec![
        ("src".to_owned(), Value::Str(BROWSER_TARGET.into())),
        ("cat".to_owned(), Value::Str(entry.cat.clone())),
        ("conn".to_owned(), Value::U64(conn)),
    ];
    if let Some(call) = entry.call {
        attrs.push(("call".into(), Value::U64(call)));
    }
    attrs.push(("visit".into(), Value::Str(visit.to_owned())));
    attrs.push(("ctx".into(), Value::Str(entry.ctx.to_owned())));
    if let Some(at) = record::at_ms(entry.page_ms, setting.time) {
        attrs.push(("pageTs".into(), Value::Str(at)));
    }
    if !fields.is_empty() {
        attrs.push(("fields".into(), Value::Object(fields.to_vec())));
    }
    if entry.fatal {
        attrs.push(("fatal".into(), Value::Bool(true)));
    }
    if cut {
        attrs.push(("cut".into(), Value::Bool(true)));
    }
    Record {
        ts: record::now(setting.time),
        level: entry.level,
        target: BROWSER_TARGET.into(),
        msg: msg.to_owned(),
        pid: std::process::id(),
        fields: attrs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Paths;
    use crate::writer::plain_opener;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("devtab-log-browser-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn on(change: impl FnOnce(&mut LogConfig)) -> LogConfig {
        let mut c = LogConfig::default();
        c.browser.accept = true;
        change(&mut c);
        c
    }

    fn entry(level: Level, cat: &str, msg: &str) -> Entry {
        Entry {
            level,
            cat: cat.into(),
            msg: msg.into(),
            ctx: "page",
            call: Some(42),
            page_ms: 1_796_145_327_402,
            fields: vec![
                ("attempt".into(), Field::Number(serde_json::Number::from(2))),
                ("code".into(), Field::Text("rate-limited".into())),
            ],
            fatal: false,
        }
    }

    fn records(intake: &Intake) -> Vec<serde_json::Value> {
        std::fs::read_to_string(intake.path())
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn the_shapes_the_page_may_name() {
        for good in [
            "projects",
            "projects.autosave",
            "a.b_2.c.d",
            "x23456789012345678901234",
        ] {
            assert!(valid_category(good), "{good}");
        }
        for bad in [
            "",
            "Projects",
            "a.b.c.d.e",
            "a..b",
            "a.",
            "1a",
            "a-b",
            "x234567890123456789012345",
        ] {
            assert!(!valid_category(bad), "{bad}");
        }
        assert!(valid_field_name("errorName") && valid_field_name("a"));
        for bad in ["", "Error", "error_name", "a-b", &"a".repeat(33)] {
            assert!(!valid_field_name(bad), "{bad}");
        }
        assert!(valid_visit("v8Kq2Lr0") && valid_visit("a-b_c-d_e-f_g-h_"));
        for bad in ["short", "v8Kq2Lr0v8Kq2Lr0x", "v8Kq2 Lr0", "v8Kq2/Lr0"] {
            assert!(!valid_visit(bad), "{bad}");
        }
    }

    #[test]
    fn a_record_is_written_with_the_connection_and_cleaned() {
        let dir = temp("write");
        let intake = Intake::new(
            &dir,
            plain_opener(),
            Home::from_spellings(&["/Volumes/D/anna"]),
        );
        intake.set_projects(vec![(
            "/Volumes/D/anna/work/app".into(),
            "p_abcdefgh23".into(),
        )]);
        let mut e = entry(
            Level::Warn,
            "projects.autosave",
            "save of /Volumes/D/anna/work/app/x.ts retried\n{\"level\":\"error\"}\u{202E}",
        );
        e.fields.push((
            "file".into(),
            Field::Text("/Volumes/D/anna/work/app/x.ts".into()),
        ));
        e.fields.push((
            "other".into(),
            Field::Text("/etc/hosts and ~/notes.md".into()),
        ));
        e.fields.push((
            "authToken".into(),
            Field::Number(serde_json::Number::from(7)),
        ));
        e.fields.push((
            "note".into(),
            Field::Text("key ghp_abcdefghijklmnopqrstuvwxyz0123".into()),
        ));
        assert_eq!(
            intake.write(7, "v8Kq2Lr0", vec![e.clone()], 0, 1_000),
            Err(Refused::Off)
        );
        intake.apply(&on(|_| {}), "warn,devtabd=info");
        let w = intake.write(7, "v8Kq2Lr0", vec![e], 0, 1_000).unwrap();
        assert_eq!((w.accepted, w.dropped, w.level), (1, 0, Some(Level::Warn)));
        let text = std::fs::read_to_string(intake.path()).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        let r = &records(&intake)[0];
        assert_eq!(r["target"], "browser");
        assert_eq!(r["src"], "browser");
        assert_eq!(r["level"], "warn");
        assert_eq!(r["conn"], 7);
        assert_eq!(r["call"], 42);
        assert_eq!(r["visit"], "v8Kq2Lr0");
        assert_eq!(r["ctx"], "page");
        assert_eq!(r["pageTs"], "2026-12-01T17:15:27.402Z");
        assert_eq!(
            r["msg"],
            "save of <path> retried\n{\"level\":\"error\"}\u{202E}"
        );
        assert!(text.contains("\\u202e"), "{text}");
        let f = &r["fields"];
        assert_eq!(f["attempt"], 2);
        assert_eq!(f["code"], "rate-limited");
        assert_eq!(f["file"], "p_abcdefgh23:x.ts");
        assert_eq!(f["other"], "<path> and <path>");
        assert_eq!(f["authToken"], "***");
        assert_eq!(f["note"], "key ***");
        assert!(r.get("cut").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_texts_and_long_records_are_cut_and_marked() {
        let dir = temp("cut");
        let intake = Intake::new(&dir, plain_opener(), Home::default());
        intake.apply(&on(|c| c.browser.max_record = 600), "warn");
        let mut long = entry(Level::Error, "projects", &"é".repeat(300));
        long.fields = (0..12)
            .map(|i| (format!("f{i}"), Field::Text("x".repeat(300))))
            .collect();
        intake.write(1, "v8Kq2Lr0", vec![long], 0, 1_000).unwrap();
        let text = std::fs::read_to_string(intake.path()).unwrap();
        let line = text.lines().next().unwrap();
        assert!(line.len() <= 600, "{}", line.len());
        let r: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(r["cut"], true);
        assert!(r["msg"].as_str().unwrap().chars().count() <= MAX_TEXT_CHARS);
        assert!(r["msg"].as_str().unwrap().chars().all(|c| c == 'é'));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_level_is_the_strictest_of_the_setting_and_a_directive_naming_the_browser() {
        let dir = temp("level");
        let intake = Intake::new(&dir, plain_opener(), Home::default());
        assert_eq!(intake.level(), None);
        intake.apply(
            &on(|c| c.browser.level = "debug".into()),
            "warn,devtabd=info",
        );
        assert_eq!(
            intake.level(),
            Some(Level::Debug),
            "the bare level is the companion's"
        );
        intake.apply(
            &on(|c| c.browser.level = "debug".into()),
            "warn,browser=error",
        );
        assert_eq!(intake.level(), Some(Level::Error));
        intake.apply(&on(|c| c.browser.level = "error".into()), "browser=debug");
        assert_eq!(
            intake.level(),
            Some(Level::Error),
            "a directive never loosens it"
        );
        intake.apply(&on(|_| {}), "browser=off");
        assert_eq!(intake.level(), None);
        intake.apply(
            &on(|c| c.browser.categories = Some("projects.autosave=debug,editor=off".into())),
            "warn",
        );
        assert_eq!(intake.level(), Some(Level::Debug));
        let batch = vec![
            entry(
                Level::Debug,
                "projects.autosave.retry",
                "taken: under the category",
            ),
            entry(Level::Debug, "projects", "dropped: below warn"),
            entry(Level::Error, "editor.keys", "dropped: the category is off"),
            entry(
                Level::Debug,
                "projects.autosaver",
                "dropped: another category",
            ),
            entry(Level::Warn, "tools", "taken"),
        ];
        let w = intake.write(1, "v8Kq2Lr0", batch, 0, 1_000).unwrap();
        assert_eq!((w.accepted, w.dropped), (2, 3));
        let msgs: Vec<String> = records(&intake)
            .iter()
            .map(|r| r["msg"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(msgs, ["taken: under the category", "taken"]);
        assert_eq!(intake.totals().0.level, 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_rate_is_for_the_whole_process_and_refuses_a_batch_without_room() {
        let dir = temp("rate");
        let intake = Intake::new(&dir, plain_opener(), Home::default());
        intake.apply(&on(|c| c.browser.records_per_minute = 60), "warn");
        let batch = |n: usize| {
            (0..n)
                .map(|_| entry(Level::Warn, "a", "m"))
                .collect::<Vec<_>>()
        };
        // 50 from one connection, then 10 of 20 from another: the bucket is shared.
        assert_eq!(
            intake
                .write(1, "v8Kq2Lr0", batch(50), 0, 0)
                .unwrap()
                .accepted,
            50
        );
        let w = intake.write(2, "v8Kq2Lr1", batch(20), 0, 0).unwrap();
        assert_eq!((w.accepted, w.dropped), (10, 10));
        assert_eq!(w.retry_after_ms, Some(10_000));
        assert_eq!(
            intake.write(3, "v8Kq2Lr2", batch(5), 0, 500),
            Err(Refused::Rate {
                retry_after_ms: 5_000
            })
        );
        // A second later: one record of room.
        let w = intake.write(3, "v8Kq2Lr2", batch(5), 0, 1_000).unwrap();
        assert_eq!((w.accepted, w.dropped), (1, 4));
        assert_eq!(records(&intake).len(), 61);
        let (dropped, accepted) = intake.totals();
        assert_eq!((dropped.rate, accepted), (14, 61));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_was_dropped_is_said_once_a_minute() {
        let dir = temp("summary");
        let intake = Intake::new(&dir, plain_opener(), Home::default());
        intake.apply(&on(|_| {}), "warn");
        assert_eq!(intake.tick(0), None);
        intake
            .write(1, "v8Kq2Lr0", vec![entry(Level::Debug, "a", "m")], 2, 0)
            .unwrap();
        intake.count(Dropped {
            disk: 4,
            ..Dropped::default()
        });
        let first = intake.tick(1_000).unwrap();
        assert_eq!(
            (first.shape, first.level, first.disk, first.total()),
            (2, 1, 4, 7)
        );
        intake
            .write(1, "v8Kq2Lr0", vec![entry(Level::Debug, "a", "m")], 0, 2_000)
            .unwrap();
        assert_eq!(intake.tick(30_000), None);
        assert_eq!(intake.tick(61_000).unwrap().total(), 1);
        assert_eq!(intake.tick(200_000), None);
        assert_eq!(intake.totals().0.total(), 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_browser_log_rotates_by_itself_and_never_removes_another_log() {
        let dir = temp("rotate");
        std::fs::write(dir.join("devtabd.log.1"), vec![b'o'; 100_000]).unwrap();
        let intake = Intake::new(&dir, plain_opener(), Home::default());
        let mut config = on(|c| {
            c.browser.max_bytes = 64 * 1024;
            c.browser.records_per_minute = 100_000;
            c.max_total = 64 * 1024;
            c.format = Format::Text;
        });
        config.paths = Paths::None;
        intake.apply(&config, "warn");
        for i in 0..2000 {
            let e = entry(Level::Warn, "a", &format!("record {i} {}", "x".repeat(100)));
            intake.write(1, "v8Kq2Lr0", vec![e], 0, i).unwrap();
        }
        let files = crate::writer::files(&dir);
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        assert!(names.contains(&"devtabd.log.1"), "{names:?}");
        let browser: u64 = files
            .iter()
            .filter(|f| f.0.starts_with(BROWSER_LOG))
            .map(|f| f.1)
            .sum();
        assert!(browser <= 64 * 1024 + 1024, "{browser} {names:?}");
        assert!(
            names.contains(&"browser.log.3") && !names.contains(&"browser.log.4"),
            "{names:?}"
        );
        let last = std::fs::read_to_string(dir.join(BROWSER_LOG)).unwrap();
        assert!(
            last.lines()
                .last()
                .unwrap()
                .contains(" WARN  browser: record 1999 "),
            "{last}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
