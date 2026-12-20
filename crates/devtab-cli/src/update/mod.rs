//! `devtab update …`: the person's commands of the companion's update (spec §5.2), each a request of `admin.sock`
//! the supervisor answers (`update-check`, `update`, `update-status`, `update-set`), and the helper the supervisor
//! starts when it leaves to be updated ([`apply`], `devtab update apply`, not in the listings).
//!
//! `devtab update --check` with no supervisor running asks the sources itself, with the same code and the settings of
//! `config.toml` (research §3.1: a person whose companion is stopped still learns of a newer version); every other
//! command needs the supervisor.

mod apply;

/// For their test on every system (`tests/update_ask.rs`), which needs a process of its own.
pub use apply::{ask_within, status_within};

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use devtab_companion_api::admin::{AdminRequest, Status};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::updates::{
    UpdateChecked, UpdateMode, UpdateShown, UpdateStarted, source_words, unavailable_words,
};
use devtab_update::settings::{Section, Settings};
use devtab_update::state::UpdateState;
use devtab_update::{Keyring, Network, Platform, Proxy, Updater};
use serde::Deserialize;

use crate::cli::{
    UpdateArgs, UpdateChannelChoice, UpdateCommand, UpdateModeChoice, UpdateSourceChoice,
};
use crate::run::{Done, EXIT_NOT_RUNNING, Fail, admin, admin_coded, clock_time, parse};

/// The exit code of a refusal, a check that failed, an update not installed (spec §5.2).
const EXIT_NOT_DONE: u8 = 2;

/// How long `devtab update` waits for the companion to come back after it handed over: the helper's own wait (two
/// minutes) and its rollback fit in it.
const BACK_WITHIN: Duration = Duration::from_secs(180);

/// `devtab update …`.
pub fn run(layout: &Layout, a: &UpdateArgs) -> ExitCode {
    let done = match &a.command {
        Some(UpdateCommand::Apply(args)) => return apply::apply_command(layout, &args.version),
        None if a.check => return check(layout, a.json),
        None => return install(layout, a.yes),
        Some(UpdateCommand::Status) => status(layout),
        Some(UpdateCommand::Mode(m)) => set(
            layout,
            Some(match m.mode {
                UpdateModeChoice::Auto => UpdateMode::Auto,
                UpdateModeChoice::Notify => UpdateMode::Notify,
                UpdateModeChoice::Off => UpdateMode::Off,
            }),
            None,
            None,
        ),
        Some(UpdateCommand::Channel(c)) => set(
            layout,
            None,
            Some(match c.channel {
                UpdateChannelChoice::Stable => "stable",
                UpdateChannelChoice::Beta => "beta",
            }),
            None,
        ),
        Some(UpdateCommand::Source(s)) => set(
            layout,
            None,
            None,
            Some(match s.source {
                UpdateSourceChoice::Auto => "auto",
                UpdateSourceChoice::Github => "github",
            }),
        ),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, message)) => {
            eprintln!("devtab: {message}");
            ExitCode::from(code)
        }
    }
}

/// `devtab update --check [--json]`: 0 nothing newer, 1 a newer version, 2 the check failed or was refused.
fn check(layout: &Layout, json: bool) -> ExitCode {
    let checked = match admin(layout, &AdminRequest::UpdateCheck { via: None }) {
        Ok(value) => match parse::<UpdateChecked>(value) {
            Ok(checked) => checked,
            Err(Fail(_, message)) => return not_done(&message),
        },
        Err(Fail(EXIT_NOT_RUNNING, _)) => alone(layout),
        Err(Fail(_, message)) => return not_done(&message),
    };
    if json {
        match serde_json::to_string_pretty(&checked) {
            Ok(text) => println!("{text}"),
            Err(e) => return not_done(&e.to_string()),
        }
    } else {
        for line in checked_lines(&checked) {
            println!("{line}");
        }
    }
    ExitCode::from(checked.exit_code())
}

fn not_done(message: &str) -> ExitCode {
    eprintln!("devtab: {message}");
    ExitCode::from(EXIT_NOT_DONE)
}

