//! Runs scenarios one after another, each on a connection of its own, and gathers the report.

use crate::ask::{Ask, Verdict as AnswerVerdict};
use crate::contract::Contract;
use crate::report::{Outside, Report, ScenarioReport, Verdict};
use crate::scenario::{Cx, Flow, RunOpts, Scenario, Stop};
use crate::target::Target;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn ms(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// What the runner learned of the companion from its first `welcome`.
#[derive(Debug, Clone, Default)]
struct Seen {
    companion: Option<String>,
    server: Option<String>,
    api: Option<u32>,
    methods: Vec<String>,
    coverage: crate::scenario::Coverage,
}

/// Runs `scenarios` against `target`.
pub fn run(
    target: &Target,
    contract: Option<&Contract>,
    opts: &RunOpts,
    asker: &mut dyn Ask,
    scenarios: &[&dyn Scenario],
    outside: Vec<Outside>,
) -> Report {
    let started = Instant::now();
    let mut seen = Seen::default();
    let mut reports = Vec::new();
    for scenario in scenarios {
        reports.push(run_one(target, contract, opts, asker, *scenario, &mut seen));
    }
    let mut notes = Vec::new();
    if contract.is_none() {
        notes.push("the contract was not found: answers were not checked against it".to_owned());
    }
    if target.is_isolated() && !target.has_server {
        notes.push(
            "the isolated companion ran without the pinned server (set DEVTAB_TEST_SERVER or --server): what needs it was skipped"
                .to_owned(),
        );
    }
    let coverage = crate::report::CoverageReport::new(&seen.coverage, &seen.methods, contract);
    Report {
        coverage,
        tool: format!("devtab-probe {}", env!("CARGO_PKG_VERSION")),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        mode: target.mode,
        companion: seen.companion,
        server: seen.server,
        api: seen.api,
        methods: seen.methods,
        started: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
            .saturating_sub(started.elapsed().as_secs()),
        ms: ms(started.elapsed()),
        scenarios: reports,
        outside,
        notes,
    }
}

fn run_one(
    target: &Target,
    contract: Option<&Contract>,
    opts: &RunOpts,
    asker: &mut dyn Ask,
    scenario: &dyn Scenario,
    seen: &mut Seen,
) -> ScenarioReport {
    let meta = scenario.meta();
    println!(
        "\n▶ {}{} — {}",
        meta.id,
        meta.probe
            .as_deref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default(),
        meta.summary
    );
    let started = Instant::now();
    let mut cx = Cx::new(target, contract, opts, asker, &meta.id);
    let flow: Flow<()> = (|| {
        if meta.needs_server() && !target.has_server {
            return cx.skip("needs the pinned server, which this run does not have");
        }
        let welcome = cx.welcome()?.clone();
        if seen.companion.is_none() {
            seen.companion = Some(welcome.companion.clone());
            seen.server = Some(welcome.server.clone());
            seen.api = Some(welcome.api);
            seen.methods.clone_from(&welcome.methods);
        }
        let missing: Vec<&String> = meta
            .methods
            .iter()
            .filter(|m| !welcome.methods.contains(m))
            .collect();
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(|m| m.as_str()).collect();
            return cx.skip(format!(
                "this companion does not offer {} yet",
                names.join(", ")
            ));
        }
        if meta.changes && !target.is_isolated() && !opts.yes {
            let answer = cx.ask(
                "consent",
                &format!(
                    "This scenario changes things in the throwaway folder {} and in the companion's list of projects. Go on?",
                    cx.redactor().text(&target.work.to_string_lossy())
                ),
            );
            if answer.verdict != AnswerVerdict::Yes {
                return cx.skip("the person did not agree to the changes");
            }
        }
        match catch_unwind(AssertUnwindSafe(|| scenario.run(&mut cx))) {
            Ok(flow) => flow,
            Err(panic) => {
                let what = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default();
                Err(Stop::Fail(format!("the scenario panicked: {what}")))
            }
        }
    })();
    cx.close_port();
    let unanswered = meta.kind == crate::scenario::Kind::Asks && cx.all_answers_skipped();
    let record = cx.into_record();
    seen.coverage.merge(&record.coverage);
    let (steps, soft_failures, undo) = (record.steps, record.failures, record.undo);
    let (verdict, reason) = match flow {
        Ok(()) if unanswered => (
            Verdict::Skipped,
            Some("no question was answered".to_owned()),
        ),
        Ok(()) if soft_failures == 0 => (Verdict::Passed, None),
        Ok(()) => (
            Verdict::Failed,
            Some(format!("{soft_failures} check(s) failed")),
        ),
        Err(Stop::Fail(why)) => (Verdict::Failed, Some(why)),
        Err(Stop::Skip(why)) => (Verdict::Skipped, Some(why)),
    };
    let elapsed = ms(started.elapsed());
    println!(
        "  {} {}{}",
        verdict.label(),
        meta.id,
        reason
            .as_deref()
            .map(|r| format!(": {r}"))
            .unwrap_or_default()
    );
    ScenarioReport {
        id: meta.id,
        probe: meta.probe,
        summary: meta.summary,
        kind: meta.kind,
        source: meta.source,
        verdict,
        reason,
        ms: elapsed,
        steps,
        undo,
    }
}
