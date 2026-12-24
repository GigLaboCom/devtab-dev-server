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

/// The commands under a group (`env capture`, `env show`), named `<group> <command>`.
fn nested() -> Vec<(String, clap::Command)> {
    subcommands()
        .iter()
        .flat_map(|group| {
            group
                .get_subcommands()
                .filter(|c| c.get_name() != "help")
                .map(|c| (format!("{} {}", group.get_name(), c.get_name()), c.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_command_and_flag_is_described_with_examples() {
    let mut cmd = devtab_cli::command();
    cmd.build();
    let mut problems = Vec::new();
    let mut all = vec![("devtab".to_owned(), cmd.clone())];
    all.extend(
        subcommands()
            .into_iter()
            .map(|c| (c.get_name().to_owned(), c)),
    );
    all.extend(nested());
    for (name, c) in &all {
        let name = name.as_str();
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
        let after = c.get_after_long_help().map_or_default(ToString::to_string);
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
            let long = c.get_long_about().map_or_default(ToString::to_string);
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
        if matches!(c.get_name(), "add" | "install-host" | "trust") {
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
    for (name, _) in nested() {
        let (group, leaf) = name.split_once(' ').unwrap();
        let sub = cmd
            .find_subcommand_mut(group)
            .unwrap()
            .find_subcommand_mut(leaf)
            .unwrap();
        texts.push((
            format!("devtab-{group}-{leaf}"),
            sub.render_long_help().to_string(),
        ));
    }
    let mut drift = Vec::new();
    for (name, text) in texts {
        // Windows words some texts of its own: there `<name>.windows.txt` comes first, `<name>.txt` (shared with
        // macOS and Linux) otherwise; an update on Windows writes a `.windows.txt` only where the shared text differs.
        let shared = snapshot_dir().join(format!("{name}.txt"));
        let windows = snapshot_dir().join(format!("{name}.windows.txt"));
        let file = if cfg!(windows) && windows.exists() {
            &windows
        } else {
            &shared
        };
        if update {
            std::fs::create_dir_all(snapshot_dir()).unwrap();
            if cfg!(windows) {
                if std::fs::read_to_string(&shared).ok().as_deref() == Some(text.as_str()) {
                    let _ = std::fs::remove_file(&windows);
                } else {
                    std::fs::write(&windows, &text).unwrap();
                }
            } else {
                std::fs::write(&shared, &text).unwrap();
            }
        } else if std::fs::read_to_string(file).ok().as_deref() != Some(text.as_str()) {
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
        "browser",
        "completions",
        "doctor",
        "env",
        "files",
        "history",
        "init",
        "install-host",
        "integrate",
        "journal",
        "list",
        "log",
        "menubar",
        "open",
        "pause",
        "profile",
        "push-allow",
        "push-forget",
        "read-only",
        "remove",
        "resume",
        "resume-requests",
        "run",
        "scratch",
        "secrets",
        "server",
        "shell-integration",
        "start",
        "status",
        "stop",
        "terminal",
        "trust",
        "uninstall",
        "untrust",
        "update",
    ];
    assert_eq!(names, expected);
    let nested: Vec<String> = nested().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        nested,
        [
            "profile list",
            "profile rename",
            "profile use",
            "profile clear",
            "env capture",
            "env show",
            "env path-add",
            "env keep",
            "history purge",
            "history exclude",
            "history include",
            "history keep",
            "history status",
            "history watch",
            "history label",
            "history labels",
            "history relabel",
            "history unlabel",
            "history report",
            "files list",
            "files forget",
            "files policy",
            "scratch new",
            "scratch list",
            "scratch languages",
            "scratch open",
            "scratch path",
            "scratch dir",
            "secrets list",
            "secrets add",
            "secrets except",
            "browser detect",
            "browser set",
            "browser show",
            "browser open",
            "integrate status",
            "integrate on",
            "integrate off",
            "menubar on",
            "menubar off",
            "menubar status",
            "menubar autostart",
            "server git",
            "server line-separator",
            "log status",
            "log level",
            "log tail",
            "log browser",
            "log path",
            "log init",
            "log clear",
            "terminal status",
            "terminal allow",
            "terminal watch",
            "terminal off",
            "terminal lost-after",
            "terminal end",
            "terminal reveal",
            "update status",
            "update mode",
            "update channel",
            "update source",
            "update apply"
        ]
    );
}

#[test]
fn every_mode_of_add_trust_init_and_env_has_an_example() {
    let mut cmd = devtab_cli::command();
    cmd.build();
    let after = |name: &str| {
        cmd.find_subcommand(name)
            .unwrap()
            .get_after_long_help()
            .unwrap()
            .to_string()
    };
    for (command, examples) in [
        (
            "add",
            &["$ cd ~/code/app && devtab add\n", "devtab add --write"][..],
        ),
        (
            "trust",
            &[
                "--name Work",
                "devtab trust .",
                "--read-only",
                "--writable",
                "devtab trust --list",
            ][..],
        ),
        ("init", &["--yes", "--dry-run", "$ devtab init\n"][..]),
        (
            "env",
            &[
                "devtab env capture",
                "devtab env show",
                "devtab env path-add --project",
                "devtab env keep --project",
            ][..],
        ),
        ("doctor", &["devtab doctor --commit"][..]),
        (
            "history",
            &[
                "devtab history purge",
                "devtab history exclude --project",
                "devtab history include --project",
                "devtab history label",
            ][..],
        ),
        (
            "open",
            &[
                "$ devtab open ~/notes/todo.md\n",
                "--line 42:7",
                "--read-only",
            ][..],
        ),
        (
            "files",
            &[
                "devtab files list",
                "devtab files forget",
                "devtab files policy --executes",
            ][..],
        ),
    ] {
        let text = after(command);
        for e in examples {
            assert!(text.contains(e), "{command}: no example with {e:?}");
        }
    }
}
