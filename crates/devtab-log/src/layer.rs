//! The one `tracing` subscriber of a process: the filter (directives) inside `tracing_subscriber::reload`, so that it
//! changes while the process runs, then a layer that makes each event a [`Record`], cleans it and appends it to the
//! log — and, for a process run in a terminal, prints it as text on stderr too. The format, the time, the sizes and
//! the paths policy change with [`Logger::apply`] as well. Records of the `log` crate come in too (`tracing-log`).

use crate::clean::Cleaner;
use crate::config::{Format, LogConfig, Time};
use crate::directives;
use crate::record::{self, Level, Record, Value};
use crate::redact::Home;
use crate::writer::{Limits, Opener, Rotating};
use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_log::NormalizeEvent as _;
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer, Registry, reload};

/// What [`Logger::apply`] changes besides the filter.
#[derive(Debug, Clone, Copy)]
struct Output {
    format: Format,
    time: Time,
}

struct Shared {
    output: RwLock<Output>,
    cleaner: RwLock<Cleaner>,
    file: Rotating,
    echo: bool,
}

/// Writes each event as a record.
pub struct FileLayer {
    shared: Arc<Shared>,
}

/// The handle of a process's logging: change its setting, tell it the projects.
pub struct Logger {
    filter: reload::Handle<EnvFilter, Registry>,
    shared: Arc<Shared>,
}

/// Builds the subscriber and its handle without installing it (tests use it with `with_default`).
pub fn build(
    dir: &Path,
    opener: Opener,
    home: Home,
    config: &LogConfig,
    directives: &str,
    echo: bool,
) -> Result<(impl Subscriber + Send + Sync + 'static, Logger), String> {
    let (filter, handle) = reload::Layer::new(directives::filter(directives)?);
    let shared = Arc::new(Shared {
        output: RwLock::new(Output {
            format: config.format,
            time: config.time,
        }),
        cleaner: RwLock::new(Cleaner::new(home, config.paths)),
        file: Rotating::new(dir.join(crate::DEVTABD_LOG), limits(config), opener),
        echo,
    });
    let subscriber = Registry::default().with(filter).with(FileLayer {
        shared: shared.clone(),
    });
    Ok((
        subscriber,
        Logger {
            filter: handle,
            shared,
        },
    ))
}

/// Builds the subscriber and makes it the process's (once per process: a second call fails, as does a process that
/// has one already).
pub fn install(
    dir: &Path,
    opener: Opener,
    home: Home,
    config: &LogConfig,
    directives: &str,
    echo: bool,
) -> Result<Logger, String> {
    let (subscriber, logger) = build(dir, opener, home, config, directives, echo)?;
    subscriber
        .try_init()
        .map_err(|e| format!("the process has a log subscriber already: {e}"))?;
    Ok(logger)
}

fn limits(config: &LogConfig) -> Limits {
    Limits {
        rotate_at: config.rotate_at,
        keep: config.keep,
        max_total: config.max_total,
    }
}

impl Logger {
    /// Takes a new setting at once: the filter, the format, the time, the sizes, the paths policy. Fails, and changes
    /// nothing, when the directives do not make a filter.
    pub fn apply(&self, config: &LogConfig, directives: &str) -> Result<(), String> {
        let filter = directives::filter(directives)?;
        self.filter
            .reload(filter)
            .map_err(|e| format!("the filter could not be changed: {e}"))?;
        *self
            .shared
            .output
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Output {
            format: config.format,
            time: config.time,
        };
        self.shared.file.set_limits(limits(config));
        self.shared
            .cleaner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_paths(config.paths);
        Ok(())
    }

    /// The added projects, `(root, id)`: a path inside one is written `p_<id>:<relative>`.
    pub fn set_projects(&self, projects: Vec<(String, String)>) {
        self.shared
            .cleaner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_projects(projects);
    }

    /// How many records could not be written since the start.
    pub fn failed(&self) -> u64 {
        self.shared.file.failed()
    }
}

/// Collects an event's message and fields.
struct Collect<'c> {
    cleaner: &'c Cleaner,
    msg: String,
    fields: Vec<(String, Value)>,
}