/// What `config.toml` says that the check needs: `[update]`, and the variables of the environment snapshot.
#[derive(Debug, Default, Deserialize)]
struct ConfigPart {
    #[serde(default)]
    update: Section,
    #[serde(default)]
    env: Option<EnvPart>,
}

#[derive(Debug, Default, Deserialize)]
struct EnvPart {
    #[serde(default)]
    vars: BTreeMap<String, String>,
}

/// A variable a debug build reads for its tests (the loopback stand-in, its key); a release build never does.
fn debug_var(name: &str) -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var(name).ok())
        .flatten()
}

/// The check with no supervisor running: the same code, this program's version, the settings of `config.toml` and
/// `DEVTAB_UPDATE_SOURCE`, the proxy of the environment snapshot. Nothing is written.
fn alone(layout: &Layout) -> UpdateChecked {
    let running = devtab_update::running().to_string();
    let refused = |code: &str, words: String| UpdateChecked {
        running: running.clone(),
        verdict: "refused".into(),
        refusal: Some(code.to_owned()),
        refusal_words: Some(words),
        ..UpdateChecked::default()
    };
    let part: ConfigPart = std::fs::read_to_string(layout.config())
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default();
    let variable = std::env::var(devtab_update::endpoints::SOURCE_VARIABLE).ok();
    let settings = Settings::resolve(&part.update, variable.as_deref());
    let network = Network {
        proxy: Proxy::from_vars(part.env.as_ref().map(|e| &e.vars)),
        ..Network::default()
    };
    let key = debug_var(devtab_update::keys::TEST_KEY_VARIABLE);
    let base = debug_var(devtab_update::endpoints::BASE_VARIABLE);
    let updater = match Updater::new(
        Keyring::chosen(key.as_deref()),
        base.as_deref(),
        settings.source.source,
        &network,
    ) {
        Ok(updater) => updater,
        Err(r) => return refused(r.code(), r.to_string()),
    };
    let state = match UpdateState::read(&layout.root) {
        Ok(state) => state,
        Err(e) => return refused("state", e.to_string()),
    };
    let platform = match Platform::this() {
        Ok(platform) => platform,
        Err(r) => return refused(r.code(), r.to_string()),
    };
    let wanted = state.wanted(devtab_update::running(), platform, false);
    updater.check(&wanted).shown(running)
}

/// What a check found, in lines.
fn checked_lines(c: &UpdateChecked) -> Vec<String> {
    let from = c
        .source
        .as_deref()
        .map_or_default(|s| format!(" (from {})", source_words(s)));
    let mut lines = vec![match (c.verdict.as_str(), c.version.as_deref()) {
        ("newer", Some(v)) => format!(
            "DevTab.Dev companion {v} is available{from}; this is {}.",
            c.running
        ),
        ("nothing-newer", _) => format!("This is {}; no newer version{from}.", c.running),
        ("refused", _) => format!(
            "No update was asked for: {}.",
            c.refusal_words
                .as_deref()
                .unwrap_or("this build cannot check")
        ),
        _ => "Could not check: no update source answered.".to_owned(),
    }];
    for asked in &c.asked {
        if let Some(why) = &asked.failed {
            lines.push(format!(
                "  {} did not give an answer: {why}",
                source_words(&asked.source)
            ));
        }
    }
    for r in &c.refused {
        lines.push(format!(
            "  {} from {} was refused: {}",
            r.version,
            source_words(&r.source),
            r.why
        ));
    }
    if let Some(h) = &c.held {
        lines.push(format!(
            "  {} is held back: {}",
            h.version,
            held_words(&h.why)
        ));
    }
    match (&c.never_words, c.verdict.as_str()) {
        (Some(never), _) => lines.push(format!(
            "This installation does not install it itself: {never}."
        )),
        (None, "newer") => lines.push("`devtab update` installs it now.".to_owned()),
        _ => {}
    }
    lines
}

fn held_words(why: &str) -> &'static str {
    match why {
        "downgrade" => "it is older than a version this companion installed itself",
        "rolled-back" => {
            "it was taken back here before; `devtab update` installs it again if you want"
        }
        _ => "it is not offered",
    }
}

