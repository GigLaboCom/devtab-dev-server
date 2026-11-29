//! Scenarios that ask a person (Н1–Н6, Н10): the tool prepares each step — throwaway files, the exact command to
//! run, where to look — and records the answers. It never runs what changes the system (`devtab integrate`,
//! `devtab browser`): it prints the command and its undo, and the person runs them. Meant for the installed
//! companion; isolated runs go through the questions too (with an answer file in the tests).

use crate::ask::Verdict;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario, shell_quote};
use std::path::PathBuf;

/// The file types of Н1.
const TYPES: &[&str] = &["txt", "md", "py", "rs", "toml"];

/// Throwaway files of each type in the run's folder.
fn sample_files(cx: &mut Cx) -> Flow<(PathBuf, Vec<PathBuf>)> {
    let dir = cx.folder("samples")?;
    let mut files = Vec::new();
    for t in TYPES {
        let f = dir.join(format!("sample.{t}"));
        std::fs::write(&f, format!("a throwaway .{t} file of the probe\n")).or_fail()?;
        files.push(f);
    }
    Ok((dir, files))
}

fn q(path: &std::path::Path) -> String {
    shell_quote(&path.to_string_lossy())
}

pub struct OpenWithMenu;

impl Scenario for OpenWithMenu {
    fn meta(&self) -> Meta {
        Meta::new(
            "open-with-menu",
            Some("Н1"),
            Kind::Asks,
            "after `devtab integrate on open-with`: is DevTab.Dev in Finder's Open With for .txt .md .py .rs .toml, and not the default",
        )
        .needs(&["a person", "Finder"])
        .tags(&["system"])
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let (dir, files) = sample_files(cx)?;
        cx.tell("run in a terminal: devtab integrate on open-with");
        cx.undo("devtab integrate off open-with");
        let a = cx.ask(
            "integrated",
            "Did `devtab integrate on open-with` finish without an error?",
        );
        if a.verdict != Verdict::Yes {
            return cx.skip("open-with is not on");
        }
        cx.tell(&format!(
            "in Finder, open the folder {}",
            cx.redactor().text(&dir.to_string_lossy())
        ));
        for (t, f) in TYPES.iter().zip(&files) {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            cx.confirm(
                &format!("listed-{t}"),
                &format!("Right-click {name} → Open With: is DevTab.Dev listed?"),
            );
            cx.confirm(&format!("not-default-{t}"), &format!("Double-click {name}: does it still open in the app it opened in before (DevTab.Dev did not become the default)?"));
        }
        Ok(())
    }
}

pub struct Focus;

