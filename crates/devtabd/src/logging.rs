//! The supervisor's debug log (the behaviour behind the seam `LogConfig`): one `tracing` subscriber for the whole
//! process — the supervisor's own records and the server's inside it — writing `logs/devtabd.log` as `logging.toml`
//! says (`devtab_log`). It reads the file before any thread starts; `DEVTAB_LOG` from the environment `devtabd` was
//! started with overrides its directives. The file is read again when `devtab log` asks (`AdminRequest::LogReload`)
//! and when it changes (looked at every few seconds, [`Logging::poll`]); a file that cannot be read keeps the
//! settings before it, and every problem is a line of the log, a problem of `companion.state` and a line of `devtab
//! doctor`. Nothing about logging ever stops the supervisor.

use devtab_companion_api::admin::LogShown;
use devtab_companion_api::layout::Layout;
use devtab_log::config::{self, LogConfig, Read};
use devtab_log::layer::Logger;
use devtab_log::redact::Home;
use devtab_log::writer::Opener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// How often the file is looked at for a change made by hand.
pub const POLL_EVERY: Duration = Duration::from_secs(5);

/// Opens a log file 0600 (`dirs::open_private_append`).
pub fn opener() -> Opener {
    Arc::new(|path: &Path| crate::dirs::open_private_append(path))
}

/// The time of the last change and the size of the file, to notice an edit.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((
        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        meta.len(),
    ))
}

struct State {
    config: LogConfig,
    /// Whether the setting comes from the file (else the defaults).
    from_file: bool,
    problems: Vec<String>,
    stamp: Stamp,
}

/// The process's logging.
pub struct Logging {
    logger: Logger,
    path: PathBuf,
    /// `DEVTAB_LOG`, when it was set.
    env: Option<String>,
    state: Mutex<State>,
}

/// Reads the file; a broken one keeps `previous`.
fn read(path: &Path, previous: &LogConfig) -> (LogConfig, bool, Vec<String>) {
    match config::read(path) {
        Read::Missing => (LogConfig::default(), false, Vec::new()),
        Read::Parsed(p) => (p.config, true, p.problems),
        Read::Broken(problem) => (previous.clone(), true, vec![problem]),
    }
}

impl Logging {
    /// Reads `logging.toml` and `DEVTAB_LOG`, installs the process's subscriber and the panic hook. Fails when the
    /// process has a subscriber already.
    pub fn start(layout: &Layout, echo: bool) -> Result<Arc<Self>, String> {
        let path = layout.root.join(devtab_log::CONFIG_FILE);
        let env = crate::env::inherited::var_os(devtab_log::ENV_VAR)
            .map(|v| v.to_string_lossy().into_owned())
            .filter(|v| !v.trim().is_empty());
        let stamp = stamp(&path);
        let (config, from_file, mut problems) = read(&path, &LogConfig::default());
        let directives = effective(&config, env.as_deref(), &mut problems);
        let logger = devtab_log::layer::install(
            &layout.logs(),
            opener(),
            Home::new(&layout.home),
            &config,
            &directives,
            echo,
        )?;
        install_panic_hook();
        for p in &problems {
            tracing::warn!("{p}");
        }
        Ok(Arc::new(Self {
            logger,
            path,
            env,
            state: Mutex::new(State {
                config,
                from_file,
                problems,
                stamp,
            }),
        }))
    }

