//! Classes (§3.2) and who may change them (§3.3, §3.7) — as data and small pure functions, so that every rule
//! is tested on its own (`tests/policy.rs`: class × method × channel).
//!
//! - **view** reads; **mine** may also write (the methods that do come in later versions).
//! - The person's terminal, in the project's folder (or inside it), needs no window: the command is the consent.
//!   For another folder, a raise needs the window — on a terminal without a window, the person types the folder's
//!   name; without a terminal it is refused (S2: a process that is not the person may run `devtab` too).
//! - Inside a writable trusted folder, adding and raising need no window, from the terminal and from the page —
//!   except, for the page, a folder inside another added project or whose `.git` is a file (S5).
//! - The page never decides alone: outside trusted folders its requests need the companion's window.
//! - Lowering (read-only, remove, untrust, a read-only folder) needs nothing, from anywhere.

use crate::config::{LocationEntry, ProjectEntry};
use crate::policy::locations;
use devtab_companion_api::methods::{LocationMode, ProjectClass, Via};
use devtab_companion_api::schema::Scope;

/// Where a request comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// `devtab`, for its current folder or a folder inside it.
    TerminalCwd,
    /// `devtab`, for another folder (or a project named by id from elsewhere).
    TerminalOther,
    /// The extension's page.
    Browser,
}

impl Channel {
    /// The channel's name in the journal (`by`).
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::TerminalCwd => "terminal-cwd",
            Channel::TerminalOther => "terminal-other",
            Channel::Browser => "browser",
        }
    }

    /// The channel of a terminal request for `target`, given the caller's current folder (from the system). A
    /// current folder that is the home folder or above it says nothing about which project is meant, so it is
    /// never "this folder" (otherwise every project under the home folder would be).
    pub fn terminal_for(
        target: &std::path::Path,
        cwd: Option<&std::path::Path>,
        home: &std::path::Path,
    ) -> Channel {
        match cwd {
            Some(cwd) if target.starts_with(cwd) && !home.starts_with(cwd) => Channel::TerminalCwd,
            _ => Channel::TerminalOther,
        }
    }
}

/// What a request needs before it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Done at once.
    Direct,
    /// Only after the person confirms (the companion's window, or the terminal).
    Confirm,
}

/// Facts about a root that make the page's request go through the window even inside a trusted folder (S5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RootFacts {
    /// The root lies inside another added project.
    pub nested: bool,
    /// The root's `.git` is a file (a worktree).
    pub git_file: bool,
}

impl RootFacts {
    fn special(self) -> bool {
        self.nested || self.git_file
    }
}

/// Adding a project (its class then follows from where it lies).
pub fn add_needs(channel: Channel, location: Option<LocationMode>, facts: RootFacts) -> Need {
    match channel {
        Channel::TerminalCwd | Channel::TerminalOther => Need::Direct,
        Channel::Browser if location.is_some() && !facts.special() => Need::Direct,
        Channel::Browser => Need::Confirm,
    }
}

/// Making a project writable. `person` — the person made it read-only (a folder does not raise it again).
pub fn write_needs(
    channel: Channel,
    location: Option<LocationMode>,
    person: bool,
    facts: RootFacts,
) -> Need {
    let in_writable = location == Some(LocationMode::Write) && !person;
    match channel {
        Channel::TerminalCwd => Need::Direct,
        Channel::TerminalOther if in_writable => Need::Direct,
        Channel::Browser if in_writable && !facts.special() => Need::Direct,
        Channel::TerminalOther | Channel::Browser => Need::Confirm,
    }
}

/// Trusting a folder, or making a trusted folder writable (`raises`); the page never can (there is no method).
/// Naming, renaming and making a folder read-only lower nothing and need nothing.
pub fn trust_needs(channel: Channel, raises: bool) -> Option<Need> {
    match channel {
        Channel::Browser => None,
        Channel::TerminalOther if raises => Some(Need::Confirm),
        Channel::TerminalCwd | Channel::TerminalOther => Some(Need::Direct),
    }
}

/// Whether a method of the given scope may be called for a project of the given class.
pub fn method_allowed(scope: Scope, class: ProjectClass) -> bool {
    match scope {
        // An open file's mode is checked by the dispatcher (`api::open_files`), not by a project's class; so is the
        // terminal's position (`api::refused_by_terminal`): a terminal opens in a project of either class (D79).
        Scope::Companion
        | Scope::AnyProject
        | Scope::File
        | Scope::EditFile
        | Scope::TerminalWatch
        | Scope::TerminalInput
        | Scope::TerminalSwitch => true,
        Scope::MineProject => class == ProjectClass::Mine,
    }
}

/// A project's class as it is now, and how it got it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective<'a> {
    pub class: ProjectClass,
    pub via: Via,
    /// The trusted folder the project lies in (whatever its class came from).
    pub location: Option<&'a LocationEntry>,
}

/// The class of a stored project: what the person granted it, else what the trusted folder it lies in gives.
pub fn effective<'a>(entry: &ProjectEntry, locations: &'a [LocationEntry]) -> Effective<'a> {
    let location = locations::containing(locations, &entry.root);
    let (class, via) = match (entry.class, entry.via, location.map(|l| l.mode)) {
        (ProjectClass::Mine, via, _) => (ProjectClass::Mine, via),
        (ProjectClass::View, Via::Person, _) => (ProjectClass::View, Via::Person),
        (ProjectClass::View, _, Some(LocationMode::Write)) => (ProjectClass::Mine, Via::Location),
        (ProjectClass::View, _, Some(LocationMode::ReadOnly)) => {
            (ProjectClass::View, Via::Location)
        }
        (ProjectClass::View, via, None) => (ProjectClass::View, via),
    };
    Effective {
        class,
        via,
        location,
    }
}