impl Scenario for Focus {
    fn meta(&self) -> Meta {
        Meta::new(
            "focus",
            Some("Н2"),
            Kind::Asks,
            "a file opened through the companion while Chrome is behind, in another Space, in full screen: does the window come forward with the keyboard",
        )
        .needs(&["a person", "Chrome with the extension"])
        .tags(&["system"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let dir = cx.folder("focus")?;
        let situations = [
            (
                "behind",
                "Put Chrome (with the DevTab.Dev page open) behind another app's window",
            ),
            (
                "space",
                "Move Chrome to another desktop (Space) and stay on this one",
            ),
            (
                "fullscreen",
                "Put Chrome in full screen and switch to another app",
            ),
        ];
        for (key, how) in situations {
            let file = dir.join(format!("focus-{key}.md"));
            std::fs::write(&file, format!("# focus: {key}\n")).or_fail()?;
            cx.tell(how);
            let ready = cx.ask(&format!("{key}-ready"), "Ready?");
            if ready.verdict != Verdict::Yes {
                continue;
            }
            let out = cx.devtab(&["open", &file.to_string_lossy()], &dir);
            cx.note(format!("devtab open took {} ms", out.elapsed.as_millis()));
            cx.confirm(
                &format!("{key}-front"),
                "Did the Chrome window with the file come to the front?",
            );
            cx.confirm(
                &format!("{key}-keys"),
                "Does typing go into the page (it got the keyboard)?",
            );
            cx.undo(format!("devtab files forget {}", q(&file)));
        }
        Ok(())
    }
}

pub struct LinkInBrowser;

impl Scenario for LinkInBrowser {
    fn meta(&self) -> Meta {
        Meta::new(
            "link-in-browser",
            Some("Н3"),
            Kind::Asks,
            "a devtab:// link pasted in Chrome: the text of Chrome's question and whether it offers “always”",
        )
        .needs(&["a person", "Chrome", "devtab integrate on url"])
        .tags(&["system"])
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let repo = cx.repo("link")?;
        repo.write("index.md", "# a page of the probe\n")
            .or_fail()?;
        repo.commit_all("First").or_fail()?;
        cx.tell("run in a terminal: devtab integrate on url");
        cx.undo("devtab integrate off url");
        cx.add(&repo, false)?;
        let link = devtab_companion_api::open::link_of(
            &repo.root.join("index.md").to_string_lossy(),
            Some(1),
            None,
        );
        println!("    the link:\n      {link}");
        cx.note("the link names index.md of a throwaway project, line 1");
        cx.ask("question", "Paste the link into Chrome's address bar and press Enter. Did Chrome ask before opening it? (write its words as the note)");
        cx.ask(
            "always",
            "Did Chrome's question offer “Always allow” (a checkbox)?",
        );
        cx.confirm(
            "opened",
            "After you allowed it, did the DevTab.Dev page show index.md?",
        );
        Ok(())
    }
}

pub struct BrowserLaunch;

impl Scenario for BrowserLaunch {
    fn meta(&self) -> Meta {
        Meta::new(
            "browser-launch",
            Some("Н4, Н5"),
            Kind::Asks,
            "devtab open with Chrome closed, open in another profile, open in the right one: the right tab and profile, the time until the page takes the file",
        )
        .needs(&["a person", "Chrome with the extension"])
        .tags(&["system"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let dir = cx.folder("launch")?;
        let situations = [
            ("closed", "Quit Chrome completely (⌘Q)"),
            (
                "other-profile",
                "Open Chrome in a profile WITHOUT the extension only",
            ),
            (
                "right-profile",
                "Open Chrome in the profile with the extension, on any page but DevTab.Dev",
            ),
        ];
        // The scenario's own connection would count as a page: closed before each opening.
        cx.close_port();
        for (key, how) in situations {
            let file = dir.join(format!("launch-{key}.md"));
            std::fs::write(&file, format!("# launch: {key}\n")).or_fail()?;
            cx.tell(how);
            if cx.ask(&format!("{key}-ready"), "Ready?").verdict != Verdict::Yes {
                continue;
            }
            let out = cx.devtab(&["open", &file.to_string_lossy()], &dir);
            cx.note(format!(
                "devtab open answered in {} ms: {}",
                out.elapsed.as_millis(),
                out.text().trim()
            ));
            cx.confirm(&format!("{key}-tab"), "Did a DevTab.Dev tab open in the profile that has the extension, showing the file?");
            cx.ask(
                &format!("{key}-time"),
                "About how many seconds until the file showed? (the number as the note)",
            );
            cx.undo(format!("devtab files forget {}", q(&file)));
        }
        Ok(())
    }
}

pub struct BrowserDetect;

impl Scenario for BrowserDetect {
    fn meta(&self) -> Meta {
        Meta::new(
            "browser-detect",
            Some("Н6, Н10"),
            Kind::Asks,
            "`devtab browser detect` and `show` (the person runs them): is the profile with the extension found, for each browser installed",
        )
        .needs(&["a person"])
        .tags(&["system"])
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        cx.tell("run in a terminal: devtab browser detect   (and then: devtab browser show)");
        for (name, _) in devtab_companion_api::platform::BROWSERS {
            let key = name.to_ascii_lowercase().replace(' ', "-");
            cx.confirm(
                &key,
                &format!("{name}: if it is installed, did `devtab browser detect` find the profile that holds the extension? (skip if not installed)"),
            );
        }
        cx.confirm(
            "show",
            "Does `devtab browser show` name the same browser and profile?",
        );
        Ok(())
    }
}