/// `devtab update [--yes]`: checks, downloads and checks a newer version, and installs it now; asks first when
/// terminal sessions run programs. 0 installed or nothing newer; 2 otherwise.
fn install(layout: &Layout, yes: bool) -> ExitCode {
    let before: Option<Status> = admin(layout, &AdminRequest::Status)
        .ok()
        .and_then(|v| parse(v).ok());
    let known = UpdateState::read(&layout.root).unwrap_or_default();
    let request = |end_busy| AdminRequest::Update {
        end_busy,
        via: None,
    };
    let answer = match admin_coded(layout, &request(yes)) {
        Err((Some(code), Fail(_, message))) if code == "busy" && !yes => {
            if !crate::elevate::has_terminal() {
                return not_done(&message);
            }
            println!("{message}.");
            let typed = crate::elevate::read_line("Install now? [y/N] ");
            if !typed.is_some_and(|t| t.trim().eq_ignore_ascii_case("y")) {
                return not_done("not installed; `devtab update` asks again");
            }
            admin(layout, &request(true))
        }
        other => other.map_err(|(_, fail)| fail),
    };
    let started: UpdateStarted = match answer.and_then(parse) {
        Ok(started) => started,
        Err(Fail(_, message)) => return not_done(&message),
    };
    let Some(version) = started.version.filter(|_| started.outcome == "handed-over") else {
        println!("This is {}, the newest version.", started.running);
        return ExitCode::SUCCESS;
    };
    println!("Installing DevTab.Dev companion {version}: the companion restarts…");
    match came_back(layout, &version, before.map(|s| s.pid), &known) {
        Ended::Installed => {
            println!("DevTab.Dev companion {version} is installed and running.");
            ExitCode::SUCCESS
        }
        Ended::Rolled(reason) => not_done(&format!(
            "{version} was taken back ({reason}); {} runs again",
            started.running
        )),
        Ended::Silent => not_done(
            "the companion does not answer yet; `devtab update status` says how the update ended",
        ),
    }
}

enum Ended {
    Installed,
    Rolled(String),
    Silent,
}

