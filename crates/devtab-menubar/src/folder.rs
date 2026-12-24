//! Adding a project from the menu bar program: the system's window to choose a folder, for "Add Project…" of the menu
//! and for a page that asked the companion (`project.chooseFolder`). The person chooses the folder in either case; the
//! companion adds it read-only, by the rules of `devtab add`.
//!
//! For the pages, a thread keeps a connection to the supervisor ([`run`]) as long as the program can show the window:
//! the supervisor asks on it, and the answer goes back on it. The connection is what tells the pages that there is a
//! window, so a system that shows none ends it. An older companion refuses the request, and is asked again seldom:
//! it may be updated while this program runs.
//!
//! What is here has no window: the words, the thread and the request of the menu; the window is `app`'s.

use crate::client::{self, Failure};
use crate::worker::{POLL, Shared, tell};
use devtab_companion_api::admin::{Added, AdminRequest};
use devtab_companion_api::folder_window::FolderAnswer;
use devtab_companion_api::layout::Layout;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// How long until an older companion, which does not know the request, is asked again.
const OLDER_AGAIN: Duration = Duration::from_secs(60);
/// The longest browser profile's name on the window's button, in characters.
const NAME_CHARS: usize = 24;

/// Who asks for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// The person, with the menu.
    Menu,
    /// A page, for the person who clicked in it.
    Page,
}

/// The words of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// The button that takes the folder: on every system it names the browser profile, when there are several.
    pub button: String,
    /// The sentence above the folders (macOS).
    pub sentence: String,
}

/// The words of the window for a folder that goes to the browser profile `profile` (its name, when there are several).
pub fn words(asker: Asker, profile: Option<&str>) -> Words {
    let ask = match asker {
        Asker::Menu => "Choose the folder of a git repository to add",
        Asker::Page => {
            "The DevTab.Dev page asks for a project. Choose the folder of a git repository to add"
        }
    };
    match profile {
        None => Words {
            button: "Add Project".into(),
            sentence: format!("{ask} to DevTab.Dev."),
        },
        Some(name) => Words {
            button: format!("Add to {}", shortened(name)),
            sentence: format!("{ask} to the browser profile {name}."),
        },
    }
}

fn shortened(name: &str) -> String {
    if name.chars().count() <= NAME_CHARS {
        return name.to_owned();
    }
    let kept: String = name.chars().take(NAME_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Adds the folder the person chose with the menu, with the request `devtab add` sends; what came of it is a
/// notification, without the folder's name (a notification is on the screen, in screenshots and screen sharing).
pub fn add(layout: &Layout, shared: &Mutex<Shared>, folder: &Path, profile: Option<String>) {
    let several = profile.is_some();
    let request = AdminRequest::Add {
        path: folder.to_string_lossy().into_owned(),
        write: false,
        tty: false,
        profiles: profile.into_iter().collect(),
    };
    let words = match client::ask(layout, &request) {
        Ok(value) => serde_json::from_value::<Added>(value).map_or_else(
            |_| "The project was added.".to_owned(),
            |added| added_words(&added, several),
        ),
        Err(Failure::NotRunning) => {
            "The DevTab.Dev companion is not running: start it with `devtab start`, then add the folder again."
                .into()
        }
        Err(Failure::Said(why)) => format!("The folder was not added: {why}."),
    };
    tell(shared, words);
}

fn added_words(added: &Added, several: bool) -> String {
    let profile = added.profiles.first().filter(|_| several);
    match (added.new, added.joined.is_empty(), profile) {
        (true, _, Some(name)) => format!("The project was added to the browser profile {name}."),
        (true, _, None) => "The project was added.".to_owned(),
        (false, false, Some(name)) => {
            format!(
                "DevTab.Dev had this project already. It is in the browser profile {name} now too."
            )
        }
        (false, true, Some(name)) => {
            format!("This project is in the browser profile {name} already.")
        }
        (false, _, None) => "This project is in DevTab.Dev already.".to_owned(),
    }
}

/// When the supervisor is asked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    In(Duration),
    /// The system shows no window: the pages are not told of one until the program starts again.
    Never,
}

/// The thread for the pages: `show` shows the window for a folder that goes to the browser profile named, and gives
/// back how it ended. Ends when the system shows no window.
pub fn run(layout: &Layout, shared: &Mutex<Shared>, show: &dyn Fn(Option<String>) -> FolderAnswer) {
    while let Again::In(wait) = turn(layout, shared, show) {
        std::thread::sleep(wait);
    }
}

/// One connection, to its end.
pub fn turn(
    layout: &Layout,
    shared: &Mutex<Shared>,
    show: &dyn Fn(Option<String>) -> FolderAnswer,
) -> Again {
    let mut window = match client::FolderWindow::open(layout) {
        Ok(window) => window,
        Err(Failure::NotRunning) => return Again::In(POLL),
        Err(Failure::Said(_)) => return Again::In(OLDER_AGAIN),
    };
    while let Some(ask) = window.asked() {
        let answer = show(ask.profile);
        let heard = window.answer(&answer);
        match answer {
            FolderAnswer::NoWindow => return Again::Never,
            // The companion ended while the window was open: what the person did is not lost without a word.
            FolderAnswer::Chosen { .. } if !heard => {
                tell(
                    shared,
                    "The folder was not added: the DevTab.Dev companion stopped meanwhile. Add it again once it runs."
                        .into(),
                );
                return Again::In(POLL);
            }
            _ => {}
        }
    }
    Again::In(POLL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_says_who_asks_and_which_browser_profile_the_folder_goes_to() {
        let w = words(Asker::Menu, None);
        assert_eq!(w.button, "Add Project");
        assert_eq!(
            w.sentence,
            "Choose the folder of a git repository to add to DevTab.Dev."
        );
        let w = words(Asker::Page, Some("Work"));
        assert_eq!(w.button, "Add to Work");
        assert_eq!(
            w.sentence,
            "The DevTab.Dev page asks for a project. Choose the folder of a git repository to add to the browser \
             profile Work."
        );
        // A long name is cut on the button only.
        let long = "Clients of the northern office";
        let w = words(Asker::Page, Some(long));
        assert_eq!(w.button, "Add to Clients of the northern…");
        assert!(w.sentence.contains(long));
    }

    #[test]
    fn what_came_of_an_addition_names_the_profile_only_when_there_are_several() {
        let added = |new, joined: &[&str]| Added {
            id: "p_aaaaaaaaaa".into(),
            class: "view".into(),
            via: "terminal".into(),
            new,
            display_path: "~/secret-project".into(),
            location: None,
            changed: new,
            profiles: vec!["Work".into()],
            joined: joined.iter().map(|j| (*j).to_owned()).collect(),
        };
        for (answer, several, said) in [
            (added(true, &["Work"]), false, "The project was added."),
            (
                added(true, &["Work"]),
                true,
                "The project was added to the browser profile Work.",
            ),
            (
                added(false, &["Work"]),
                true,
                "DevTab.Dev had this project already. It is in the browser profile Work now too.",
            ),
            (
                added(false, &[]),
                true,
                "This project is in the browser profile Work already.",
            ),
            (
                added(false, &[]),
                false,
                "This project is in DevTab.Dev already.",
            ),
        ] {
            assert_eq!(added_words(&answer, several), said);
        }
    }
}