/// Whether a project is writable only through the trusted folder `location` (removing or lowering that folder
/// makes it read-only).
pub fn mine_through(entry: &ProjectEntry, locations: &[LocationEntry], location: &str) -> bool {
    let e = effective(entry, locations);
    e.class == ProjectClass::Mine
        && e.via == Via::Location
        && e.location.is_some_and(|l| l.id == location)
}

pub fn class_name(class: ProjectClass) -> &'static str {
    match class {
        ProjectClass::View => "view",
        ProjectClass::Mine => "mine",
    }
}

pub fn via_name(via: Via) -> &'static str {
    match via {
        Via::Terminal => "terminal",
        Via::Dialog => "dialog",
        Via::Location => "location",
        Via::Person => "person",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Channel; 3] = [
        Channel::TerminalCwd,
        Channel::TerminalOther,
        Channel::Browser,
    ];

    #[test]
    fn adding_from_the_terminal_never_needs_a_window_and_the_page_needs_one_outside_folders() {
        for channel in [Channel::TerminalCwd, Channel::TerminalOther] {
            assert_eq!(add_needs(channel, None, RootFacts::default()), Need::Direct);
        }
        assert_eq!(
            add_needs(Channel::Browser, None, RootFacts::default()),
            Need::Confirm
        );
        for mode in [LocationMode::Write, LocationMode::ReadOnly] {
            assert_eq!(
                add_needs(Channel::Browser, Some(mode), RootFacts::default()),
                Need::Direct
            );
            for facts in [
                RootFacts {
                    nested: true,
                    git_file: false,
                },
                RootFacts {
                    nested: false,
                    git_file: true,
                },
            ] {
                assert_eq!(
                    add_needs(Channel::Browser, Some(mode), facts),
                    Need::Confirm
                );
                assert_eq!(
                    add_needs(Channel::TerminalOther, Some(mode), facts),
                    Need::Direct
                );
            }
        }
    }

    #[test]
    fn writing_needs_the_current_folder_or_a_writable_folder_or_a_window() {
        let plain = RootFacts::default();
        let nested = RootFacts {
            nested: true,
            git_file: false,
        };
        assert_eq!(
            write_needs(Channel::TerminalCwd, None, true, nested),
            Need::Direct
        );
        assert_eq!(
            write_needs(Channel::TerminalOther, None, false, plain),
            Need::Confirm
        );
        assert_eq!(
            write_needs(Channel::Browser, None, false, plain),
            Need::Confirm
        );
        for channel in [Channel::TerminalOther, Channel::Browser] {
            assert_eq!(
                write_needs(channel, Some(LocationMode::Write), false, plain),
                Need::Direct
            );
            assert_eq!(
                write_needs(channel, Some(LocationMode::ReadOnly), false, plain),
                Need::Confirm,
                "a read-only folder vouches for nothing"
            );
            assert_eq!(
                write_needs(channel, Some(LocationMode::Write), true, plain),
                Need::Confirm,
                "the person's read-only stays until they say otherwise"
            );
        }
        assert_eq!(
            write_needs(Channel::Browser, Some(LocationMode::Write), false, nested),
            Need::Confirm
        );
        assert_eq!(
            write_needs(
                Channel::TerminalOther,
                Some(LocationMode::Write),
                false,
                nested
            ),
            Need::Direct
        );
    }

    #[test]
    fn only_the_terminal_trusts_and_only_its_own_folder_without_asking() {
        assert_eq!(trust_needs(Channel::Browser, true), None);
        assert_eq!(trust_needs(Channel::Browser, false), None);
        assert_eq!(trust_needs(Channel::TerminalCwd, true), Some(Need::Direct));
        assert_eq!(
            trust_needs(Channel::TerminalOther, true),
            Some(Need::Confirm)
        );
        assert_eq!(
            trust_needs(Channel::TerminalOther, false),
            Some(Need::Direct)
        );
        for c in ALL {
            assert!(method_allowed(Scope::AnyProject, ProjectClass::View));
            assert!(
                !method_allowed(Scope::MineProject, ProjectClass::View),
                "{c:?}"
            );
            assert!(method_allowed(Scope::MineProject, ProjectClass::Mine));
        }
    }

    #[test]
    fn the_terminal_channel_follows_the_current_folder() {
        use std::path::Path;
        let home = Path::new("/h/me");
        let p = Path::new("/h/me/w/app/sub");
        assert_eq!(
            Channel::terminal_for(p, Some(Path::new("/h/me/w/app")), home),
            Channel::TerminalCwd
        );
        assert_eq!(
            Channel::terminal_for(p, Some(Path::new("/h/me/w/other")), home),
            Channel::TerminalOther
        );
        assert_eq!(
            Channel::terminal_for(
                Path::new("/h/me/w/application"),
                Some(Path::new("/h/me/w/app")),
                home
            ),
            Channel::TerminalOther,
            "a prefix of the name is not the folder"
        );
        assert_eq!(Channel::terminal_for(p, None, home), Channel::TerminalOther);
        for broad in ["/h/me", "/h", "/"] {
            assert_eq!(
                Channel::terminal_for(p, Some(Path::new(broad)), home),
                Channel::TerminalOther,
                "{broad} is not a project's folder"
            );
        }
    }
}
