//! The `OpenIDEA` server inside the companion (D51): upstream's `ide-host`, built from its source at the commit the
//! workspace's `Cargo.toml` names (`rev`), started by the companion's own code instead of upstream's
//! `openidea-server` program, and spoken to over an in-memory channel instead of stdin and stdout.
//!
//! [`serve`] is upstream's `run` (`crates/ide-host/src/bin/server.rs` of that commit) with the reader and the writer as
//! parameters. What only a process of its own does is left out: no login shell is read
//! (`inherit_login_shell_env`), the process's `PATH` is not extended (`extend_process_path`), nothing is trusted from
//! `OPENIDEA_TRUSTED_ROOT`, the process is never ended (`process::exit`), and a project's `devcontainer.json` is never
//! applied (`project_environment: false`). The server's environment is the process's: `devtabd` sets it once, before
//! any thread starts, to what a separate server process got before (`devtab_server_client::setup::ServerEnv`).
//!
//! The library keeps state for the whole process (counters, caches, its own runtimes), so a server is started once per
//! process: [`start`] in `devtabd`, and the helper `devtab-server-stdio` (one process per server) in the tests.

#![forbid(unsafe_code)]

use ide_host::plugins::remote::{RemotePluginLanguages, SYNC_COMMAND};
use ide_host::plugins::remote_host::RemotePlugins;
use ide_host::rpc::{self, Dispatcher};
use ide_host::{Host, HostConfig};
use ide_language::LanguageRegistry;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use tokio_util::io::SyncIoBridge;

/// The protocol version the server speaks.
pub const PROTOCOL: u32 = rpc::PROTOCOL_VERSION;

/// The server's version, as its `initialize` reports it.
pub fn version() -> String {
    rpc::server_info().version
}

/// How long the server may take to stop its language servers after its input closed (upstream's limit).
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

/// The settings upstream's `main` makes for the whole process before its runtime starts, but for `PATH`: where the
/// debug adapters' tools and the managed JDKs live, inside the server's state folder. Both may be set again.
pub fn set_globals(server_home: &Path) {
    let data_dir = server_home.join("data");
    ide_dap::adapter::set_tools_root(ide_tools::tools_dir(&data_dir));
    ide_sdk::java::add_jdk_root(&ide_tools::jdk::jdks_dir(&data_dir));
}

/// Serves one client over `reader` and `writer` until the reader ends, then stops what was started for it. The
/// state folder `server_home` holds `config/` and `data/`. Returns the exit code upstream's program would have.
pub async fn serve<R, W>(server_home: PathBuf, reader: R, writer: W) -> i32
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (config_dir, data_dir) = (server_home.join("config"), server_home.join("data"));
    for dir in [&config_dir, &data_dir] {
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::error!("cannot create {}: {e}", dir.display());
            return 1;
        }
    }
    let languages = match LanguageRegistry::load(Some(&config_dir.join("languages"))) {
        Ok(l) => Arc::new(l),
        Err(e) => {
            tracing::error!("language definitions: {e}");
            return 1;
        }
    };
    let plugin_languages = RemotePluginLanguages::new(Some(&data_dir));
    languages.attach_plugins(plugin_languages.store().clone());
    let peer = Arc::new(OnceLock::new());
    let sink_peer = peer.clone();
    let plugins_data = data_dir.clone();
    let host = Arc::new(Host::new(HostConfig {
        config_dir,
        local_data_dir: data_dir.clone(),
        data_dir,
        languages,
        syntax: Arc::default(),
        sink_for: Box::new(move |window| {
            rpc::event_sink(sink_peer.clone(), Some(window.to_owned()))
        }),
        owner: |w| w,
        runtime: tokio::runtime::Handle::current(),
        project_environment: false,
    }));
    let plugins = match RemotePlugins::start(&plugins_data, &host, peer.clone()) {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!("plugins are unavailable: {e}");
            None
        }
    };
    tracing::info!("openidea-server {} ready", version());
    let mut dispatcher = Dispatcher::standard();
    if let Some(plugins) = &plugins {
        plugins.register(&mut dispatcher);
    }
    dispatcher.add(SYNC_COMMAND, move |c| {
        let remote = plugin_languages.clone();
        async move {
            let report = remote.sync(c.arg("languages")?);
            c.host.plugin_languages_changed();
            Ok(report)
        }
    });
    rpc::serve(host.clone(), dispatcher, peer, reader, writer).await;
    if let Some(plugins) = &plugins {
        plugins.host().shutdown();
    }
    if tokio::time::timeout(SHUTDOWN_LIMIT, host.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("language servers did not shut down in time");
    }
    0
}

/// Sends the server's warnings to `log` (`OPENIDEA_LOG` chooses the level, as for upstream's program). For the whole
/// process; a second call changes nothing. The helper of the tests (`devtab-server-stdio`) uses it; `devtabd` does
/// not: its own subscriber (`devtabd::logging`) takes the server's records with its own.
pub fn log_to(log: impl for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static) {
    let _ = tracing_subscriber::fmt()
        .with_writer(log)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("OPENIDEA_LOG")
                .unwrap_or_else(|_| "warn".into()),
        )
        .try_init();
}

