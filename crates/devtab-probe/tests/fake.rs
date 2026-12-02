//! The tool against a stand-in relay (`devtab-probe-fake-relay`): a scenario whose method the companion does not
//! offer is skipped with one sentence; the scenarios that ask a person run with answers from a file. No companion,
//! no server.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use devtab_probe::ask::FromFile;
use devtab_probe::report::Verdict;
use devtab_probe::scenario::RunOpts;
use devtab_probe::target::Target;
use devtab_probe::{runner, scenarios};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn work(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("probe-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn fake(methods: &str, work: &Path) -> Target {
    Target::raw(
        PathBuf::from(env!("CARGO_BIN_EXE_devtab-probe-fake-relay")),
        "chrome-extension://abcdefghijklmnopponmlkjihgfedcba/",
        vec![("DEVTAB_PROBE_FAKE_METHODS".into(), methods.into())],
        work.to_path_buf(),
    )
}

#[test]
fn a_method_the_companion_does_not_offer_skips_the_scenario_with_one_sentence() {
    let dir = work("skip");
    let target = fake("companion.state,git.commit", &dir);
    let registry = scenarios::registry(&[]).unwrap();
    let selected = registry
        .select(&["push-https".into(), "trash".into()], false)
        .unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut devtab_probe::ask::Nobody,
        &selected,
        Vec::new(),
    );
    for s in &report.scenarios {
        assert_eq!(s.verdict, Verdict::Skipped, "{}: {:?}", s.id, s.reason);
    }
    assert_eq!(
        report.scenarios[0].reason.as_deref(),
        Some("this companion does not offer git.push, git.outgoing yet")
    );
    assert_eq!(
        report.scenarios[1].reason.as_deref(),
        Some("this companion does not offer file.delete yet")
    );
    assert_eq!(report.companion.as_deref(), Some("0.0.0-fake"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scenarios_that_ask_run_with_answers_from_a_file() {
    let dir = work("asks");
    let target = fake("companion.state", &dir);
    let registry = scenarios::registry(&[]).unwrap();
    let selected = registry.select(&["Н6".into()], false).unwrap();
    assert_eq!(selected.len(), 1, "a scenario is found by its probe");
    let mut lines = String::from("[answers]\n");
    // One question per browser this system knows (`platform::BROWSERS`), by the key the scenario makes of its name.
    for (name, _) in devtab_companion_api::platform::BROWSERS {
        let b = name.to_ascii_lowercase().replace(' ', "-");
        let _ = writeln!(lines, "\"browser-detect/{b}\" = \"yes\"");
    }
    lines.push_str("\"browser-detect/show\" = \"yes: same profile\"\n");
    let mut asker = FromFile::parse(&lines).unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut asker,
        &selected,
        Vec::new(),
    );
    assert_eq!(
        report.scenarios[0].verdict,
        Verdict::Passed,
        "{:?}",
        report.scenarios[0].reason
    );
    assert_eq!(
        asker.asked.len(),
        devtab_companion_api::platform::BROWSERS.len() + 1
    );
    let note = report.scenarios[0]
        .steps
        .iter()
        .rev()
        .find_map(|s| s.answer.as_ref())
        .unwrap();
    assert_eq!(note.note, "same profile");

    // A "no" fails the scenario; nothing answered skips it.
    let mut asker =
        FromFile::parse("[answers]\n\"browser-detect/show\" = \"no: another profile\"\n").unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut asker,
        &selected,
        Vec::new(),
    );
    assert_eq!(report.scenarios[0].verdict, Verdict::Failed);
    let mut asker = FromFile::parse("[answers]\n").unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut asker,
        &selected,
        Vec::new(),
    );
    assert_eq!(report.scenarios[0].verdict, Verdict::Skipped);
    assert_eq!(
        report.scenarios[0].reason.as_deref(),
        Some("no question was answered")
    );

    // The questions of Н1 name the throwaway files of the run, never a path outside it.
    let selected = registry.select(&["open-with-menu".into()], false).unwrap();
    let mut asker = FromFile::parse("[answers]\n\"open-with-menu/integrated\" = \"yes\"\n\"open-with-menu/listed-md\" = \"no\"\n").unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut asker,
        &selected,
        Vec::new(),
    );
    assert_eq!(report.scenarios[0].verdict, Verdict::Failed);
    assert!(
        asker
            .asked
            .contains(&"open-with-menu/not-default-toml".to_owned()),
        "{:?}",
        asker.asked
    );
    assert_eq!(report.scenarios[0].undo, ["devtab integrate off open-with"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_is_written_as_markdown_and_json() {
    let dir = work("report");
    let target = fake("companion.state,locations.list,projects.list", &dir);
    let registry = scenarios::registry(&[]).unwrap();
    let selected = registry.select(&["push-ssh".into()], false).unwrap();
    let report = runner::run(
        &target,
        None,
        &RunOpts::default(),
        &mut devtab_probe::ask::Nobody,
        &selected,
        scenarios::outside(),
    );
    let (md, json) = report.write(&dir.join("r.md")).unwrap();
    let md = std::fs::read_to_string(md).unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(json).unwrap()).unwrap();
    assert!(
        md.contains("| `push-ssh` | Д10 | automatic | skipped |"),
        "{md}"
    );
    assert!(
        md.contains("## Outside this tool") && md.contains("Д14"),
        "{md}"
    );
    assert_eq!(json["scenarios"][0]["verdict"], "skipped");
    assert_eq!(json["outside"].as_array().unwrap().len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}