impl Collect<'_> {
    fn string(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.msg = self.cleaner.clean(value),
            name if name.starts_with("log.") => {}
            name => self.fields.push((
                name.to_owned(),
                Value::Str(self.cleaner.clean_field(name, value)),
            )),
        }
    }

    fn secret(&mut self, field: &Field) -> bool {
        if crate::clean::secret_name(field.name()) {
            self.fields.push((
                field.name().to_owned(),
                Value::Str(crate::redact::MASK.into()),
            ));
            true
        } else {
            false
        }
    }
}

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.string(field, value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.string(field, &format!("{value:?}"));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.string(field, &value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if !self.secret(field) {
            self.fields
                .push((field.name().to_owned(), Value::I64(value)));
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if !self.secret(field) {
            self.fields
                .push((field.name().to_owned(), Value::U64(value)));
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if !self.secret(field) {
            self.fields
                .push((field.name().to_owned(), Value::F64(value)));
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if !self.secret(field) {
            self.fields
                .push((field.name().to_owned(), Value::Bool(value)));
        }
    }
}

impl<S: Subscriber> Layer<S> for FileLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let normalized = event.normalized_metadata();
        let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let cleaner = self
            .shared
            .cleaner
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut collect = Collect {
            cleaner: &cleaner,
            msg: String::new(),
            fields: Vec::new(),
        };
        event.record(&mut collect);
        let output = *self
            .shared
            .output
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let record = Record {
            ts: record::now(output.time),
            level: Level::from_tracing(*meta.level()),
            target: meta.target().to_owned(),
            msg: collect.msg,
            pid: std::process::id(),
            fields: collect.fields,
        };
        drop(cleaner);
        let mut line = record.line(output.format);
        line.push('\n');
        self.shared.file.append(line.as_bytes());
        if self.shared.echo {
            let text = if output.format == Format::Text {
                line
            } else {
                record.text() + "\n"
            };
            let _ = std::io::stderr().lock().write_all(text.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Paths;
    use crate::writer::plain_opener;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("devtab-log-layer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn lines(dir: &Path) -> Vec<serde_json::Value> {
        std::fs::read_to_string(dir.join(crate::DEVTABD_LOG))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn events_become_clean_records_and_the_setting_changes_while_running() {
        let dir = temp("records");
        let config = LogConfig::default();
        let (subscriber, logger) = build(
            &dir,
            plain_opener(),
            Home::from_spellings(&["/Volumes/D/anna"]),
            &config,
            &config.directives,
            false,
        )
        .unwrap();
        logger.set_projects(vec![(
            "/Volumes/D/anna/work/app".into(),
            "p_abcdefgh23".into(),
        )]);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "devtabd::api", conn = 7u64, call = 42u64, method = "file.save", "call finished");
            tracing::debug!(target: "devtabd::api", "not at the default level");
            tracing::warn!(target: "ide_lsp", "workspace root /Volumes/D/anna/work/app/x is gone, token ghp_abcdefghijklmnopqrstuvwxyz0123");
            tracing::info!(target: "ide_host", "a server's info: not at the default level");
            tracing::warn!(target: "devtabd::git", github_token = "abc", attempt = 2, "push failed");
            let mut changed = config.clone();
            changed.paths = Paths::None;
            logger.apply(&changed, "warn,devtabd=debug").unwrap();
            tracing::debug!(target: "devtabd::api", "now at debug");
            tracing::warn!(target: "ide_lsp", "root /Volumes/D/anna/work/app/x");
            assert!(logger.apply(&changed, "devtabd=loud").is_err());
            tracing::debug!(target: "devtabd::api", "a bad setting changed nothing");
            changed.format = Format::Text;
            logger.apply(&changed, "warn").unwrap();
            tracing::warn!(target: "devtabd", "as text");
        });
        let text = std::fs::read_to_string(dir.join(crate::DEVTABD_LOG)).unwrap();
        let mut all: Vec<&str> = text.lines().collect();
        let last = all.pop().unwrap();
        assert!(last.ends_with(" WARN  devtabd as text"), "{last}");
        let records: Vec<serde_json::Value> = all
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let msgs: Vec<&str> = records.iter().map(|r| r["msg"].as_str().unwrap()).collect();
        assert_eq!(
            msgs,
            [
                "call finished",
                "workspace root p_abcdefgh23:x is gone, token ***",
                "push failed",
                "now at debug",
                "root <path>",
                "a bad setting changed nothing",
            ]
        );
        assert_eq!(records[0]["conn"], 7);
        assert_eq!(records[0]["call"], 42);
        assert_eq!(records[0]["level"], "info");
        assert_eq!(records[0]["target"], "devtabd::api");
        assert_eq!(records[0]["pid"], std::process::id());
        assert_eq!(records[2]["github_token"], "***");
        assert_eq!(records[2]["attempt"], 2);
        assert_eq!(logger.failed(), 0);
        let unused = temp("unused");
        assert!(lines(&unused).is_empty());
        std::fs::remove_dir_all(&unused).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn records_of_the_log_crate_keep_their_target() {
        let dir = temp("log-crate");
        let config = LogConfig::default();
        let (subscriber, _logger) = build(
            &dir,
            plain_opener(),
            Home::default(),
            &config,
            "warn",
            false,
        )
        .unwrap();
        tracing::subscriber::with_default(subscriber, || {
            let record = tracing_log::log::Record::builder()
                .args(format_args!("from log"))
                .level(tracing_log::log::Level::Warn)
                .target("some_library::part")
                .build();
            tracing_log::format_trace(&record).unwrap();
        });
        let records = lines(&dir);
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0]["target"], "some_library::part");
        assert_eq!(records[0]["msg"], "from log");
        assert!(records[0].get("log.target").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