    /// Reads the file again and takes what it says; the problems found (none: it was fine).
    pub fn reload(&self) -> Vec<String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.stamp = stamp(&self.path);
        let (config, from_file, mut problems) = read(&self.path, &state.config);
        let directives = effective(&config, self.env.as_deref(), &mut problems);
        if let Err(e) = self.logger.apply(&config, &directives) {
            problems.push(format!("logging.toml: {e}"));
        }
        let changed = state.config != config || state.problems != problems;
        state.config = config;
        state.from_file = from_file;
        state.problems.clone_from(&problems);
        drop(state);
        if changed {
            tracing::info!(directives = %directives, "logging.toml read again");
            for p in &problems {
                tracing::warn!("{p}");
            }
        }
        problems
    }

    /// Reads the file again when it changed since it was last read; true when it did.
    pub fn poll(&self) -> bool {
        let now = stamp(&self.path);
        let before = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stamp;
        if now == before {
            return false;
        }
        self.reload();
        true
    }

    /// The setting read last and the directives in effect (`DEVTAB_LOG` or the file's).
    pub fn setting(&self) -> (LogConfig, String) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ignored = Vec::new();
        let directives = effective(&state.config, self.env.as_deref(), &mut ignored);
        (state.config.clone(), directives)
    }

    /// The problems of the last reading.
    pub fn problems(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .problems
            .clone()
    }

    /// The added projects, `(root, id)`, for the paths of records.
    pub fn set_projects(&self, projects: Vec<(String, String)>) {
        self.logger.set_projects(projects);
    }

    /// What is in effect, for `devtab log status` and `devtab doctor`.
    pub fn shown(&self) -> LogShown {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let c = &state.config;
        let mut ignored = Vec::new();
        let directives = effective(c, self.env.as_deref(), &mut ignored);
        let source = if self.env.is_some() && ignored.is_empty() {
            devtab_log::ENV_VAR
        } else if state.from_file {
            devtab_log::CONFIG_FILE
        } else {
            "defaults"
        };
        LogShown {
            directives,
            source: source.into(),
            file_directives: c.directives.clone(),
            format: c.format.as_str().into(),
            time: c.time.as_str().into(),
            rotate_at: c.rotate_at,
            keep: c.keep,
            max_total: c.max_total,
            paths: c.paths.as_str().into(),
            browser_accept: c.browser.accept,
            browser_level: String::new(),
            browser_written: 0,
            browser_dropped: 0,
            problems: state.problems.clone(),
            failed_writes: self.logger.failed(),
        }
    }
}

/// The directives in effect: `DEVTAB_LOG` when it makes a filter, else the file's.
fn effective(config: &LogConfig, env: Option<&str>, problems: &mut Vec<String>) -> String {
    match env {
        Some(env) => match devtab_log::directives::check(env) {
            Ok(()) => env.to_owned(),
            Err(e) => {
                problems.push(format!("DEVTAB_LOG: {e}; logging.toml is used instead"));
                config.directives.clone()
            }
        },
        None => config.directives.clone(),
    }
}

/// A panic becomes a record (`error`, target `devtabd::panic`) before what a panic did before: the message on stderr,
/// and for the server's thread the failure the supervisor handles (`server`).
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        tracing::error!(target: "devtabd::panic", thread = %thread, location = %location, "panicked: {message}");
        previous(info);
    }));
}

/// Looks at `logging.toml` every [`POLL_EVERY`], tells the logs the projects and says what of the page's records was
/// dropped: on a thread of its own, for the life of the supervisor.
pub fn watch(sup: &Arc<crate::state::Supervisor>, logging: Arc<Logging>) {
    let weak = Arc::downgrade(sup);
    let _ = std::thread::Builder::new()
        .name("logging".into())
        .spawn(move || {
            loop {
                let Some(sup) = weak.upgrade() else {
                    return;
                };
                let projects = sup.project_roots();
                sup.browser_log.set_projects(projects.clone());
                logging.set_projects(projects);
                if logging.poll() {
                    sup.apply_logging();
                }
                crate::api::log::summarize(&sup);
                drop(sup);
                std::thread::sleep(POLL_EVERY);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtab_log_overrides_the_file_when_it_makes_a_filter() {
        let config = LogConfig::default();
        let mut problems = Vec::new();
        assert_eq!(effective(&config, None, &mut problems), config.directives);
        assert_eq!(effective(&config, Some("debug"), &mut problems), "debug");
        assert!(problems.is_empty());
        assert_eq!(
            effective(&config, Some("devtabd=loud"), &mut problems),
            config.directives
        );
        assert!(problems[0].starts_with("DEVTAB_LOG: "), "{problems:?}");
    }

    #[test]
    fn a_broken_file_keeps_the_settings_before_it() {
        let dir = std::env::temp_dir().join(format!("devtabd-logging-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(devtab_log::CONFIG_FILE);
        let before = LogConfig {
            directives: "debug".into(),
            ..LogConfig::default()
        };
        assert_eq!(
            read(&path, &before),
            (LogConfig::default(), false, Vec::new())
        );
        std::fs::write(&path, "[filter\n").unwrap();
        let (config, from_file, problems) = read(&path, &before);
        assert_eq!(config.directives, "debug");
        assert!(from_file);
        assert_eq!(problems.len(), 1);
        std::fs::write(&path, "[filter]\ndirectives = \"info\"\n").unwrap();
        assert_eq!(read(&path, &before).0.directives, "info");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
