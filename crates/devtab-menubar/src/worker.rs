//! The thread that talks to the supervisor, so that the menu never waits for it: every [`POLL`] it asks `menu-bar`
//! (the state, and the messages to post), and it does the choices the main thread sends it. What it learns goes
//! into [`Shared`], which the main thread looks at.

use crate::client::{self, Failure};
use crate::model::{Action, Link};
use devtab_companion_api::admin::{AdminRequest, MenuBarState, Notice};
use devtab_companion_api::layout::Layout;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How often the supervisor is asked.
pub const POLL: Duration = Duration::from_secs(3);

/// What the worker found, for the main thread.
#[derive(Debug)]
pub struct Shared {
    pub link: Link,
    /// Notifications to post, oldest first: the supervisor's messages, and what went wrong with a choice.
    pub notices: Vec<Notice>,
    /// Quit was chosen and done: the program ends.
    pub quit: bool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            link: Link::Starting,
            notices: Vec::new(),
            quit: false,
        }
    }
}

/// The shared state, also after a thread panicked while holding it.
pub fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(shared: &Mutex<Shared>, body: String) {
    lock(shared).notices.push(Notice {
        title: "DevTab.Dev".into(),
        body,
    });
}

/// Asks the state once and keeps it, with the messages to post.
pub fn refresh(layout: &Layout, shared: &Mutex<Shared>) {
    let link = match client::ask(layout, &AdminRequest::MenuBar) {
        Ok(value) => match serde_json::from_value::<MenuBarState>(value) {
            Ok(mut state) => {
                let notices = std::mem::take(&mut state.notices);
                lock(shared).notices.extend(notices);
                Link::Connected(state)
            }
            Err(_) => Link::Failed(
                "its answer was not understood; is it the same version? (`devtab about`)".into(),
            ),
        },
        Err(Failure::NotRunning) => Link::NotRunning,
        Err(Failure::Said(message)) => Link::Failed(message),
    };
    lock(shared).link = link;
}

/// Does a choice the supervisor carries out, as `devtab` would; what went wrong becomes a notification.
pub fn act(layout: &Layout, shared: &Mutex<Shared>, action: Action) {
    let request = match action {
        Action::OpenPage => AdminRequest::BrowserOpen,
        Action::Pause => AdminRequest::Pause,
        Action::Resume => AdminRequest::Resume,
        Action::Quit => AdminRequest::Stop,
        // The program's own; never sent here.
        Action::OpenLogs | Action::About => return,
    };
    match client::ask(layout, &request) {
        Ok(_) => {}
        // Quit with the companion already stopped: only the menu bar ends.
        Err(Failure::NotRunning) if action == Action::Quit => {}
        Err(Failure::NotRunning) => {
            tell(
                shared,
                "The DevTab.Dev companion is not running: start it with `devtab start`.".into(),
            );
        }
        Err(Failure::Said(message)) => tell(shared, message),
    }
    if action == Action::Quit {
        lock(shared).quit = true;
    }
}

/// The worker's loop: a choice as soon as it comes, the state after it and every [`POLL`]. Ends when the main
/// thread drops its sender, or after Quit.
pub fn run(layout: &Layout, choices: &Receiver<Action>, shared: &Arc<Mutex<Shared>>) {
    loop {
        refresh(layout, shared);
        match choices.recv_timeout(POLL) {
            Ok(action) => {
                act(layout, shared, action);
                if lock(shared).quit {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_supervisor_the_state_is_not_running_and_a_choice_says_how_to_start_it() {
        let home = std::env::temp_dir().join(format!("dtmb-worker-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        refresh(&layout, &shared);
        assert_eq!(lock(&shared).link, Link::NotRunning);
        act(&layout, &shared, Action::Pause);
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
        assert!(!lock(&shared).quit);
        // Quit still ends the menu bar, and says nothing.
        act(&layout, &shared, Action::Quit);
        assert!(lock(&shared).quit);
        assert!(lock(&shared).notices.is_empty());
    }
}
