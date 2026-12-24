//! What the menu shows, from what the supervisor answered: the lines of state (never a project's name or a path),
//! whether the icon is lit, which of "Pause Writing" and "Resume Writing" is offered, the terminal's line and the
//! positions it can be moved to, the end of its sessions and the submenu of sessions without a view (each item a
//! `devtab terminal` command). Words only, no system calls,
//! so that it is tested on its own. "Open File…", "New Scratch", "Add Project…" and "Settings…" are only in the menu of
//! the GPUI implementation, the one with windows and shortcuts (D57, D58); the alternative (`appkit`) one shows the menu
//! it always had.

use devtab_companion_api::admin::{LostAfter, MenuBarState, TerminalLine, TerminalPosition};
use devtab_companion_api::links::Links;
use devtab_companion_api::updates::{UpdateChecked, UpdateLine, UpdateMode};

/// What the last asking found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Not asked yet.
    Starting,
    /// The supervisor answered.
    Connected(MenuBarState),
    /// Nothing listens on its socket.
    NotRunning,
    /// It answered, but not with the state: its sentence.
    Failed(String),
}

/// A choice of the menu. The ones the supervisor does are sent to it as `devtab` would; the logs folder, the
/// about panel, the settings window and the product's links (opened in the browser, as `devtab about` prints them)
/// are the program's own. "Open File…" asks the system's window for a file and
/// sends what the person chose as `devtab open` does; "New Scratch…" opens the program's window to choose the
/// scratch's language and sends what `devtab scratch new --language` sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenPage,
    OpenFile,
    NewScratch,
    /// `devtab add`, of the folder the person chooses in the system's window.
    AddProject,
    /// The submenu "Add Project To", instead of [`Action::AddProject`] when the companion knows several browser
    /// profiles: its choices are [`Shown::add_to`]; never sent.
    AddProjectTo,
    Pause,
    Resume,
    /// `devtab terminal allow`.
    TerminalAllow,
    /// `devtab terminal watch`.
    TerminalWatch,
    /// `devtab terminal off`.
    TerminalOff,
    /// `devtab terminal end --page`.
    TerminalEndPage,
    /// `devtab terminal end --without-view`.
    TerminalEndWithoutView,
    /// The submenu "End Sessions Without a View After": its choices are [`Shown::lost_after`]; never sent.
    TerminalLostAfterMenu,
    /// `devtab terminal lost-after <after>`.
    TerminalLostAfter(LostAfter),
    /// `devtab update --check`; what it found comes back as a notification.
    CheckForUpdates,
    /// `devtab update`: "Restart to Update to X" (the mode `auto`) or "Update to X…" (the others); its words are
    /// [`Shown::update_label`].
    UpdateNow,
    /// The submenu "Updates": its choices are [`Shown::updates`]; never sent.
    UpdatesMenu,
    /// `devtab update mode <mode>`.
    UpdateMode(UpdateMode),
    /// `devtab update source github`, or `auto` when it is GitHub already.
    PreferGithub,
    OpenLogs,
    /// The product's site, in the browser (`devtab about` prints it); there while the build has its address.
    Website,
    /// The companion's source on GitHub, the same.
    Source,
    /// Where a problem is reported, the same.
    ReportProblem,
    About,
    Settings,
    Quit,
}

impl Action {
    /// Every choice.
    pub const ALL: [Action; 33] = [
        Action::OpenPage,
        Action::OpenFile,
        Action::NewScratch,
        Action::AddProject,
        Action::AddProjectTo,
        Action::Pause,
        Action::Resume,
        Action::TerminalAllow,
        Action::TerminalWatch,
        Action::TerminalOff,
        Action::TerminalEndPage,
        Action::TerminalEndWithoutView,
        Action::TerminalLostAfterMenu,
        Action::TerminalLostAfter(LostAfter::Minutes15),
        Action::TerminalLostAfter(LostAfter::Hour1),
        Action::TerminalLostAfter(LostAfter::Hours8),
        Action::TerminalLostAfter(LostAfter::Hours24),
        Action::TerminalLostAfter(LostAfter::Week1),
        Action::TerminalLostAfter(LostAfter::Never),
        Action::CheckForUpdates,
        Action::UpdateNow,
        Action::UpdatesMenu,
        Action::UpdateMode(UpdateMode::Auto),
        Action::UpdateMode(UpdateMode::Notify),
        Action::UpdateMode(UpdateMode::Off),
        Action::PreferGithub,
        Action::OpenLogs,
        Action::Website,
        Action::Source,
        Action::ReportProblem,
        Action::About,
        Action::Settings,
        Action::Quit,
    ];

