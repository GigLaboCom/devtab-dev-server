//! `devtab-probe`: see `docs/probe.md`.

#![forbid(unsafe_code)]

use clap::{Parser, Subcommand};
use devtab_companion_api::envelope::ServerFrame;
use devtab_probe::ask::{Ask, FromFile, Nobody, Terminal};
use devtab_probe::contract::Contract;
use devtab_probe::port::{CallOpts, Hello, Port, Received};
use devtab_probe::scenario::RunOpts;
use devtab_probe::target::{self, Bins, InstalledOpts, IsolatedOpts, Target};
use devtab_probe::{runner, scenarios, shell};
use serde_json::{Value, json};
use std::io::IsTerminal as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

/// A development tool: talks to the DevTab.Dev companion through its relay exactly as the extension's page does,
/// and runs scenarios of probes with a report. Not part of a release.
///
/// By default it sets up an isolated companion in a temporary home folder of its own (its own devtabd, a host
/// manifest for a test extension, throwaway projects) and removes it afterwards: nothing reaches the real system.
/// With --installed it talks to the companion installed on this machine — for the owner only, on their machine or
/// in a virtual machine with a clean user.
#[allow(clippy::struct_excessive_bools)] // command-line flags
#[derive(Debug, Parser)]
#[command(name = "devtab-probe", version, max_term_width = 110)]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// Talk to the installed companion (its manifest's relay, the extension it allows); configures nothing itself
    #[arg(long, global = true)]
    installed: bool,
    /// The relay to start (default: the one the host manifest names)
    #[arg(long, global = true, value_name = "PATH")]
    relay: Option<PathBuf>,
    /// The extension's origin the relay is started with (default: the allowed one)
    #[arg(long, global = true, value_name = "ORIGIN")]
    origin: Option<String>,
    /// Where the report goes (`.md`; a `.json` with the same data beside it)
    #[arg(long, global = true, value_name = "FILE.md")]
    report: Option<PathBuf>,
    /// Answers for the scenarios that ask a person, from a TOML file (`[answers]` "<scenario>/<question>" = "yes: note")
    #[arg(long, global = true, value_name = "FILE")]
    yes_no_from: Option<PathBuf>,
    /// Do not ask before a scenario that changes something (--installed)
    #[arg(long, global = true)]
    yes: bool,
    /// The folder of the companion's programs (default: this tool's folder)
    #[arg(long, global = true, value_name = "DIR")]
    bin_dir: Option<PathBuf>,
    /// The pinned openidea-server for the isolated companion (default: `DEVTAB_TEST_SERVER` or `.state/test-server`)
    #[arg(long, global = true, value_name = "PATH")]
    server: Option<PathBuf>,
    /// Run the isolated companion without the pinned server (what needs it is skipped)
    #[arg(long, global = true, conflicts_with = "server")]
    no_server: bool,
    /// Where the isolated run's folder (or, with --installed, the throwaway folder) is made
    #[arg(long, global = true, value_name = "DIR")]
    work_dir: Option<PathBuf>,
    /// Keep the isolated run's folder afterwards (its journal, the companion's logs)
    #[arg(long, global = true)]
    keep: bool,
    /// More scenario files (`*.toml`) besides those that come with the tool
    #[arg(long, global = true, value_name = "DIR")]
    scenarios: Vec<PathBuf>,
    /// The contract to check answers against (default: the repository's contract/companion-api-v1)
    #[arg(long, global = true, value_name = "DIR")]
    contract: Option<PathBuf>,
    /// A throwaway remote repository for the push scenarios (never one that matters)
    #[arg(long, global = true, value_name = "URL")]
    remote: Option<String>,
    /// Let scenarios install packages from the public registries into throwaway projects (husky, lint-staged)
    #[arg(long, global = true)]
    network: bool,
    /// The default time to wait for an answer, in seconds
    #[arg(long, global = true, value_name = "S", default_value_t = 30)]
    timeout: u64,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// The handshake and `welcome` (versions, limits, methods), then `companion.state`
    Hello,
    /// One call; prints every frame of the answer in order, `stream` and `event` frames included
    Call {
        /// The method, as in docs/api.md
        method: String,
        /// Its params as JSON (default `{}`)
        params: Option<String>,
        /// Send `cancel` after this many frames of the answer (0: right after the call)
        #[arg(long, value_name = "N")]
        cancel_after: Option<usize>,
    },
    /// A console: a line is "method {json}"; frames are printed as they come
    Shell,
    /// The scenarios: id, probe, what it checks, how it runs, what it needs
    List {
        /// As JSON
        #[arg(long)]
        json: bool,
    },
    /// Runs scenarios (by id, by probe such as Д4, by tag:<tag>) and writes the report
    Run {
        names: Vec<String>,
        /// Every scenario
        #[arg(long)]
        all: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match real_main(&cli) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("devtab-probe: {message}");
            ExitCode::from(2)
        }
    }
}

