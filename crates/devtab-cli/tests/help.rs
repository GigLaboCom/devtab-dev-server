//! Help and documentation (§9.1в, decided: "everything documented, every command has help"):
//! 1. every command and flag has help and every command has an example — the test walks the command tree;
//! 2. the `--help` of every command matches its snapshot in `tests/snapshots/` (`DEVTAB_UPDATE_SNAPSHOTS=1`
//!    writes them), so every change of a text shows in review;
//! 3. the commands the binary has are the ones this version documents.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

use std::path::Path;

fn snapshot_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn subcommands() -> Vec<clap::Command> {
    let mut cmd = devtab_cli::command();
    cmd.build();
    cmd.get_subcommands()
        .filter(|c| c.get_name() != "help")
        .cloned()
        .collect()
}

#[test]
fn every_command_and_flag_is_described_with_examples() {
    let mut cmd = devtab_cli::command();
    cmd.build();
    let mut problems = Vec::new();
    let mut all = vec![cmd.clone()];
    all.extend(subcommands());
    for c in &all {
        let name = c.get_name();
        if c.get_about()
            .is_none_or(|a| a.to_string().trim().is_empty())
        {
            problems.push(format!("{name}: no short description"));
        }
        if c.get_long_about()
            .is_none_or(|a| a.to_string().trim().len() < 40)
        {
            problems.push(format!("{name}: no long description"));
        }
        let after = c
            .get_after_long_help()
            .map(ToString::to_string)
            .unwrap_or_default();
        if !after.contains("Examples:")
            || !after
                .lines()
                .any(|l| l.trim_start().starts_with("$ ") && l.contains("devtab"))
        {
            problems.push(format!("{name}: no example"));
        }
        if !after.contains("Exit codes") {
            problems.push(format!("{name}: no exit codes"));
        }
        if name != "devtab" {
            let long = c
                .get_long_about()
                .map(ToString::to_string)
                .unwrap_or_default();
            let changes = long.contains("Changes nothing")
                || long.contains("What changes on this machine")
                || long.contains("Changes nothing on disk")
                || long.contains("nothing is written");
            if !changes {
                problems.push(format!(
                    "{name}: does not say what it changes on the machine"
                ));
            }
            let writes = !long.contains("Changes nothing.");
            if writes && !long.contains("To undo") {
                problems.push(format!("{name}: does not say how to undo it"));
            }
        }
        for arg in c.get_arguments() {
            let id = arg.get_id().as_str();
            if matches!(id, "help" | "version") {
                continue;
            }
            if arg
                .get_help()
                .is_none_or(|h| h.to_string().trim().is_empty())
            {
                problems.push(format!("{name} {id}: no help"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "help is missing:\n{}",
        problems.join("\n")
    );
}

#[test]
fn commands_that_grant_access_say_what_the_page_can_do_and_how_to_take_it_back() {
    for c in subcommands() {
        if matches!(c.get_name(), "add" | "install-host") {
            let long = c.get_long_about().unwrap().to_string();
            assert!(
                long.contains("browser") || long.contains("page"),
                "{}",
                c.get_name()
            );
            assert!(long.contains("To undo"), "{}", c.get_name());
        }
    }
}

#[test]
fn help_texts_match_their_snapshots() {
    let update = std::env::var_os("DEVTAB_UPDATE_SNAPSHOTS").is_some();
    let mut cmd = devtab_cli::command();
    cmd.build();
    let mut texts = vec![("devtab".to_owned(), cmd.render_long_help().to_string())];
    for name in subcommands().iter().map(|c| c.get_name().to_owned()) {
        let sub = cmd.find_subcommand_mut(&name).unwrap();
        texts.push((format!("devtab-{name}"), sub.render_long_help().to_string()));
    }
    let mut drift = Vec::new();
    for (name, text) in texts {
        let file = snapshot_dir().join(format!("{name}.txt"));
        if update {
            std::fs::create_dir_all(snapshot_dir()).unwrap();
            std::fs::write(&file, &text).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            drift.push(name);
        }
    }
    assert!(
        drift.is_empty(),
        "help changed for {drift:?}: review, then DEVTAB_UPDATE_SNAPSHOTS=1 cargo test -p devtab-cli --test help"
    );
}

#[test]
fn the_binary_prints_the_same_help() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_devtab"))
        .args(["help", "add"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("Examples:")
            && text.contains("$ cd ~/code/app && devtab add")
            && text.contains("To undo"),
        "{text}"
    );
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_devtab"))
        .arg("--help")
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("Setting up:") && text.contains("$ devtab init"),
        "{text}"
    );
}

#[test]
fn the_commands_of_this_version_are_exactly_the_documented_ones() {
    let mut names: Vec<String> = subcommands()
        .iter()
        .map(|c| c.get_name().to_owned())
        .collect();
    names.sort();
    let expected = [
        "about",
        "add",
        "completions",
        "doctor",
        "init",
        "install-host",
        "journal",
        "list",
        "remove",
        "start",
        "status",
        "stop",
    ];
    assert_eq!(names, expected);
}