    /// The menu item's id.
    pub fn id(self) -> &'static str {
        match self {
            Action::OpenPage => "open-page",
            Action::OpenFile => "open-file",
            Action::NewScratch => "new-scratch",
            Action::AddProject => "add-project",
            Action::AddProjectTo => "add-project-to",
            Action::Pause => "pause",
            Action::Resume => "resume",
            Action::TerminalAllow => "terminal-allow",
            Action::TerminalWatch => "terminal-watch",
            Action::TerminalOff => "terminal-off",
            Action::TerminalEndPage => "terminal-end-page",
            Action::TerminalEndWithoutView => "terminal-end-without-view",
            Action::TerminalLostAfterMenu => "terminal-lost-after",
            Action::TerminalLostAfter(after) => match after {
                LostAfter::Minutes15 => "terminal-lost-after-15m",
                LostAfter::Hour1 => "terminal-lost-after-1h",
                LostAfter::Hours8 => "terminal-lost-after-8h",
                LostAfter::Hours24 => "terminal-lost-after-24h",
                LostAfter::Week1 => "terminal-lost-after-1w",
                LostAfter::Never => "terminal-lost-after-never",
            },
            Action::CheckForUpdates => "update-check",
            Action::UpdateNow => "update-now",
            Action::UpdatesMenu => "updates",
            Action::UpdateMode(mode) => match mode {
                UpdateMode::Auto => "update-mode-auto",
                UpdateMode::Notify => "update-mode-notify",
                UpdateMode::Off => "update-mode-off",
            },
            Action::PreferGithub => "update-prefer-github",
            Action::OpenLogs => "open-logs",
            Action::Website => "website",
            Action::Source => "source",
            Action::ReportProblem => "report-problem",
            Action::About => "about",
            Action::Settings => "settings",
            Action::Quit => "quit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// The address a link's choice opens in the browser, from the build's links; `None` for every other choice.
    pub fn url(self, links: &Links) -> Option<&'static str> {
        match self {
            Action::Website => links.site,
            Action::Source => links.source,
            Action::ReportProblem => links.issues,
            _ => None,
        }
    }

    /// The menu item's words.
    pub fn label(self) -> &'static str {
        match self {
            Action::OpenPage => "Open DevTab.Dev",
            Action::OpenFile => "Open File…",
            Action::NewScratch => "New Scratch…",
            Action::AddProject => "Add Project…",
            Action::AddProjectTo => "Add Project To",
            Action::Pause => "Pause Writing",
            Action::Resume => "Resume Writing",
            Action::TerminalAllow => "Allow the Terminal",
            Action::TerminalWatch => "Terminal: Watch Only",
            Action::TerminalOff => "Turn the Terminal Off",
            Action::TerminalEndPage => "End Page Sessions",
            Action::TerminalEndWithoutView => "End Sessions Without a View",
            Action::TerminalLostAfterMenu => "End Sessions Without a View After",
            Action::TerminalLostAfter(after) => after.label(),
            Action::CheckForUpdates => "Check for Updates…",
            Action::UpdateNow => "Update Now…",
            Action::UpdatesMenu => "Updates",
            Action::UpdateMode(mode) => match mode {
                UpdateMode::Auto => "Install Updates Automatically",
                UpdateMode::Notify => "Only Tell Me About Updates",
                UpdateMode::Off => "Do Not Check by Itself",
            },
            Action::PreferGithub => "Prefer GitHub",
            Action::OpenLogs => "Open Logs Folder",
            Action::Website => "Website",
            Action::Source => "Source on GitHub",
            Action::ReportProblem => "Report a Problem",
            Action::About => "About DevTab.Dev Companion",
            Action::Settings => "Settings…",
            Action::Quit => "Quit DevTab.Dev Companion",
        }
    }
}

/// What a click on the menu names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    Choice(Action),
    /// "Add Project To": the browser profile's id.
    AddTo(String),
}

const ADD_TO: &str = "add-project-to:";

impl Click {
    pub fn from_id(id: &str) -> Option<Self> {
        match id.strip_prefix(ADD_TO) {
            Some(profile) => Some(Click::AddTo(profile.to_owned())),
            None => Action::from_id(id).map(Click::Choice),
        }
    }
}

/// A browser profile of the submenu "Add Project To".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddTo {
    pub profile: String,
    pub name: String,
    /// The one `devtab add` uses when none is named: marked.
    pub marked: bool,
}

impl AddTo {
    /// The menu item's id.
    pub fn id(&self) -> String {
        format!("{ADD_TO}{}", self.profile)
    }

    /// The menu item's words: the person's own name, in which `&` marks no key.
    pub fn label(&self) -> String {
        format!("{}…", self.name.replace('&', "&&"))
    }
}

/// The menu as it should look now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The lines of state at the top, shown greyed (they are not choices).
    pub lines: Vec<String>,
    /// The icon is lit: the supervisor answers. Otherwise it is dimmed.
    pub connected: bool,
    /// The choices, in order, each with whether it can be chosen now; `None` is a separator.
    /// [`Action::TerminalLostAfterMenu`] is the submenu of [`Shown::lost_after`].
    pub items: Vec<Option<(Action, bool)>>,
    /// The browser profiles of the submenu "Add Project To"; empty without the submenu.
    pub add_to: Vec<AddTo>,
    /// The choices of the submenu "End Sessions Without a View After", each with whether it is the setting now
    /// (marked); empty without the submenu.
    pub lost_after: Vec<(Action, bool)>,
    /// The choices of the submenu "Updates", each with whether it is the setting now (marked): the three modes,
    /// then "Prefer GitHub" (after a separator); empty without the submenu.
    pub updates: Vec<(Action, bool)>,
    /// The words of [`Action::UpdateNow`] while it is there.
    pub update_label: Option<String>,
    /// The icon's tooltip.
    pub tooltip: String,
}