/// Waits for the companion to answer again after it left for its helper: the new version with its server running,
/// or the one before with the new one refused in `update-state.json` since `known` was read. The one before may answer
/// too while the helper is still at work (the service manager starts it again before its programs are replaced): that
/// alone ends nothing, even when an earlier installation of the same version was taken back.
fn came_back(layout: &Layout, version: &str, before: Option<u32>, known: &UpdateState) -> Ended {
    let started = Instant::now();
    while started.elapsed() < BACK_WITHIN {
        if let Ok(status) = admin(layout, &AdminRequest::Status).and_then(parse::<Status>) {
            if status.companion == version && status.server_state == "running" {
                return Ended::Installed;
            }
            let refused = UpdateState::read(&layout.root)
                .ok()
                .and_then(|state| refused_since(known, &state, version));
            if let Some(reason) = refused
                && runs_again(&status, before, version)
            {
                return Ended::Rolled(reason);
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ended::Silent
}

/// Whether the version before runs again: not the process that left for its helper (`before`), and not `version`, which
/// may still answer, its server not running, between its refusal and its end.
fn runs_again(status: &Status, before: Option<u32>, version: &str) -> bool {
    Some(status.pid) != before && status.companion != version
}

/// Why `version` was refused between `known` and `now`; a refusal `known` already has is an earlier installation's. Told
/// apart by its time being another, not later: the system's clock may have been set back.
fn refused_since(known: &UpdateState, now: &UpdateState, version: &str) -> Option<String> {
    let of = |state: &UpdateState| {
        state
            .refused_versions
            .iter()
            .find(|r| r.version.to_string() == version)
            .cloned()
    };
    let refused = of(now)?;
    let earlier = of(known).is_some_and(|r| r.at_ms == refused.at_ms);
    (!earlier).then_some(refused.reason)
}

/// `devtab update status`.
fn status(layout: &Layout) -> Done {
    let s: UpdateShown = parse(admin(layout, &AdminRequest::UpdateStatus)?)?;
    for line in status_lines(&s) {
        println!("{line}");
    }
    Ok(())
}

/// Where a setting comes from, in words.
fn from_words(from: &str) -> &'static str {
    match from {
        "env" => "DEVTAB_UPDATE_SOURCE",
        "config" => "config.toml",
        _ => "default",
    }
}

fn status_lines(s: &UpdateShown) -> Vec<String> {
    let line = s.line.words();
    let mut lines = vec![
        format!(
            "state      {}",
            line.strip_prefix("Updates: ").unwrap_or(&line)
        ),
        format!("running    {}", s.running),
        format!(
            "mode       {} ({})",
            s.line.mode.as_str(),
            from_words(&s.mode_from)
        ),
        format!("channel    {} ({})", s.channel, from_words(&s.channel_from)),
        format!(
            "source     {} ({}): {}",
            s.source,
            from_words(&s.source_from),
            if s.source == "github" {
                "GitHub first, then the release service"
            } else {
                "the release service first, then GitHub"
            }
        ),
    ];
    let b = &s.built;
    let mut built = vec![
        if b.release {
            "a release build"
        } else {
            "a development build"
        }
        .to_owned(),
    ];
    if let Some(host) = &b.service {
        built.push(format!("release service {host}"));
    }
    if let Some(repo) = &b.github {
        built.push(format!("GitHub {repo}"));
    }
    if let Some(port) = b.loopback {
        built.push(format!("the test stand-in on 127.0.0.1:{port}"));
    }
    built.push(match b.keys {
        1 => "1 update key".to_owned(),
        n => format!("{n} update keys"),
    });
    lines.push(format!("build      {}", built.join(", ")));
    if let Some(why) = &s.line.unavailable {
        lines.push(format!(
            "           checks nothing: {}",
            unavailable_words(why)
        ));
    }
    lines.push(format!(
        "proxy      {}",
        if s.proxy {
            "the one `devtab env capture` kept"
        } else {
            "none"
        }
    ));
    if let Some(at) = s.line.checked_ms {
        let by = s.last_source.as_deref().map_or_default(|src| {
            let fell = s
                .fell_over
                .as_deref()
                .map_or_default(|r| format!("; the other did not answer: {r}"));
            format!(" by {}{fell}", source_words(src))
        });
        lines.push(format!("checked    {}{by}", clock_time(at)));
    }
    if let Some(at) = s.line.failed_ms {
        lines.push(format!("failed     {}: no source answered", clock_time(at)));
    }
    if let Some(v) = &s.highest_installed {
        lines.push(format!("installed  {v} is the highest an update installed"));
    }
    for r in &s.refused_versions {
        lines.push(format!(
            "taken back {} ({}, {}); not installed again by itself",
            r.version,
            r.reason,
            clock_time(r.at_ms)
        ));
    }
    for w in &s.warnings {
        lines.push(format!("warning    {w}"));
    }
    lines
}

/// `devtab update mode|channel|source`.
fn set(
    layout: &Layout,
    mode: Option<UpdateMode>,
    channel: Option<&str>,
    source: Option<&str>,
) -> Done {
    let s: UpdateShown = parse(admin(
        layout,
        &AdminRequest::UpdateSet {
            mode,
            channel: channel.map(str::to_owned),
            source: source.map(str::to_owned),
            via: None,
        },
    )?)?;
    match (mode, channel, source) {
        (Some(m), _, _) => println!(
            "Updates: {}. {}",
            m.as_str(),
            match m {
                UpdateMode::Auto => "A newer version is installed when nothing is busy.",
                UpdateMode::Notify =>
                    "You are told of a newer version; `devtab update` installs it.",
                UpdateMode::Off => "Nothing is asked unless you run `devtab update`.",
            }
        ),
        (_, Some(c), _) => println!("Channel: {c}."),
        (_, _, Some(src)) => println!("Source: {src}."),
        _ => {}
    }
    if source.is_some() && s.source_from == "env" {
        println!(
            "DEVTAB_UPDATE_SOURCE in the companion's environment takes its place until it is removed."
        );
    }
    for w in &s.warnings {
        println!("{w}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_companion_api::updates::{UpdateAsked, UpdateBuilt, UpdateLine, UpdatePassed};

    /// Only a refusal made since is this installation's: another version's, and the same version's from before, are not.
    #[test]
    fn a_refusal_from_before_is_not_this_installations() {
        let version = devtab_update::Version::new(0, 3, 0);
        let other = devtab_update::Version::new(0, 2, 9);
        let mut known = UpdateState::default();
        known.refuse(&version, "interrupted", 5);
        let mut now = known.clone();
        now.refuse(&other, "not-healthy", 9);
        assert_eq!(refused_since(&known, &now, "0.3.0"), None);
        assert_eq!(
            refused_since(&UpdateState::default(), &known, "0.3.0").as_deref(),
            Some("interrupted")
        );
        // The system's clock was set back in between.
        for at in [4, 6] {
            now.refuse(&version, "not-healthy", at);
            assert_eq!(
                refused_since(&known, &now, "0.3.0").as_deref(),
                Some("not-healthy")
            );
        }
    }

    /// The refusal is written before the version before is started again: until that one answers, the command waits.
    #[test]
    fn the_version_before_runs_again_only_once_it_answers() {
        let status = |companion: &str, pid: u32| -> Status {
            serde_json::from_value(serde_json::json!({
                "companion": companion, "pid": pid, "startedBy": "terminal", "serverState": "restarting",
                "serverVersion": null, "projects": 0, "browserConnections": 0, "problems": [],
            }))
            .unwrap()
        };
        assert!(!runs_again(&status("0.2.0", 7), Some(7), "0.3.0"));
        assert!(!runs_again(&status("0.3.0", 8), Some(7), "0.3.0"));
        assert!(runs_again(&status("0.2.0", 9), Some(7), "0.3.0"));
        assert!(runs_again(&status("0.2.0", 9), None, "0.3.0"));
    }

    #[test]
    fn a_check_in_lines() {
        let mut c = UpdateChecked {
            running: "0.2.0".into(),
            verdict: "newer".into(),
            version: Some("0.2.1".into()),
            source: Some("github".into()),
            asked: vec![
                UpdateAsked {
                    source: "service".into(),
                    failed: Some("timeout".into()),
                },
                UpdateAsked {
                    source: "github".into(),
                    failed: None,
                },
            ],
            ..UpdateChecked::default()
        };
        assert_eq!(
            checked_lines(&c),
            [
                "DevTab.Dev companion 0.2.1 is available (from GitHub); this is 0.2.0.",
                "  the release service did not give an answer: timeout",
                "`devtab update` installs it now."
            ]
        );
        c.never_words =
            Some("the companion was not started by the service manager: run `devtab init`".into());
        c.held = Some(UpdatePassed {
            version: "0.3.0".into(),
            source: "github".into(),
            why: "rolled-back".into(),
        });
        let lines = checked_lines(&c);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("0.3.0 is held back: it was taken back here before"))
        );
        assert!(
            lines
                .last()
                .unwrap()
                .starts_with("This installation does not install it itself")
        );
        let none = UpdateChecked {
            running: "0.2.0".into(),
            verdict: "nothing-newer".into(),
            source: Some("service".into()),
            ..UpdateChecked::default()
        };
        assert_eq!(
            checked_lines(&none),
            ["This is 0.2.0; no newer version (from the release service)."]
        );
    }

    #[test]
    fn the_status_in_lines() {
        let s = UpdateShown {
            line: UpdateLine::default(),
            running: "0.2.0".into(),
            mode_from: "default".into(),
            channel: "beta".into(),
            channel_from: "config".into(),
            source: "github".into(),
            source_from: "env".into(),
            warnings: vec!["the beta channel has no versions yet".into()],
            built: UpdateBuilt {
                release: true,
                service: Some("releases.example".into()),
                github: Some("owner/companion".into()),
                keys: 1,
                loopback: None,
            },
            ..UpdateShown::default()
        };
        let lines = status_lines(&s);
        assert_eq!(lines[0], "state      auto · not checked yet");
        assert_eq!(lines[2], "mode       auto (default)");
        assert_eq!(lines[3], "channel    beta (config.toml)");
        assert_eq!(
            lines[4],
            "source     github (DEVTAB_UPDATE_SOURCE): GitHub first, then the release service"
        );
        assert_eq!(
            lines[5],
            "build      a release build, release service releases.example, GitHub owner/companion, 1 update key"
        );
        assert_eq!(
            lines.last().unwrap(),
            "warning    the beta channel has no versions yet"
        );
    }
}
