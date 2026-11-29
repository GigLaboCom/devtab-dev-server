//! The built-in scenarios. A new one: a file here with a type implementing [`Scenario`], and one line in
//! [`builtin`]. A scenario without logic of its own can be a TOML file in `scenarios/` instead (see
//! `declarative.rs`).

use crate::declarative;
use crate::report::Outside;
use crate::scenario::{Registry, Scenario};
use std::path::PathBuf;

mod asks;
mod commit;
mod files;
mod history;
mod hooks;
mod later;
mod limits;
mod open;
mod params;
mod push;
mod refusals;
mod signed;
mod state;

/// Every built-in scenario, in the order `run --all` runs them: what changes nothing first.
pub fn builtin() -> Vec<Box<dyn Scenario>> {
    let mut all: Vec<Box<dyn Scenario>> = vec![
        Box::new(state::State),
        Box::new(refusals::Refusals),
        Box::new(params::ContractParams),
        Box::new(files::ReadWrite),
        Box::new(commit::Commit),
        Box::new(hooks::CommitHooks),
        Box::new(signed::CommitSigned),
        Box::new(history::History),
        Box::new(open::OpenFile),
        Box::new(open::Link),
        Box::new(limits::Limits),
        Box::new(push::PushLocal),
    ];
    for push in later::all() {
        all.push(Box::new(push));
    }
    all.push(Box::new(later::Trash));
    all.push(Box::new(asks::OpenWithMenu));
    all.push(Box::new(asks::Focus));
    all.push(Box::new(asks::LinkInBrowser));
    all.push(Box::new(asks::BrowserLaunch));
    all.push(Box::new(asks::BrowserDetect));
    all
}

/// The built-in scenarios and those of the files: the crate's `scenarios/` and `extra` folders.
pub fn registry(extra: &[PathBuf]) -> Result<Registry, String> {
    let mut registry = Registry::default();
    for s in builtin() {
        registry.add(s)?;
    }
    let mut dirs = vec![declarative::default_dir()];
    dirs.extend(extra.iter().cloned());
    for dir in dirs {
        for s in declarative::load_dir(&dir)? {
            registry.add(Box::new(s))?;
        }
    }
    Ok(registry)
}

/// `devtab-probe list`.
pub fn print_list(registry: &Registry, json: bool) {
    if json {
        let all: Vec<_> = registry.all().map(Scenario::meta).collect();
        println!("{}", serde_json::to_string_pretty(&all).unwrap_or_default());
        return;
    }
    println!(
        "{:<22} {:<10} {:<14} {:<26} What it checks",
        "Scenario", "Probe", "How", "Needs"
    );
    for s in registry.all() {
        let m = s.meta();
        let mut needs = m.needs.clone();
        if m.changes {
            needs.push("changes".to_owned());
        }
        println!(
            "{:<22} {:<10} {:<14} {:<26} {}",
            m.id,
            m.probe.as_deref().unwrap_or("—"),
            m.kind.label(),
            if needs.is_empty() {
                "—".to_owned()
            } else {
                needs.join(", ")
            },
            m.summary
        );
    }
    println!("\nOutside this tool (need programs of their own):");
    for o in outside() {
        println!("  {:<6} {} — {}", o.probe, o.what, o.needs);
    }
}

/// The owner's probes no scenario can run by talking to the companion.
pub fn outside() -> Vec<Outside> {
    let o = |probe: &str, what: &str, needs: &str| Outside {
        probe: probe.to_owned(),
        what: what.to_owned(),
        needs: needs.to_owned(),
    };
    vec![
        o(
            "Д1",
            "the companion's confirmation window",
            "the window does not exist yet; a prototype program showing it (AppKit) and a person to answer it",
        ),
        o(
            "Д7",
            "the system's notice about the login item",
            "a signed build registered with launchd as an agent, and a person watching the notice",
        ),
        o(
            "Д14",
            "`launchctl kickstart` of the agent",
            "the agent registered by `devtab init` in the real launchd: a virtual machine with a clean user",
        ),
    ]
}