impl Shown {
    /// The words of a choice: its own, or for [`Action::UpdateNow`] the version's.
    pub fn label(&self, action: Action) -> String {
        match (action, &self.update_label) {
            (Action::UpdateNow, Some(label)) => label.clone(),
            _ => action.label().to_owned(),
        }
    }
}

/// The update's item of the menu for what the supervisor says, with whether it can be chosen; `None` while no newer
/// version is known. A choice that cannot be made says why in its words.
pub fn update_item(u: &UpdateLine) -> Option<(String, bool)> {
    let version = u.version.as_deref()?;
    let state = u.state.as_deref()?;
    if u.never.is_some() {
        return Some((format!("{version} Is Available: Install It by Hand"), false));
    }
    Some(match (state, u.mode) {
        ("installing", _) => (format!("Updating to {version}…"), false),
        ("downloading", _) => (format!("Downloading {version}…"), false),
        ("ready", UpdateMode::Auto) => match u.waits_for.filter(|w| !w.is_empty()) {
            Some(waits) => (
                format!(
                    "Restart to Update to {version} (waits for {})",
                    waits.words()
                ),
                false,
            ),
            None => (format!("Restart to Update to {version}"), true),
        },
        _ => (format!("Update to {version}…"), true),
    })
}

/// The update's part of the menu: "Check for Updates…", the update's item while a newer version is known, the
/// submenu "Updates"; the submenu's choices with the setting marked; the update item's words.
type UpdatePart = (
    Vec<Option<(Action, bool)>>,
    Vec<(Action, bool)>,
    Option<String>,
);

fn update_of(link: &Link) -> UpdatePart {
    match link {
        Link::Connected(s) => s.update.as_deref().map_or_default(update_part),
        _ => UpdatePart::default(),
    }
}

fn update_part(u: &UpdateLine) -> UpdatePart {
    let mut items = vec![Some((Action::CheckForUpdates, true))];
    let mut label = None;
    if let Some((words, enabled)) = update_item(u) {
        items.push(Some((Action::UpdateNow, enabled)));
        label = Some(words);
    }
    items.push(Some((Action::UpdatesMenu, true)));
    let mut choices: Vec<(Action, bool)> = UpdateMode::ALL
        .into_iter()
        .map(|mode| (Action::UpdateMode(mode), mode == u.mode))
        .collect();
    choices.push((Action::PreferGithub, u.prefer_github));
    (items, choices, label)
}

/// The notification after "Check for Updates…", for the mode `mode`.
pub fn checked_words(checked: &UpdateChecked, mode: UpdateMode) -> String {
    match (checked.verdict.as_str(), checked.version.as_deref()) {
        ("newer", Some(v)) => match (&checked.never_words, mode) {
            (Some(never), _) => format!("DevTab.Dev Companion {v} is available. {never}."),
            (None, UpdateMode::Auto) => format!(
                "DevTab.Dev Companion {v} is available. It installs itself when no terminal session is busy."
            ),
            (None, _) => format!(
                "DevTab.Dev Companion {v} is available. Choose \"Update to {v}…\" to install it."
            ),
        },
        ("nothing-newer", _) => format!(
            "DevTab.Dev Companion {} is the newest version.",
            checked.running
        ),
        ("refused", _) => format!(
            "This companion does not check for updates: {}.",
            checked.refusal_words.as_deref().unwrap_or("it cannot")
        ),
        _ => "Could not check for updates: no update source answered. Try again later.".to_owned(),
    }
}

fn pages(n: usize) -> String {
    match n {
        0 => "No page connected".into(),
        1 => "1 page connected".into(),
        n => format!("{n} pages connected"),
    }
}

/// How long ago, in words: "just now", "for 5 min", "for 2 h".
fn ago(since_ms: u64, now_ms: u64) -> String {
    let minutes = now_ms.saturating_sub(since_ms) / 60_000;
    match minutes {
        0 => "just now".into(),
        m if m < 120 => format!("for {m} min"),
        m => format!("for {} h", m / 60),
    }
}

/// The menu for what the last asking found, at `now_ms` (milliseconds since the epoch); `windows`: the
/// implementation has windows, so "Open File…", "New Scratch", "Add Project…" and "Settings…" are offered. The product's links are
/// this build's ([`shown_with`]).
pub fn shown(link: &Link, now_ms: u64, windows: bool) -> Shown {
    shown_with(link, now_ms, windows, &Links::built())
}