/// How the server's thread ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// [`serve`] returned this code (its input closed, or its state folder could not be made).
    Returned(i32),
    /// Code of the server panicked on its thread: the panic's message.
    Panicked(String),
}

/// The companion's end of the channel: what the server writes, and its input.
pub struct Channel {
    pub reader: SyncIoBridge<ReadHalf<DuplexStream>>,
    pub writer: Input,
}

/// The server's input. Dropping it ends the input, as closing a child's stdin does (the halves of a duplex stream
/// keep it open otherwise).
pub struct Input(SyncIoBridge<WriteHalf<DuplexStream>>);

impl Write for Input {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

/// The largest amount in flight on the channel in either direction.
const CHANNEL_BYTES: usize = 1 << 20;

/// Starts the server on a thread of its own (`openidea-server`) with its own runtime, and returns the companion's end
/// of the channel. `on_end` runs once on that thread when the server ended: [`serve`] returned, or code of the server
/// panicked there. Call it once per process.
pub fn start(
    server_home: PathBuf,
    on_end: Box<dyn FnOnce(Ended) + Send>,
) -> std::io::Result<Channel> {
    start_inner(server_home, None, on_end)
}

/// [`start`], and the server's thread panics when `asked` gets a message (never, when its sender is dropped) — for
/// the tests of what the companion does then.
#[doc(hidden)]
pub fn start_panicking_when(
    server_home: PathBuf,
    asked: std::sync::mpsc::Receiver<()>,
    on_end: Box<dyn FnOnce(Ended) + Send>,
) -> std::io::Result<Channel> {
    start_inner(server_home, Some(asked), on_end)
}

fn start_inner(
    server_home: PathBuf,
    panic_when: Option<std::sync::mpsc::Receiver<()>>,
    on_end: Box<dyn FnOnce(Ended) + Send>,
) -> std::io::Result<Channel> {
    set_globals(&server_home);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("openidea-server-worker")
        .build()?;
    let handle = runtime.handle().clone();
    let (ours, theirs) = tokio::io::duplex(CHANNEL_BYTES);
    let (our_reader, our_writer) = tokio::io::split(ours);
    std::thread::Builder::new()
        .name("openidea-server".into())
        .spawn(move || {
            let (reader, writer) = tokio::io::split(theirs);
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                runtime.block_on(async move {
                    let served = serve(server_home, reader, writer);
                    match panic_when {
                        None => served.await,
                        Some(asked) => {
                            let asked = async move {
                                if !matches!(
                                    tokio::task::spawn_blocking(move || asked.recv()).await,
                                    Ok(Ok(()))
                                ) {
                                    std::future::pending::<()>().await;
                                }
                            };
                            tokio::select! {
                                code = served => code,
                                () = asked => {
                                    panic!("a panic of the server's thread asked for by a test")
                                }
                            }
                        }
                    }
                })
            }));
            // Blocking work a command left behind is not waited for: the process goes on without it.
            runtime.shutdown_timeout(Duration::from_secs(1));
            on_end(match outcome {
                Ok(code) => Ended::Returned(code),
                Err(panic) => Ended::Panicked(panic_message(panic.as_ref())),
            });
        })?;
    Ok(Channel {
        reader: SyncIoBridge::new_with_handle(our_reader, handle.clone()),
        writer: Input(SyncIoBridge::new_with_handle(our_writer, handle)),
    })
}

/// The text of a panic's payload.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}

#[cfg(test)]
mod tests {
    use devtab_server_client::pin;

    /// The pin the handshake checks names the server that is built here, and the commit of `Cargo.toml` and
    /// `Cargo.lock`: raising one without the others fails.
    #[test]
    fn the_pin_names_the_server_that_is_built() {
        assert_eq!(super::version(), pin::SERVER_VERSION);
        assert_eq!(super::PROTOCOL, pin::SERVER_PROTOCOL);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        for name in [
            "ide-host",
            "ide-language",
            "ide-tools",
            "ide-dap",
            "ide-sdk",
        ] {
            let line = format!(
                "{name} = {{ git = \"{}\", rev = \"{}\" }}",
                pin::UPSTREAM_REPOSITORY,
                pin::UPSTREAM_COMMIT
            );
            assert!(manifest.contains(&line), "Cargo.toml lacks: {line}");
        }
        let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
        let source = format!(
            "source = \"git+{}?rev={c}#{c}\"",
            pin::UPSTREAM_REPOSITORY,
            c = pin::UPSTREAM_COMMIT
        );
        let sources: Vec<&str> = lock
            .lines()
            .filter(|l| l.contains(pin::UPSTREAM_REPOSITORY))
            .collect();
        assert!(
            !sources.is_empty() && sources.iter().all(|l| *l == source),
            "{sources:?}"
        );
    }
}