fn real_main(cli: &Cli) -> Result<ExitCode, String> {
    match &cli.command {
        Command::List { json } => {
            let registry = scenarios::registry(&cli.scenarios)?;
            scenarios::print_list(&registry, *json);
            Ok(ExitCode::SUCCESS)
        }
        Command::Hello => {
            let target = open_target(cli)?;
            let result = hello(cli, &target);
            finish(target);
            result
        }
        Command::Call {
            method,
            params,
            cancel_after,
        } => {
            let params: Value = match params {
                Some(p) => {
                    serde_json::from_str(p).map_err(|e| format!("the params are not JSON: {e}"))?
                }
                None => json!({}),
            };
            let target = open_target(cli)?;
            let result = call(cli, &target, method, params, *cancel_after);
            finish(target);
            result
        }
        Command::Shell => {
            let target = open_target(cli)?;
            let result = shell::run(&target, Duration::from_secs(cli.timeout));
            finish(target);
            result.map(|()| ExitCode::SUCCESS)
        }
        Command::Run { names, all } => run(cli, names, *all),
    }
}

fn open_target(cli: &Cli) -> Result<Target, String> {
    let mut target = if cli.installed {
        Target::installed(&InstalledOpts {
            relay: cli.relay.clone(),
            origin: cli.origin.clone(),
            work_parent: cli.work_dir.clone(),
        })?
    } else {
        let server = if cli.no_server {
            None
        } else {
            cli.server.clone().or_else(target::default_server)
        };
        if let Some(s) = server.as_ref().filter(|s| !s.is_file()) {
            return Err(format!("the server {} is not a file", s.display()));
        }
        println!(
            "devtab-probe: starting an isolated companion{}…",
            if server.is_some() {
                ""
            } else {
                " without the pinned server"
            }
        );
        let mut t = Target::isolated(
            Bins::in_dir(cli.bin_dir.as_deref()),
            &IsolatedOpts {
                base: cli.work_dir.clone().unwrap_or_else(target::default_base),
                server,
                keep: cli.keep,
            },
        )?;
        if let Some(o) = &cli.origin {
            t.origin.clone_from(o);
        }
        if let Some(r) = &cli.relay {
            t.relay.clone_from(r);
        }
        t
    };
    if cli.installed {
        println!(
            "devtab-probe: the installed companion, relay {}, as {}; throwaway folder {}",
            target.relay.display(),
            target.origin,
            target.work.display()
        );
        target.has_server = true;
    }
    Ok(target)
}

fn finish(target: Target) {
    for note in target.finish() {
        println!("devtab-probe: {note}");
    }
}

fn print_frame(r: &Received) {
    let text = serde_json::to_string(&r.frame).unwrap_or_default();
    let chunks = if r.chunks > 0 {
        format!(" ({} chunks)", r.chunks)
    } else {
        String::new()
    };
    let head: String = text.chars().take(4000).collect();
    let more = if text.chars().count() > 4000 {
        "…"
    } else {
        ""
    };
    println!("← +{} ms, {} B{chunks}: {head}{more}", r.at_ms, r.bytes);
}