/// [`shown`] with the product's links given: "Website", "Source on GitHub" and "Report a Problem", a group of their
/// own after "Open Logs Folder", each there while `product` has its address; without any, no group.
pub fn shown_with(link: &Link, now_ms: u64, windows: bool, product: &Links) -> Shown {
    let mut lines = Vec::new();
    let mut paused = false;
    let connected = matches!(link, Link::Connected(_));
    match link {
        Link::Starting => lines.push("DevTab.Dev companion: looking…".to_owned()),
        Link::Connected(s) => {
            lines.push(format!("DevTab.Dev companion {} is running", s.companion));
            lines.push(match s.server_state.as_str() {
                "running" => "Server running".to_owned(),
                "restarting" => "Server restarting".to_owned(),
                other => format!("Server {other}: run `devtab doctor`"),
            });
            lines.push(pages(s.browser_connections));
            if let Some(t) = &s.terminal {
                lines.push(t.words());
            }
            if let Some(p) = &s.paused {
                paused = true;
                let by = if p.by == "browser" {
                    "by the page"
                } else {
                    "by you"
                };
                lines.push(format!("Writing paused {by}, {}", ago(p.since_ms, now_ms)));
            }
            match s.problems {
                0 => {}
                1 => lines.push("1 problem: run `devtab doctor`".to_owned()),
                n => lines.push(format!("{n} problems: run `devtab doctor`")),
            }
        }
        Link::NotRunning => {
            lines.push("DevTab.Dev companion is not running".to_owned());
            lines.push("Start it with `devtab start`".to_owned());
        }
        Link::Failed(message) => {
            lines.push("DevTab.Dev companion does not answer the menu bar".to_owned());
            lines.push(message.clone());
        }
    }
    let pause = if paused {
        Action::Resume
    } else {
        Action::Pause
    };
    let terminal = match link {
        Link::Connected(s) => s.terminal.as_ref(),
        _ => None,
    };
    // A choice this implementation does not offer leaves no gap.
    let mut items = vec![None, Some((Action::OpenPage, connected))];
    if windows {
        items.push(Some((Action::OpenFile, connected)));
        items.push(Some((Action::NewScratch, connected)));
    }
    let add_to = if windows { add_to(link) } else { Vec::new() };
    if windows {
        items.push(Some((
            if add_to.is_empty() {
                Action::AddProject
            } else {
                Action::AddProjectTo
            },
            connected,
        )));
    }
    items.push(Some((pause, connected)));
    let mut lost_after = Vec::new();
    if let Some(t) = terminal {
        items.extend(terminal_items(t).into_iter().map(Some));
        // An older supervisor does not say the setting: no submenu.
        if let Some(now) = t.lost_after {
            items.push(Some((Action::TerminalLostAfterMenu, true)));
            lost_after = LostAfter::ALL
                .into_iter()
                .map(|a| (Action::TerminalLostAfter(a), a == now))
                .collect();
        }
    }
    let (update_items, updates, update_label) = update_of(link);
    items.extend(update_items);
    items.push(Some((Action::OpenLogs, true)));
    items.push(None);
    items.extend(link_items(product));
    if windows {
        items.push(Some((Action::Settings, true)));
    }
    items.push(Some((Action::About, true)));
    items.push(Some((Action::Quit, true)));
    Shown {
        lines,
        connected,
        items,
        add_to,
        lost_after,
        updates,
        update_label,
        tooltip: tooltip(link),
    }
}

/// The words over the icon.
fn tooltip(link: &Link) -> String {
    let Link::Connected(s) = link else {
        return "DevTab.Dev: the companion is not running".to_owned();
    };
    match &s.terminal {
        Some(t) if t.position == TerminalPosition::Allow && t.page_sessions > 0 => format!(
            "DevTab.Dev: terminal allowed, {} page session{}",
            t.page_sessions,
            if t.page_sessions == 1 { "" } else { "s" }
        ),
        _ if s.paused.is_some() => "DevTab.Dev: writing paused".to_owned(),
        _ => "DevTab.Dev".to_owned(),
    }
}

/// The browser profiles to choose from, when the supervisor names several.
fn add_to(link: &Link) -> Vec<AddTo> {
    match link {
        Link::Connected(s) if s.profiles.len() > 1 => s
            .profiles
            .iter()
            .map(|p| AddTo {
                profile: p.id.clone(),
                name: p.name.clone(),
                marked: p.target,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The product's links that `product` has, as a group of items with its separator after it; none: no group.
fn link_items(product: &Links) -> Vec<Option<(Action, bool)>> {
    let mut items: Vec<_> = [Action::Website, Action::Source, Action::ReportProblem]
        .into_iter()
        .filter(|a| a.url(product).is_some())
        .map(|a| Some((a, true)))
        .collect();
    if !items.is_empty() {
        items.push(None);
    }
    items
}

/// The terminal's items: the positions it can be moved to (the one it is in is the line of state, not an item),
/// "End Page Sessions", there while the terminal is on or the page has sessions, and active only while it has, and
/// "End Sessions Without a View" the same for the page's sessions that no page shows.
fn terminal_items(t: &TerminalLine) -> Vec<(Action, bool)> {
    let mut items: Vec<(Action, bool)> = [
        (TerminalPosition::Allow, Action::TerminalAllow),
        (TerminalPosition::Watch, Action::TerminalWatch),
        (TerminalPosition::Off, Action::TerminalOff),
    ]
    .into_iter()
    .filter(|(position, _)| *position != t.position)
    .map(|(_, action)| (action, true))
    .collect();
    if t.position != TerminalPosition::Off || t.page_sessions > 0 {
        items.push((Action::TerminalEndPage, t.page_sessions > 0));
    }
    if t.position != TerminalPosition::Off || t.without_view > 0 {
        items.push((Action::TerminalEndWithoutView, t.without_view > 0));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_companion_api::admin::{MenuBarProfile, PausedLine};

    /// The menu of a build without the product's links, whatever this test build was given.
    fn shown(link: &Link, now_ms: u64, windows: bool) -> Shown {
        shown_with(link, now_ms, windows, &Links::default())
    }

    fn state() -> MenuBarState {
        MenuBarState {
            companion: "0.1.0".into(),
            server_state: "running".into(),
            browser_connections: 1,
            paused: None,
            problems: 0,
            notices: Vec::new(),
            terminal: None,
            update: None,
            profiles: Vec::new(),
        }
    }

    fn with_terminal(
        position: TerminalPosition,
        sessions: u32,
        page_sessions: u32,
    ) -> MenuBarState {
        MenuBarState {
            terminal: Some(TerminalLine {
                position,
                sessions,
                page_sessions,
                without_view: 0,
                lost_after: None,
            }),
            ..state()
        }
    }

    fn with_lost(
        position: TerminalPosition,
        sessions: u32,
        page_sessions: u32,
        without_view: u32,
        lost_after: LostAfter,
    ) -> MenuBarState {
        MenuBarState {
            terminal: Some(TerminalLine {
                position,
                sessions,
                page_sessions,
                without_view,
                lost_after: Some(lost_after),
            }),
            ..state()
        }
    }

    /// The terminal's items, in order, with whether each can be chosen.
    fn terminal_items_of(s: &Shown) -> Vec<(&'static str, bool)> {
        s.items
            .iter()
            .flatten()
            .filter(|(a, _)| {
                matches!(
                    a,
                    Action::TerminalAllow
                        | Action::TerminalWatch
                        | Action::TerminalOff
                        | Action::TerminalEndPage
                )
            })
            .map(|(a, enabled)| (a.label(), *enabled))
            .collect()
    }

    #[test]
    fn menu_lines() {
        let line = |st: MenuBarState| {
            shown(&Link::Connected(st), 0, false)
                .lines
                .into_iter()
                .filter(|l| l.starts_with("Terminal"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            line(with_terminal(TerminalPosition::Allow, 2, 1)),
            ["Terminal: allowed · 2 sessions (1 from the page)"]
        );
        assert_eq!(
            line(with_terminal(TerminalPosition::Watch, 1, 0)),
            ["Terminal: watch only · 1 session"]
        );
        assert_eq!(
            line(with_terminal(TerminalPosition::Off, 0, 0)),
            ["Terminal: off"]
        );
        assert!(line(state()).is_empty());
        // After the line of pages.
        let s = shown(
            &Link::Connected(with_terminal(TerminalPosition::Off, 0, 0)),
            0,
            false,
        );
        assert_eq!(s.lines[2], "1 page connected");
        assert_eq!(s.lines[3], "Terminal: off");
    }

    #[test]
    fn menu_lines_of_sessions_without_a_view() {
        for windows in [false, true] {
            let s = shown(
                &Link::Connected(with_lost(
                    TerminalPosition::Allow,
                    4,
                    3,
                    2,
                    LostAfter::Hours24,
                )),
                0,
                windows,
            );
            assert!(
                s.lines.contains(
                    &"Terminal: allowed · 4 sessions (3 from the page) · 2 without a view".into()
                ),
                "{:?}",
                s.lines
            );
            let items: Vec<(Action, bool)> = s.items.iter().flatten().copied().collect();
            assert!(items.contains(&(Action::TerminalEndWithoutView, true)));
            // The submenu comes right after it, its choice now marked.
            let at = items
                .iter()
                .position(|i| i.0 == Action::TerminalEndWithoutView)
                .unwrap();
            assert_eq!(items[at + 1], (Action::TerminalLostAfterMenu, true));
            assert_eq!(
                s.lost_after
                    .iter()
                    .map(|(a, marked)| (a.label(), *marked))
                    .collect::<Vec<_>>(),
                [
                    ("15 Minutes", false),
                    ("1 Hour", false),
                    ("8 Hours", false),
                    ("24 Hours", true),
                    ("1 Week", false),
                    ("Never", false)
                ]
            );
        }
        // None without a view: the item is there and not active; in `off` with none, not there.
        let items = |st: MenuBarState| -> Vec<(Action, bool)> {
            shown(&Link::Connected(st), 0, false)
                .items
                .into_iter()
                .flatten()
                .collect()
        };
        assert!(
            items(with_lost(
                TerminalPosition::Watch,
                1,
                1,
                0,
                LostAfter::Never
            ))
            .contains(&(Action::TerminalEndWithoutView, false))
        );
        let off = items(with_lost(TerminalPosition::Off, 0, 0, 0, LostAfter::Hour1));
        assert!(!off.iter().any(|i| i.0 == Action::TerminalEndWithoutView));
        assert!(off.contains(&(Action::TerminalLostAfterMenu, true)));
        // An older supervisor: no submenu.
        let older = shown(
            &Link::Connected(with_terminal(TerminalPosition::Allow, 1, 1)),
            0,
            false,
        );
        assert!(older.lost_after.is_empty());
        assert!(
            !older
                .items
                .iter()
                .flatten()
                .any(|i| i.0 == Action::TerminalLostAfterMenu)
        );
        // Every choice's id leads back to it.
        for a in Action::ALL {
            assert_eq!(Action::from_id(a.id()), Some(a), "{}", a.id());
        }
    }

    #[test]
    fn menu_items() {
        for windows in [false, true] {
            let items =
                |st: MenuBarState| terminal_items_of(&shown(&Link::Connected(st), 0, windows));
            assert_eq!(
                items(with_terminal(TerminalPosition::Allow, 2, 1)),
                [
                    ("Terminal: Watch Only", true),
                    ("Turn the Terminal Off", true),
                    ("End Page Sessions", true)
                ]
            );
            assert_eq!(
                items(with_terminal(TerminalPosition::Watch, 1, 0)),
                [
                    ("Allow the Terminal", true),
                    ("Turn the Terminal Off", true),
                    ("End Page Sessions", false)
                ]
            );
            assert_eq!(
                items(with_terminal(TerminalPosition::Off, 0, 0)),
                [("Allow the Terminal", true), ("Terminal: Watch Only", true)]
            );
            assert!(items(state()).is_empty());
        }
        // Right after the pause's item.
        let s = shown(
            &Link::Connected(with_terminal(TerminalPosition::Off, 0, 0)),
            0,
            false,
        );
        let order: Vec<Action> = s.items.iter().flatten().map(|i| i.0).collect();
        assert_eq!(
            order,
            [
                Action::OpenPage,
                Action::Pause,
                Action::TerminalAllow,
                Action::TerminalWatch,
                Action::OpenLogs,
                Action::About,
                Action::Quit
            ]
        );
        // Not running: no line and no item of the terminal.
        assert!(terminal_items_of(&shown(&Link::NotRunning, 0, true)).is_empty());
    }

    #[test]
    fn the_tooltip_tells_of_the_page_sessions_while_the_terminal_is_allowed() {
        let tooltip = |st: MenuBarState| shown(&Link::Connected(st), 0, false).tooltip;
        assert_eq!(
            tooltip(with_terminal(TerminalPosition::Allow, 2, 1)),
            "DevTab.Dev: terminal allowed, 1 page session"
        );
        assert_eq!(
            tooltip(with_terminal(TerminalPosition::Allow, 3, 3)),
            "DevTab.Dev: terminal allowed, 3 page sessions"
        );
        assert_eq!(
            tooltip(with_terminal(TerminalPosition::Allow, 1, 0)),
            "DevTab.Dev"
        );
        assert_eq!(
            tooltip(with_terminal(TerminalPosition::Watch, 1, 0)),
            "DevTab.Dev"
        );
    }

    #[test]
    fn running_the_lines_say_the_state_in_counts_and_every_choice_is_offered() {
        let s = shown(&Link::Connected(state()), 0, false);
        assert_eq!(
            s.lines,
            [
                "DevTab.Dev companion 0.1.0 is running",
                "Server running",
                "1 page connected"
            ]
        );
        assert!(s.connected);
        let offered: Vec<_> = s
            .items
            .iter()
            .flatten()
            .filter(|i| i.1)
            .map(|i| i.0)
            .collect();
        assert_eq!(
            offered,
            [
                Action::OpenPage,
                Action::Pause,
                Action::OpenLogs,
                Action::About,
                Action::Quit
            ]
        );
    }

    #[test]
    fn paused_offers_resume_and_says_by_whom_and_for_how_long() {
        let mut st = state();
        st.paused = Some(PausedLine {
            since_ms: 1_000,
            by: "browser".into(),
        });
        st.problems = 2;
        st.browser_connections = 0;
        st.server_state = "refused".into();
        let s = shown(&Link::Connected(st), 1_000 + 5 * 60_000, false);
        assert!(
            s.lines
                .contains(&"Writing paused by the page, for 5 min".to_owned())
        );
        assert!(
            s.lines
                .contains(&"2 problems: run `devtab doctor`".to_owned())
        );
        assert!(s.lines.contains(&"No page connected".to_owned()));
        assert!(
            s.lines
                .contains(&"Server refused: run `devtab doctor`".to_owned())
        );
        assert!(s.items.contains(&Some((Action::Resume, true))));
        assert!(!s.items.iter().flatten().any(|i| i.0 == Action::Pause));
        assert_eq!(s.tooltip, "DevTab.Dev: writing paused");
    }

    #[test]
    fn not_running_dims_the_icon_and_offers_only_what_needs_no_supervisor() {
        for windows in [false, true] {
            let s = shown(&Link::NotRunning, 0, windows);
            assert!(!s.connected);
            assert_eq!(s.lines[1], "Start it with `devtab start`");
            for (action, enabled) in s.items.iter().flatten() {
                let local = matches!(
                    action,
                    Action::OpenLogs | Action::About | Action::Settings | Action::Quit
                );
                assert_eq!(*enabled, local, "{action:?}");
            }
        }
    }

    #[test]
    fn with_windows_open_file_and_new_scratch_follow_open_and_settings_comes_before_about() {
        let s = shown(&Link::Connected(state()), 0, true);
        assert_eq!(
            s.items,
            [
                None,
                Some((Action::OpenPage, true)),
                Some((Action::OpenFile, true)),
                Some((Action::NewScratch, true)),
                Some((Action::AddProject, true)),
                Some((Action::Pause, true)),
                Some((Action::OpenLogs, true)),
                None,
                Some((Action::Settings, true)),
                Some((Action::About, true)),
                Some((Action::Quit, true)),
            ]
        );
        // Without windows, the menu the AppKit implementation always had.
        let s = shown(&Link::Connected(state()), 0, false);
        assert_eq!(s.items.len(), 7);
        assert!(!s.items.iter().flatten().any(|i| matches!(
            i.0,
            Action::OpenFile
                | Action::NewScratch
                | Action::AddProject
                | Action::AddProjectTo
                | Action::Settings
        )));
    }

    /// With several browser profiles the item is the submenu of them, the one a folder goes to when none is named
    /// marked; a click names the profile by its id, whatever its name.
    #[test]
    fn several_browser_profiles_make_add_project_a_submenu_of_them() {
        let profile = |id: &str, name: &str, target| MenuBarProfile {
            id: id.into(),
            name: name.into(),
            target,
        };
        let with = |profiles: Vec<MenuBarProfile>| {
            Link::Connected(MenuBarState {
                profiles,
                ..state()
            })
        };
        let add = |s: &Shown| s.items[4];
        // One, or an older supervisor that names none: nothing to choose.
        let one = shown(&with(vec![profile("b_aaaaaaaaaa", "Work", true)]), 0, true);
        assert_eq!(add(&one), Some((Action::AddProject, true)));
        assert!(one.add_to.is_empty());
        let two = with(vec![
            profile("b_aaaaaaaaaa", "Work", false),
            profile("b_bbbbbbbbbb", "R&D stop", true),
        ]);
        let s = shown(&two, 0, true);
        assert_eq!(add(&s), Some((Action::AddProjectTo, true)));
        let items: Vec<(String, bool)> = s.add_to.iter().map(|t| (t.label(), t.marked)).collect();
        assert_eq!(
            items,
            [("Work…".into(), false), ("R&&D stop…".into(), true)]
        );
        assert_eq!(
            Click::from_id(&s.add_to[1].id()),
            Some(Click::AddTo("b_bbbbbbbbbb".into()))
        );
        assert_eq!(
            Click::from_id("add-project"),
            Some(Click::Choice(Action::AddProject))
        );
        assert_eq!(Click::from_id("add"), None);
        // Without windows or without a supervisor there is none to choose.
        assert!(shown(&two, 0, false).add_to.is_empty());
        let off = shown(&Link::NotRunning, 0, true);
        assert_eq!(add(&off), Some((Action::AddProject, false)));
    }

    #[test]
    fn the_product_links_are_a_group_after_the_logs_each_with_its_address() {
        let links = Links {
            site: Some("https://devtab.dev/"),
            source: Some("https://github.com/owner/companion"),
            issues: None,
        };
        for windows in [true, false] {
            let s = shown_with(&Link::NotRunning, 0, windows, &links);
            let at = s
                .items
                .iter()
                .position(|i| *i == Some((Action::OpenLogs, true)))
                .unwrap();
            assert_eq!(
                s.items[at + 1..at + 5],
                [
                    None,
                    Some((Action::Website, true)),
                    Some((Action::Source, true)),
                    None
                ]
            );
        }
        assert_eq!(Action::Website.url(&links), Some("https://devtab.dev/"));
        assert_eq!(Action::ReportProblem.url(&links), None);
        assert_eq!(Action::About.url(&links), None);
        // Without links, no group: the menu as before.
        let without = shown_with(&Link::NotRunning, 0, true, &Links::default());
        assert!(!without.items.iter().flatten().any(|i| matches!(
            i.0,
            Action::Website | Action::Source | Action::ReportProblem
        )));
    }

    #[test]
    fn every_action_has_an_id_it_is_found_by() {
        for a in Action::ALL {
            assert_eq!(Action::from_id(a.id()), Some(a));
            assert!(!a.label().is_empty());
        }
        assert_eq!(Action::from_id("stop"), None);
    }

    #[test]
    fn minutes_and_hours() {
        assert_eq!(ago(0, 59_000), "just now");
        assert_eq!(ago(0, 119 * 60_000), "for 119 min");
        assert_eq!(ago(0, 180 * 60_000), "for 3 h");
        assert_eq!(ago(10, 0), "just now");
    }

    fn with_update(change: impl FnOnce(&mut UpdateLine)) -> MenuBarState {
        let mut line = UpdateLine::default();
        change(&mut line);
        MenuBarState {
            update: Some(Box::new(line)),
            ..state()
        }
    }

    fn update_items(s: &Shown) -> Vec<(String, bool)> {
        s.items
            .iter()
            .flatten()
            .filter(|(a, _)| {
                matches!(
                    a,
                    Action::CheckForUpdates | Action::UpdateNow | Action::UpdatesMenu
                )
            })
            .map(|(a, enabled)| (s.label(*a), *enabled))
            .collect()
    }

    /// The update's items in each state; a choice that cannot be made says why; the submenu marks the setting.
    #[test]
    fn the_update_items_in_each_state() {
        let menu = |st: MenuBarState| shown(&Link::Connected(st), 0, false);
        let ready = |l: &mut UpdateLine| {
            l.state = Some("ready".into());
            l.version = Some("0.2.1".into());
        };
        let check = ("Check for Updates…".to_owned(), true);
        let sub = ("Updates".to_owned(), true);
        assert_eq!(
            update_items(&menu(with_update(|_| {}))),
            [check.clone(), sub.clone()]
        );
        assert_eq!(
            update_items(&menu(with_update(ready))),
            [
                check.clone(),
                ("Restart to Update to 0.2.1".into(), true),
                sub.clone()
            ]
        );
        let waiting = menu(with_update(|l| {
            ready(l);
            l.waits_for = Some(devtab_companion_api::updates::UpdateWaits {
                sessions: 2,
                ..Default::default()
            });
        }));
        assert_eq!(
            update_items(&waiting)[1],
            (
                "Restart to Update to 0.2.1 (waits for 2 busy terminal sessions)".into(),
                false
            )
        );
        let notify = menu(with_update(|l| {
            ready(l);
            l.mode = UpdateMode::Notify;
        }));
        assert_eq!(update_items(&notify)[1], ("Update to 0.2.1…".into(), true));
        let never = menu(with_update(|l| {
            ready(l);
            l.state = Some("found".into());
            l.never = Some("no-service-manager".into());
        }));
        assert_eq!(
            update_items(&never)[1],
            ("0.2.1 Is Available: Install It by Hand".into(), false)
        );
        let downloading = menu(with_update(|l| {
            ready(l);
            l.state = Some("downloading".into());
        }));
        assert_eq!(
            update_items(&downloading)[1],
            ("Downloading 0.2.1…".into(), false)
        );
        // The submenu: the mode now and "Prefer GitHub" marked as they are.
        let github = menu(with_update(|l| {
            l.mode = UpdateMode::Off;
            l.prefer_github = true;
        }));
        assert_eq!(
            github
                .updates
                .iter()
                .map(|(a, marked)| (a.label(), *marked))
                .collect::<Vec<_>>(),
            [
                ("Install Updates Automatically", false),
                ("Only Tell Me About Updates", false),
                ("Do Not Check by Itself", true),
                ("Prefer GitHub", true)
            ]
        );
        // An older supervisor, or none: no update item at all.
        assert!(update_items(&menu(state())).is_empty());
        assert!(update_items(&shown(&Link::NotRunning, 0, false)).is_empty());
        for a in Action::ALL {
            assert_eq!(Action::from_id(a.id()), Some(a));
        }
    }

    #[test]
    fn what_a_check_found_in_words() {
        let checked = |verdict: &str, version: Option<&str>| UpdateChecked {
            running: "0.2.0".into(),
            verdict: verdict.into(),
            version: version.map(str::to_owned),
            ..UpdateChecked::default()
        };
        assert_eq!(
            checked_words(&checked("newer", Some("0.2.1")), UpdateMode::Auto),
            "DevTab.Dev Companion 0.2.1 is available. It installs itself when no terminal session is busy."
        );
        assert_eq!(
            checked_words(&checked("newer", Some("0.2.1")), UpdateMode::Notify),
            "DevTab.Dev Companion 0.2.1 is available. Choose \"Update to 0.2.1…\" to install it."
        );
        assert_eq!(
            checked_words(&checked("nothing-newer", None), UpdateMode::Auto),
            "DevTab.Dev Companion 0.2.0 is the newest version."
        );
        assert!(
            checked_words(&checked("failed", None), UpdateMode::Off).starts_with("Could not check")
        );
        let mut refused = checked("refused", None);
        refused.refusal_words = Some("this build carries no update key".into());
        assert_eq!(
            checked_words(&refused, UpdateMode::Auto),
            "This companion does not check for updates: this build carries no update key."
        );
    }
}