fn greet(cli: &Cli, port: &mut Port) -> Result<devtab_companion_api::envelope::Welcome, String> {
    match port.hello(
        "probe",
        &[devtab_companion_api::API_VERSION],
        None,
        Duration::from_secs(cli.timeout),
    ) {
        Hello::Welcome(w) => Ok(*w),
        Hello::Error(e) => Err(format!(
            "hello refused: {} — {}",
            e.code.as_str(),
            e.message
        )),
        Hello::Timeout => Err("no answer to hello".to_owned()),
        Hello::Closed => Err("the port closed before welcome".to_owned()),
        Hello::Other(f) => Err(format!("not welcome: {f}")),
    }
}

fn hello(cli: &Cli, target: &Target) -> Result<ExitCode, String> {
    let mut port = target
        .open_port()
        .map_err(|e| format!("cannot start the relay: {e}"))?;
    let w = greet(cli, &mut port)?;
    println!("{}", serde_json::to_string_pretty(&w).unwrap_or_default());
    let ex = port.call("companion.state", json!({}), CallOpts::default());
    println!("companion.state: {}", ex.summary());
    if let Some(v) = ex.result().or(ex.error().map(|_| &Value::Null)) {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    }
    port.close();
    Ok(ExitCode::SUCCESS)
}

fn call(
    cli: &Cli,
    target: &Target,
    method: &str,
    params: Value,
    cancel_after: Option<usize>,
) -> Result<ExitCode, String> {
    let mut port = target
        .open_port()
        .map_err(|e| format!("cannot start the relay: {e}"))?;
    greet(cli, &mut port)?;
    println!("→ call {method} {params}");
    let ex = port.call(
        method,
        params,
        CallOpts {
            timeout: Duration::from_secs(cli.timeout),
            cancel_after,
        },
    );
    let mut frames: Vec<&Received> = ex
        .streams
        .iter()
        .chain(ex.events.iter())
        .chain(ex.last.iter())
        .collect();
    frames.sort_by_key(|r| r.at_ms);
    for r in frames {
        print_frame(r);
    }
    println!("= {} in {} ms", ex.summary(), ex.elapsed.as_millis());
    if let Ok(contract) =
        Contract::load(&cli.contract.clone().unwrap_or_else(Contract::default_dir))
        && let Some(v) = ex.result()
        && let Some(diffs) = contract.check_result(method, v)
    {
        if diffs.is_empty() {
            println!("= the result matches the contract");
        } else {
            println!("= CONTRACT: {}", diffs.join("; "));
        }
    }
    port.close();
    Ok(
        if matches!(
            ex.last.as_ref().map(|r| &r.frame),
            Some(ServerFrame::Result { .. })
        ) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        },
    )
}

fn run(cli: &Cli, names: &[String], all: bool) -> Result<ExitCode, String> {
    let registry = scenarios::registry(&cli.scenarios)?;
    let selected = registry.select(names, all)?;
    let contract = Contract::load(&cli.contract.clone().unwrap_or_else(Contract::default_dir))
        .map_err(|e| eprintln!("devtab-probe: {e}; answers are not checked against the contract"))
        .ok();
    let mut asker: Box<dyn Ask> = match &cli.yes_no_from {
        Some(file) => Box::new(FromFile::load(file)?),
        None if std::io::stdin().is_terminal() => Box::new(Terminal),
        None => Box::new(Nobody),
    };
    let opts = RunOpts {
        yes: cli.yes,
        remote: cli.remote.clone(),
        timeout: Some(Duration::from_secs(cli.timeout)),
        network: cli.network,
    };
    let target = open_target(cli)?;
    let mut report = runner::run(
        &target,
        contract.as_ref(),
        &opts,
        asker.as_mut(),
        &selected,
        scenarios::outside(),
    );
    report.notes.extend(target.finish());
    let path = cli.report.clone().unwrap_or_else(|| {
        cli.work_dir
            .clone()
            .unwrap_or_else(target::default_base)
            .join(format!("report-{}.md", report.started))
    });
    let (md, json_path) = report.write(&path)?;
    println!(
        "\ndevtab-probe: {} passed, {} failed, {} skipped; report {} and {}",
        report.count(devtab_probe::report::Verdict::Passed),
        report.count(devtab_probe::report::Verdict::Failed),
        report.count(devtab_probe::report::Verdict::Skipped),
        md.display(),
        json_path.display()
    );
    Ok(if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
