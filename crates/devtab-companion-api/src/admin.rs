//! The command line's protocol on `admin.sock` (not part of the browser's API): one request frame; when the
//! request needs the person's confirmation, `confirm` frames each answered by a [`ConfirmAnswer`] frame; then one
//! answer frame. Framed like Native Messaging. The role is given by the socket: `browser.sock` never accepts
//! these. The supervisor takes the caller's current folder and whether it has a terminal from the system, not from
//! the request; `tty` here only says that `devtab` itself can ask on its terminal.

use crate::methods::{CreatedVia, FileMode, LocationMode, Mark};
use serde::{Deserialize, Serialize};

/// A request of `devtab`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminRequest {
    /// The supervisor's and the server's state.
    Status,
    /// The projects.
    List,
    /// Add a project (`path` absolute): read-only, or writable with `write`; with `write`, an added project
    /// becomes writable.
    Add {
        path: String,
        #[serde(default)]
        write: bool,
        /// `devtab` can ask on its terminal (its stdin and stderr are terminals).
        #[serde(default)]
        tty: bool,
        /// The browser profiles to add it to, each by name or id; without one, the profile used or active last.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles: Vec<String>,
    },
    /// Make a project read-only, by its root (absolute) or id.
    ReadOnly { project: String },
    /// Remove a project, by its root (absolute) or id: from every browser profile, or from one (`profile`, its name
    /// or id) — from the companion too when no other profile holds it.
    Remove {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// The browser profiles (`devtab profile list`).
    ProfileList,
    /// Give a browser profile, by its name or id, another name (`devtab profile rename`).
    ProfileRename { profile: String, name: String },
    /// Choose the browser profile `add`, `scratch-new`, the menu bar and "Open With" use when none is named, by its
    /// name or id, or with `none` go back to the one active last (`devtab profile use`).
    ProfileUse {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default)]
        none: bool,
    },
    /// Take out of a browser profile, by its name or id, the projects and scratches another profile holds too; what
    /// only this one holds stays and is named (`devtab profile clear`).
    ProfileClear { profile: String },
    /// Trust a folder, or change a trusted folder's mode or name.
    Trust {
        path: String,
        #[serde(default)]
        name: Option<String>,
        /// `None` keeps an existing folder's mode and makes a new one `write`.
        #[serde(default)]
        mode: Option<LocationMode>,
        /// `terminal` or `init`; `dialog` is refused here (only the companion's window creates those).
        #[serde(default = "terminal")]
        origin: CreatedVia,
        #[serde(default)]
        tty: bool,
    },
    /// The trusted folders.
    TrustList,
    /// Stop trusting a folder, by its path (absolute) or its name.
    Untrust { location: String },
    /// Capture the environment from the login shell now.
    EnvCapture,
    /// The captured environment and what was added to it.
    EnvShow,
    /// Put a folder in front of `PATH` for git and its hooks: for every project, or for one (`project`: its root,
    /// absolute, or its id); `remove` takes it away. A folder inside an added project needs `inside_project`.
    EnvPathAdd {
        folder: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        inside_project: bool,
        #[serde(default)]
        remove: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Keep a variable for git and its hooks: for every project a name taken from the login shell at the next
    /// capture (`value` absent), for one project a name with its value; `remove` forgets it.
    EnvKeep {
        name: String,
        #[serde(default)]
        value: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        remove: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Run a writable project's `pre-commit` hook as a commit would (`devtab doctor --commit`): the composed
    /// environment, a temporary index holding HEAD, the time limit.
    DoctorCommit { project: String },
    /// Delete a project's local history (the server's and the companion's copies), by its root (absolute) or id —
    /// also of a removed project whose id is remembered. Asked on the terminal unless `yes`.
    HistoryPurge {
        project: String,
        #[serde(default)]
        yes: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Leave paths matching `pattern` out of a project's automatic copies.
    HistoryExclude { project: String, pattern: String },
    /// Take an excluded pattern back.
    HistoryInclude { project: String, pattern: String },
    /// Set the local history's term and size: of one project (by its root, absolute, or id — also a removed one) or
    /// of every project without its own (`all`); `reset` takes the value back. Asked on the terminal when versions
    /// would go, unless `yes`.
    HistoryKeep {
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        all: bool,
        #[serde(default)]
        days: Option<u32>,
        #[serde(default)]
        max_mib: Option<u32>,
        #[serde(default)]
        reset: bool,
        #[serde(default)]
        yes: bool,
        #[serde(default)]
        tty: bool,
    },
    /// The term and size in effect and the room the history takes: of one project, or of all.
    HistoryStatus {
        #[serde(default)]
        project: Option<String>,
    },
    /// Put a label — a named moment — in an added project's history now (by its root, absolute, or id), whatever
    /// its class and the pause of writing.
    HistoryLabel { project: String, name: String },
    /// The marks of an added project's history, of both kinds, newest first.
    HistoryLabels { project: String },
    /// Rename a label a person put.
    HistoryRelabel {
        project: String,
        mark: String,
        name: String,
    },
    /// Delete a mark of an added project's history, of either kind.
    HistoryUnlabel { project: String, mark: String },
    /// Who records the changes made outside the page in the local history (`[history] watch`): show it with how each
    /// added project is watched, or set it (`set`). Only `config.toml` changes.
    HistoryWatch {
        #[serde(default)]
        set: Option<HistoryWatch>,
    },
    /// The history report: working sessions, gaps by cause, large and dropped batches, and whether the condition for
    /// the companion's own watcher is met — of one project (by its root, absolute, or id — also a removed one) or of
    /// all. `reset` starts counting again for every project (it takes no `project`).
    HistoryReport {
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        reset: bool,
    },
    /// Allow the page's pushes of the project in the caller's current folder to a remote (its name; `None`: the
    /// remote a push of the current branch goes to) at the remote's push address as it is now.
    PushAllow {
        #[serde(default)]
        remote: Option<String>,
    },
    /// Forget the permissions to push of the project in the caller's current folder: to one remote (its name), or
    /// every one (`None`).
    PushForget {
        #[serde(default)]
        remote: Option<String>,
    },
    /// Accept the page's requests for a confirmation again (after three declines in ten minutes).
    ResumeRequests,
    /// Pause writing everywhere (`devtab pause`): every write of the page answers `paused` until `resume`.
    Pause,
    /// Turn writing on again (`devtab resume`); only the command line can.
    Resume,
    /// Sets how long a session of the page without a view is kept before it ends by itself (`devtab terminal
    /// lost-after <15m|1h|8h|24h|1w|never>`, the menu bar's submenu): one of [`LostAfter`]'s words, else the answer
    /// is an error. `via` as in `TerminalSet`.
    TerminalLostAfter {
        after: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
    },
    /// The terminal's position and sessions (`devtab terminal status`).
    TerminalStatus,
    /// Sets the terminal's position (`devtab terminal off|watch|allow`, the menu bar). Raising it needs a caller the
    /// system said is not sandboxed. `via` is `menu-bar` from the menu bar program: its own word, not a check (as
    /// `tty` in `Add` is `devtab`'s), so that the journal and `devtab terminal status` say who set it.
    TerminalSet {
        position: TerminalPosition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
    },
    /// Ends a session by its id, every session the page opened, or every session of the page without a view
    /// (`devtab terminal end <id> | --page | --without-view`, the menu bar).
    TerminalEnd {
        /// Only the page's sessions that have no view now.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        without_view: bool,
        #[serde(default)]
        session: Option<String>,
        #[serde(default)]
        page: bool,
    },
    /// Opens the mirror of a session started with `devtab run`: after the `ok` answer the connection stays open and
    /// carries [`MirrorFrame`] frames from devtab and, once, a [`MirrorClosed`] frame from the supervisor.
    TerminalMirror {
        title: String,
        columns: u16,
        rows: u16,
    },
    /// The person clicked a system notification a page asked for with `terminal.notify` (`notice`: its id, `n_` and
    /// 10 base32 characters): the page that asked is told `terminal.reveal`, to bring its terminal in front
    /// (`devtab terminal reveal`, the menu bar). `revealed` is false when that page is gone or the id is unknown.
    TerminalReveal { notice: String },
    /// Open a file for the extension's page (`path` absolute, as typed; the supervisor canonicalises it): writable
    /// unless `read_only` or the rules of places say otherwise; a file inside an added project opens as that
    /// project's file. `line` and `column` are 0-based.
    Open {
        path: String,
        #[serde(default)]
        line: Option<u32>,
        #[serde(default)]
        column: Option<u32>,
        #[serde(default)]
        read_only: bool,
    },
    /// The open files.
    FilesList,
    /// Forget an open file (its path, absolute, or its id), or every one with `all`.
    FilesForget {
        #[serde(default)]
        file: Option<String>,
        #[serde(default)]
        all: bool,
    },
    /// Show the setting for open files that run by themselves, or set it (`edit` or `read`).
    FilesPolicy {
        #[serde(default)]
        executes: Option<FileMode>,
    },
    /// The effective list of secret names, each pattern with where it comes from (`devtab secrets list`).
    SecretsList,
    /// Add a name pattern to the person's own secrets, or take one away with `remove` (`devtab secrets add`).
    SecretsAdd {
        pattern: String,
        #[serde(default)]
        remove: bool,
    },
    /// Add a name pattern to the person's exceptions (names that are not secrets even where a pattern matches), or
    /// take one away with `remove` (`devtab secrets except`).
    SecretsExcept {
        pattern: String,
        #[serde(default)]
        remove: bool,
    },
    /// Show how the server inside `devtabd` runs git, or set it from the next start (`devtab server git`).
    ServerGit {
        #[serde(default)]
        git: Option<ServerGit>,
    },
    /// Show the line ends the server gives new files, or set them from the next start (`devtab server
    /// line-separator`).
    ServerLineSeparator {
        #[serde(default)]
        line_separator: Option<LineSeparator>,
    },
    /// Find the browsers, their profiles holding the extension and the profile an opening would start
    /// (`devtab browser detect`). Reads only what `docs/security.md` "Starting the browser" names.
    BrowserDetect,
    /// Set the browser an opening starts (`devtab browser set`): `kind`, its executable `path` (absolute), the
    /// `profile` folder (never Firefox's), the `extension` (`dev` only in a development build); `reset` forgets the
    /// whole setting.
    BrowserSet {
        #[serde(default)]
        kind: Option<BrowserKind>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        profile: Option<String>,
        #[serde(default)]
        extension: Option<ExtensionChannel>,
        #[serde(default)]
        reset: bool,
    },
    /// The `[browser]` and `[integration]` settings (`devtab browser show`).
    BrowserShow,
    /// Open the DevTab.Dev page in the browser and profile an opening would start (`devtab browser open`, the menu
    /// bar's "Open DevTab.Dev"): the same known executable and `--profile-directory`, the page's address without
    /// an opening.
    BrowserOpen,
    /// The scratches on disk, with their files (`devtab scratch list`): all, or one browser profile's (its name or
    /// id).
    ScratchList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// Make an empty scratch, named as the page names a new one, in `language` (an id as `scratch.write` takes it;
    /// plain text without it), and with `open` start the page on it (`devtab scratch new [--language]`, the menu
    /// bar's "New Scratch…"): the browser and profile an opening would start, at `#/projects/scratches/<id>`.
    /// Writing paused does not stop it: the person asked.
    ScratchNew {
        #[serde(default)]
        open: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        /// The browser profile to make it in, by name or id; without one, the profile used or active last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// The languages a scratch can be made in: the last list a page named in `hello.languages`, or the built-in one
    /// (`devtab scratch languages`, the menu bar's "New Scratch…"). Only reads.
    ScratchLanguages,
    /// Start the page on a scratch, by its id (`devtab scratch open`).
    ScratchOpen { scratch: String },
    /// Show the scratches' folder in effect and where it comes from, or set it (`dir`, absolute) or go back to the
    /// default (`reset`) (`devtab scratch dir`, the menu bar's settings window). A change moves the scratches,
    /// deleted ones too, from the folder before, one file at a time; what cannot move stays there and is named.
    /// The page has no such method: it never chooses or sees the folder.
    ScratchDir {
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        reset: bool,
    },
    /// Show what an opening does when no page is connected, or set it (`devtab integrate --when-closed`).
    Integrate {
        #[serde(default)]
        when_closed: Option<WhenClosed>,
    },
    /// What is on in the system, where the helper is and whether the system knows it (`devtab integrate status`).
    IntegrateStatus,
    /// Turn an entry of the system on (`devtab integrate on`): copy the helper to its place and register it;
    /// `types` replaces the file types "Open With" accepts (`["default"]`: the default list).
    IntegrateOn {
        entry: IntegrationEntry,
        #[serde(default)]
        types: Option<Vec<String>>,
        /// Whether files whose name has no extension (`.zshrc`, `LICENSE`) are accepted; `None` keeps the setting.
        #[serde(default)]
        no_extension: Option<bool>,
        /// What a link to a file outside the added projects does; `None` keeps the setting.
        #[serde(default)]
        outside: Option<LinkOutside>,
    },
    /// Turn an entry off (`devtab integrate off`): unregister the helper and remove what `on` put there.
    IntegrateOff { entry: IntegrationEntry },
    /// Copy again each helper that is on and not the build next to `devtabd`, and register it again (`devtab init`,
    /// on the systems that compare them); turns nothing on or off. `done` says what was copied.
    IntegrateRefresh,
    /// What `devtab doctor` checks inside the supervisor.
    Doctor,
    /// The last `lines` lines of the action journal.
    Journal { lines: usize },
    /// The debug log's setting in effect (`devtab log status`).
    LogStatus,
    /// Read `logging.toml` again and take it (`devtab log` after it wrote the file); the setting in effect.
    LogReload,
    /// What the menu bar program shows (`devtab-menubar`, which asks every few seconds; not journaled): the state
    /// in words and counts — never a project's name or a path — and the messages for the person it is to post as
    /// notifications, each given once ([`MenuBarState`]).
    MenuBar,
    /// The menu bar program can show the window to choose a folder (`project.chooseFolder`; not journaled). After the
    /// `ok` the connection stays open: the supervisor sends a [`crate::folder_window::FolderAsk`] when a page asks,
    /// the program answers with a [`crate::folder_window::FolderAnswer`]. A chosen folder is added as `add` adds it,
    /// read-only. Closing the connection says that there is no window any more.
    FolderWindow,
    /// Ask the update's sources now, as the person asked (`devtab update --check`, the menu bar's "Check for
    /// Updates…"): a version this installation took back is offered again; nothing is downloaded here. `via` as in
    /// `TerminalSet`.
    UpdateCheck {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
    },
    /// Check, download, unpack and check a newer version, and hand over to the helper that installs it now
    /// (`devtab update`, the menu bar's "Restart to Update"): the supervisor leaves after this answer. Terminal
    /// sessions running a program refuse it (`busy`) unless `end_busy` (the person said yes, or `--yes`).
    Update {
        #[serde(default)]
        end_busy: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
    },
    /// The update's settings, where each comes from, what the build was given and the state (`devtab update
    /// status`). Only reads.
    UpdateStatus,
    /// Set the update's mode, channel or source in `config.toml` (`devtab update mode|channel|source`, the menu
    /// bar's submenu Updates); the setting's answer is the new [`crate::updates::UpdateShown`]. Only the person's
    /// programs have it: the page never changes how the companion updates.
    UpdateSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<crate::updates::UpdateMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
    },
    /// Stop the supervisor (and the server).
    Stop,
}

fn terminal() -> CreatedVia {
    CreatedVia::Terminal
}

/// The answer, or a question for the person at `devtab`'s terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminResponse {
    Ok {
        result: serde_json::Value,
    },
    Error {
        code: String,
        message: String,
    },
    /// Print `lines`, read one line and send it back as a [`ConfirmAnswer`]. The request goes on only if the line
    /// is `answer`; anything else, end of input or 120 seconds without an answer cancel it.
    Confirm {
        lines: Vec<String>,
        answer: String,
    },
}

/// What the person typed after a `confirm` frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmAnswer {
    pub typed: String,
}

/// `log-status`, `log-reload`: the debug log's setting in effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogShown {
    /// The directives in effect.
    pub directives: String,
    /// Where they come from: `logging.toml`, `defaults` or `DEVTAB_LOG`.
    pub source: String,
    /// What `logging.toml` (or the defaults) says, whatever overrides it.
    pub file_directives: String,
    /// `json` or `text`.
    pub format: String,
    /// `utc` or `local`.
    pub time: String,
    pub rotate_at: u64,
    pub keep: usize,
    pub max_total: u64,
    /// `projects` or `none`.
    pub paths: String,
    /// `[browser] accept`.
    pub browser_accept: bool,
    /// The most detail taken from the page (`log.write`): `off`, or `debug`, `info`, `warn`, `error` — the
    /// strictest of `[browser] level` and a directive naming `browser`.
    #[serde(default)]
    pub browser_level: String,
    /// Records of the browser written, and dropped (shape, level, rate, free space), since the supervisor started.
    #[serde(default)]
    pub browser_written: u64,
    #[serde(default)]
    pub browser_dropped: u64,
    /// What was wrong in `logging.toml` or `DEVTAB_LOG`, each a sentence.
    pub problems: Vec<String>,
    /// Records that could not be written since the supervisor started.
    pub failed_writes: u64,
}

/// `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub companion: String,
    pub pid: u32,
    /// The service manager's name (`platform::SERVICE_MANAGER_NAME`) when it started the supervisor, otherwise
    /// `terminal`: on macOS launchd is its parent; on Linux it runs in the cgroup of the companion's unit (a
    /// terminal's orphan that `systemd --user` took in is not); on Windows its parent is the Task Scheduler's host.
    pub started_by: String,
    pub server_state: String,
    pub server_version: Option<String>,
    /// The commit of `OpenIDEA` the server inside `devtabd` is built from (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_commit: Option<String>,
    /// The build of the supervisor's program as it started (`platform::program_build`: on macOS its Mach-O UUID),
    /// which `devtab init` compares with the program the agent starts, to start a companion of another build again
    /// (absent: an older supervisor, or a system that tells none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub projects: usize,
    pub browser_connections: usize,
    /// How many of them are Firefox's (absent: none, or an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firefox_connections: Option<usize>,
    pub problems: Vec<String>,
    /// Whether writing is paused, since when and by whom (absent: writing is on, or an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<PausedLine>,
    /// How the server inside this `devtabd` runs git, decided when it started (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_git: Option<ServerGit>,
    /// The most detail taken from the page's diagnostics (`log.write`), or `off` (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_log: Option<String>,
    /// The terminal's position and its sessions, as the menu bar shows them (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalLine>,
    /// The update in one line (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<crate::updates::UpdateLine>,
}

/// `menu-bar`: what the menu bar program shows. Counts and words only: the menu is on the screen, where a project's
/// name or a path would show in screenshots and screen sharing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuBarState {
    /// The supervisor's version.
    pub companion: String,
    /// `running`, `restarting` or `refused`.
    pub server_state: String,
    /// Pages connected now.
    pub browser_connections: usize,
    /// Whether writing is paused, since when and by whom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<PausedLine>,
    /// How many problems `devtab status` lists (their text may name a project: `devtab doctor` shows it).
    pub problems: usize,
    /// Messages for the person since the last `menu-bar`, oldest first: on macOS a notification comes from an
    /// application bundle, and the supervisor is a bare executable, so the menu bar program posts them.
    #[serde(default)]
    pub notices: Vec<Notice>,
    /// The terminal's position and how many sessions run (absent: an older supervisor; the menu then has no line
    /// and no item of the terminal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalLine>,
    /// The update (absent: an older supervisor; the menu then has no item of the update).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<Box<crate::updates::UpdateLine>>,
    /// The browser profiles, when there are several, for the menu's "Add Project": the one place where the menu shows
    /// what the person named (absent: one profile, none, or an older supervisor).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<MenuBarProfile>,
}

/// A browser profile the menu bar can add a project to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuBarProfile {
    pub id: String,
    pub name: String,
    /// The one a folder goes to when none is named (`devtab profile use`, else active last).
    pub target: bool,
}

/// A message for the person, to post as a system notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// A terminal's notification (`terminal.notify`): its id, which a click sends back with `terminal-reveal` so
    /// that the page that asked brings its terminal in front. The supervisor's own messages have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<String>,
}

/// Since when writing is paused, and by whom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PausedLine {
    /// Milliseconds since the epoch.
    pub since_ms: u64,
    /// `terminal` (`devtab pause`) or `browser` (the page's `companion.pause`).
    pub by: String,
}

/// The answer of `pause` and `resume`: whether writing is paused now, whether this request changed it, and the pause
/// it made, found or ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseShown {
    pub paused: bool,
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<PausedLine>,
    /// A problem to tell the person (the pause could not be kept on disk).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// The terminal's position: the one setting that guards it. The order is the width of the rights:
/// `Off < Watch < Allow`; a move to a wider one is a raise.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPosition {
    /// No terminal.
    Off,
    /// Watch only: the page shows the sessions the person started in a terminal of their own, and types nothing.
    Watch,
    /// The page opens shells and types into them.
    Allow,
}

impl TerminalPosition {
    /// The word of the request and the journal: `off`, `watch`, `allow`.
    pub fn as_str(self) -> &'static str {
        match self {
            TerminalPosition::Off => "off",
            TerminalPosition::Watch => "watch",
            TerminalPosition::Allow => "allow",
        }
    }

    /// The words people read: `off`, `watch only`, `allowed`.
    pub fn words(self) -> &'static str {
        match self {
            TerminalPosition::Off => "off",
            TerminalPosition::Watch => "watch only",
            TerminalPosition::Allow => "allowed",
        }
    }
}

/// After how long a session of the page without a view ends by itself: the companion's setting (`devtab terminal
/// lost-after`, the menu bar, `terminal.setLostAfter`). The words are the request's, the file's and the journal's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum LostAfter {
    #[serde(rename = "15m")]
    Minutes15,
    #[serde(rename = "1h")]
    Hour1,
    #[serde(rename = "8h")]
    Hours8,
    /// The default.
    #[serde(rename = "24h")]
    Hours24,
    #[serde(rename = "1w")]
    Week1,
    /// Kept until someone ends it.
    #[serde(rename = "never")]
    Never,
}

/// The words `devtab terminal lost-after` takes, as its usage names them.
pub const LOST_AFTER_WORDS: &str = "15m|1h|8h|24h|1w|never";

impl LostAfter {
    /// Every choice, shortest first.
    pub const ALL: [LostAfter; 6] = [
        LostAfter::Minutes15,
        LostAfter::Hour1,
        LostAfter::Hours8,
        LostAfter::Hours24,
        LostAfter::Week1,
        LostAfter::Never,
    ];

    /// The setting until someone changes it: 24 hours (the owner's decision: a night with the browser closed and a
    /// crash of the browser are survived, what was forgotten for a day is cleared).
    pub const DEFAULT: LostAfter = LostAfter::Hours24;

    /// In milliseconds; `None` for never.
    pub const fn ms(self) -> Option<u64> {
        match self {
            LostAfter::Minutes15 => Some(900_000),
            LostAfter::Hour1 => Some(3_600_000),
            LostAfter::Hours8 => Some(28_800_000),
            LostAfter::Hours24 => Some(86_400_000),
            LostAfter::Week1 => Some(604_800_000),
            LostAfter::Never => None,
        }
    }

    /// The word of the request, the file and the journal: `15m`, `1h`, `8h`, `24h`, `1w`, `never`.
    pub fn word(self) -> &'static str {
        match self {
            LostAfter::Minutes15 => "15m",
            LostAfter::Hour1 => "1h",
            LostAfter::Hours8 => "8h",
            LostAfter::Hours24 => "24h",
            LostAfter::Week1 => "1w",
            LostAfter::Never => "never",
        }
    }

    /// One of the words, exactly.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.word() == text)
    }

    /// The choice of a number of milliseconds (`None`: never); `None` when no choice has it.
    pub fn from_ms(ms: Option<u64>) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.ms() == ms)
    }

    /// The words people read in a sentence: `15 minutes`, `1 hour`, `8 hours`, `24 hours`, `1 week`, `never`.
    pub fn words(self) -> &'static str {
        match self {
            LostAfter::Minutes15 => "15 minutes",
            LostAfter::Hour1 => "1 hour",
            LostAfter::Hours8 => "8 hours",
            LostAfter::Hours24 => "24 hours",
            LostAfter::Week1 => "1 week",
            LostAfter::Never => "never",
        }
    }

    /// The menu bar's item: `15 Minutes`, `1 Hour`, `8 Hours`, `24 Hours`, `1 Week`, `Never`.
    pub fn label(self) -> &'static str {
        match self {
            LostAfter::Minutes15 => "15 Minutes",
            LostAfter::Hour1 => "1 Hour",
            LostAfter::Hours8 => "8 Hours",
            LostAfter::Hours24 => "24 Hours",
            LostAfter::Week1 => "1 Week",
            LostAfter::Never => "Never",
        }
    }

    /// The sentence of `devtab terminal status`: "Sessions without a view end after 24 hours." or, for never,
    /// "Sessions without a view are kept until you end them."
    pub fn sentence(self) -> String {
        match self {
            LostAfter::Never => "Sessions without a view are kept until you end them.".to_owned(),
            other => format!("Sessions without a view end after {}.", other.words()),
        }
    }
}

/// "1 session", "3 sessions".
pub fn sessions_words(n: u32) -> String {
    if n == 1 {
        "1 session".to_owned()
    } else {
        format!("{n} sessions")
    }
}

/// "Ended 2 sessions the page had opened." (`devtab terminal off`, `devtab terminal end --page`).
pub fn ended_words(n: u32) -> String {
    format!("Ended {} the page had opened.", sessions_words(n))
}

/// The answer of `terminal-status` and `terminal-set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalShown {
    pub position: TerminalPosition,
    /// Milliseconds since the epoch; 0 for the default.
    pub since_ms: u64,
    /// Who set it last: `terminal`, `menu-bar`, `page` or `default`.
    pub by: String,
    /// Whether this request moved it.
    pub changed: bool,
    /// Sessions this change ended.
    pub ended: u32,
    pub sessions: Vec<TerminalSessionLine>,
    /// A problem to tell the person (the position could not be kept on disk).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// When sessions without a view end, since when and who set it (absent: an older supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_after: Option<LostAfterShown>,
}

/// The setting of sessions without a view, as `devtab terminal status` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LostAfterShown {
    pub after: LostAfter,
    /// Milliseconds since the epoch; 0 for the default.
    pub since_ms: u64,
    /// Who set it last: `terminal`, `menu-bar`, `page` or `default`.
    pub by: String,
}

impl LostAfterShown {
    /// `devtab terminal status`'s line of it, `since` the time it was set as the person reads it ("14:02"):
    /// "Sessions without a view end after 8 hours (set by the extension's page at 14:02)."; for the default only
    /// "Sessions without a view end after 24 hours."
    pub fn sentence(&self, since: &str) -> String {
        let sentence = self.after.sentence();
        let by = match self.by.as_str() {
            "terminal" => "here",
            "menu-bar" => "from the menu bar",
            "page" => "by the extension's page",
            _ => return sentence,
        };
        let bare = sentence.trim_end_matches('.');
        format!("{bare} (set {by} at {since}).")
    }
}

/// The answer of `terminal-lost-after`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LostAfterSet {
    pub after: LostAfter,
    /// Whether this request changed it.
    pub changed: bool,
    /// A problem to tell the person (the setting could not be kept on disk).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl LostAfterSet {
    /// "Sessions without a view now end after 8 hours. Change it with devtab terminal lost-after
    /// <15m|1h|8h|24h|1w|never>."
    pub fn sentence(&self) -> String {
        let now = match self.after {
            LostAfter::Never => {
                "Sessions without a view are now kept until you end them.".to_owned()
            }
            other => format!("Sessions without a view now end after {}.", other.words()),
        };
        format!("{now} Change it with devtab terminal lost-after <{LOST_AFTER_WORDS}>.")
    }
}

/// "Ended 3 sessions that had no view." (`devtab terminal end --without-view`, the menu bar).
pub fn ended_without_view_words(n: u32) -> String {
    format!("Ended {} that had no view.", sessions_words(n))
}

impl TerminalShown {
    /// `devtab terminal status`'s first line, `since` the time it was set as the person reads it ("14:05").
    pub fn sentence(&self, since: &str) -> String {
        let words = self.position.words();
        let by = match self.by.as_str() {
            "terminal" => "here",
            "menu-bar" => "from the menu bar",
            "page" => "by the extension's page",
            _ => return format!("Terminal: {words} (the default)."),
        };
        format!("Terminal: {words} since {since}, set {by}.")
    }
}

/// A session of `terminal-status`: never a path or an argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionLine {
    /// `t_` and 10 base32 characters.
    pub session: String,
    /// `page` (a shell the page opened) or `person` (`devtab run` in the person's own terminal).
    pub origin: String,
    /// `running` or `exited`.
    pub state: String,
    /// The exit code: 0–255 on macOS and Linux, on Windows the process's (an unsigned 32-bit number).
    pub code: Option<i64>,
    pub title: String,
    pub columns: u16,
    pub rows: u16,
    pub started_ms: u64,
    pub viewers: u32,
    pub busy: bool,
    /// Since when a running session of the page has had no view, in milliseconds since the epoch.
    #[serde(default)]
    pub without_view_since_ms: Option<u64>,
    /// When it ends by the setting of sessions without a view, at the earliest.
    #[serde(default)]
    pub ends_at_ms: Option<u64>,
}

/// The answer of `terminal-end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalEnded {
    pub ended: u32,
}

/// The most raw bytes of one [`MirrorFrame::Output`].
pub const MIRROR_DATA_BYTES: usize = 65_536;

/// The exit codes a program can end with on any system: Windows's are unsigned 32-bit numbers, and a signed one
/// (as Rust's `i32` reads it) is taken as it is.
pub const EXIT_CODES: std::ops::RangeInclusive<i64> = -2_147_483_648..=4_294_967_295;

/// The longest title of a mirror, in characters.
pub const MIRROR_TITLE_CHARS: usize = 64;

/// Whether `title` may name a mirror: 1 to [`MIRROR_TITLE_CHARS`] characters, none of them a control character.
pub fn mirror_title_ok(title: &str) -> bool {
    let n = title.chars().count();
    (1..=MIRROR_TITLE_CHARS).contains(&n) && !title.chars().any(char::is_control)
}

/// A frame of `devtab run` on its mirror, after the `ok` answer of `terminal-mirror`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MirrorFrame {
    /// The program's output, base64, at most [`MIRROR_DATA_BYTES`] raw bytes.
    Output { data: String },
    /// The person's terminal has this size now.
    Resize { columns: u16, rows: u16 },
    /// This many bytes of the copy were left out (its queue was full).
    Gap { bytes: u64 },
    /// The program ended: its exit code, none when a signal ended it. 0 to 255 on macOS and Linux; on Windows the
    /// process's exit code, an unsigned 32-bit number; anything outside [`EXIT_CODES`] counts as none.
    Exit { code: Option<i64> },
}

/// The supervisor's one frame on a mirror, when it closes the mirror itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MirrorClosed {
    /// `reason`: `position` (the terminal was turned off) or `ended` (the companion stops).
    Closed { reason: String },
}

/// The answer of `terminal-mirror`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorOpened {
    pub session: String,
}

/// The answer of `terminal-reveal`: whether the page that asked for the notification was told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalRevealed {
    pub revealed: bool,
}

/// The terminal in one line, for the menu bar and `devtab status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalLine {
    pub position: TerminalPosition,
    /// Sessions running.
    pub sessions: u32,
    /// Of them, the ones the page opened.
    pub page_sessions: u32,
    /// Of the page's, the ones with no view now.
    #[serde(default)]
    pub without_view: u32,
    /// When sessions without a view end (absent: an older supervisor; the menu then marks no choice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_after: Option<LostAfter>,
}

impl TerminalLine {
    /// "Terminal: off", "Terminal: watch only · 1 session", "Terminal: allowed · 2 sessions (1 from the page)",
    /// and "· 2 without a view" after it while some of the page's sessions have no view.
    pub fn words(&self) -> String {
        let sessions = match self.sessions {
            0 => "no sessions".to_owned(),
            n => sessions_words(n),
        };
        let line = match self.position {
            TerminalPosition::Off => "Terminal: off".to_owned(),
            TerminalPosition::Watch => format!("Terminal: watch only · {sessions}"),
            TerminalPosition::Allow if self.page_sessions > 0 => format!(
                "Terminal: allowed · {sessions} ({} from the page)",
                self.page_sessions
            ),
            TerminalPosition::Allow => format!("Terminal: allowed · {sessions}"),
        };
        match self.without_view {
            0 => line,
            n => format!("{line} · {n} without a view"),
        }
    }
}

/// One project of `list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLine {
    pub id: String,
    pub class: String,
    pub via: String,
    pub state: String,
    pub display_path: String,
    /// The name of the trusted folder it lies in.
    #[serde(default)]
    pub location: Option<String>,
    /// The names of the browser profiles that hold it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
}

/// The answer of `add` and `read-only`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub id: String,
    pub class: String,
    pub via: String,
    /// False when the project was already added.
    pub new: bool,
    pub display_path: String,
    /// The name of the trusted folder it lies in.
    #[serde(default)]
    pub location: Option<String>,
    /// Whether its class changed.
    #[serde(default)]
    pub changed: bool,
    /// The names of the browser profiles this request put it in, whether or not they held it; empty while the
    /// companion knows no profile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    /// The names of the ones among them that hold it only since this request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<String>,
}

/// The answer of `remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Removed {
    pub id: String,
    /// The names of the browser profiles it was taken out of.
    #[serde(default)]
    pub profiles: Vec<String>,
    /// The names of the ones that still hold it: the companion keeps the project then.
    #[serde(default)]
    pub still_in: Vec<String>,
}

/// The answer of `push-allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushAllowed {
    pub id: String,
    pub display_path: String,
    pub remote: String,
    /// The push address as the permission names it, credentials replaced by `***` and control, invisible or
    /// bidirectional characters written out (`\u{202e}`).
    pub address: String,
    /// False when it was already allowed.
    pub changed: bool,
}

/// The answer of `push-forget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushForgotten {
    pub id: String,
    pub display_path: String,
    /// The remotes whose permission was forgotten.
    pub remotes: Vec<String>,
}

/// One trusted folder of `trust-list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationLine {
    pub id: String,
    pub name: String,
    pub display_path: String,
    pub mode: LocationMode,
    pub created_via: CreatedVia,
    pub created_ms: u64,
    /// Added projects inside it.
    pub projects: u32,
    /// Of those, the ones writable only through this folder.
    pub mine_through_it: u32,
    /// The folder moved or became a symlink: it trusts nothing until `devtab trust` names it again.
    pub lost: bool,
}

/// The answer of `trust` and `untrust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trusted {
    pub location: LocationLine,
    /// `created`, `changed`, `unchanged` or `removed`.
    pub action: String,
    /// Projects that became writable, and read-only, by this change.
    pub raised: u32,
    pub lowered: u32,
    /// Warnings that do not refuse (many repositories inside, a network volume).
    pub warnings: Vec<String>,
}

/// The answer of `env-capture` and `env-show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvShown {
    pub captured_at: Option<u64>,
    /// The folders of the captured `PATH`, in order.
    pub path: Vec<String>,
    /// The other captured variables (`LANG`, `LC_CTYPE`, `GNUPGHOME`) with their values.
    pub vars: Vec<(String, String)>,
    /// The first `git` on the captured `PATH`.
    pub git: Option<String>,
    /// The login shell the supervisor runs to capture.
    pub shell: Option<String>,
    /// Folders put in front of `PATH` for every project (`devtab env path-add`).
    #[serde(default)]
    pub path_add: Vec<String>,
    /// Names taken from the login shell besides the four (`devtab env keep NAME`).
    #[serde(default)]
    pub keep: Vec<String>,
    /// What was added for single projects.
    #[serde(default)]
    pub projects: Vec<ProjectEnvLine>,
}

/// What was added to the environment of one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEnvLine {
    pub id: String,
    pub display_path: String,
    pub path_add: Vec<String>,
    /// Names with their values.
    pub keep: Vec<(String, String)>,
}

/// The answer of `doctor-commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCheck {
    pub id: String,
    pub display_path: String,
    /// The git that runs.
    pub git: String,
    /// The folders of the composed `PATH`.
    pub path: Vec<String>,
    /// When the environment was captured; `None`: the default `PATH` is used.
    pub captured_at: Option<u64>,
    /// The names of the composed environment (values are not shown: they may be private).
    pub names: Vec<String>,
    /// The commit hooks present (`pre-commit`, `prepare-commit-msg`, `commit-msg`, `post-commit`).
    pub hooks: Vec<String>,
    /// Whether `pre-commit` ran.
    pub ran: bool,
    /// Its exit code (`None`: stopped, or it did not run).
    pub exit_code: Option<i32>,
    /// It ran out of time and was stopped.
    pub timed_out: bool,
    pub ms: u64,
    /// The end of its output.
    pub output: String,
    /// The program it could not find, if that is why it failed.
    pub tool_missing: Option<String>,
}

/// One check of `doctor`, as the supervisor sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// `ok`, `warn` or `fail`.
    pub level: String,
    pub name: String,
    pub detail: String,
}

/// `history-purge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Purged {
    pub id: String,
    pub display_path: String,
    /// The server's history folders removed (normally one; none when it had kept nothing).
    pub server_folders: usize,
    /// Whether the server's index of the project was deleted (false when there was none).
    #[serde(default)]
    pub server_index: bool,
    /// Whether the project is still added (it was opened again); false for a removed project, whose id is now
    /// forgotten.
    pub added: bool,
}

/// `history-exclude`, `history-include`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPatterns {
    pub id: String,
    pub display_path: String,
    /// The patterns the project's automatic copies leave out now, besides the defaults.
    pub exclude: Vec<String>,
}

/// `history-label`, `history-relabel`, `history-unlabel`: the mark put, renamed or deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMarked {
    pub id: String,
    pub display_path: String,
    pub mark: Mark,
    /// `history-relabel`: the name before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_name: Option<String>,
}

/// `history-labels`: the marks of a project's history, of both kinds, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMarks {
    pub id: String,
    pub display_path: String,
    pub marks: Vec<Mark>,
}

/// Where a value of the local history's term or size comes from (`history-keep`, `history-status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryKeepFrom {
    /// The built-in default: five working days, 512 MiB.
    Default,
    /// `[history]`: the value for every project without its own.
    AllProjects,
    /// `[history.projects.<id>]`: the project's own.
    Project,
}

/// The local history's term and size in effect, each with where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryKeepValues {
    /// Working days kept: days (UTC) on which something was kept.
    pub days: u32,
    pub days_from: HistoryKeepFrom,
    /// MiB kept per project in each of the two stores (the server's history and the companion's copies).
    pub max_mib: u32,
    pub max_mib_from: HistoryKeepFrom,
}

/// A project's settings layer naming one of the history's keys with another value than the companion keeps for
/// it: the project is not opened again until the key is removed or set to `ours` (S8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryLayerNote {
    pub id: String,
    pub display_path: String,
    /// `files.localHistoryDays` or `files.localHistoryMaxMb`.
    pub key: String,
    /// The value as the layer writes it.
    pub value: String,
    /// The companion's value.
    pub ours: u32,
}

/// An open project whose term got shorter and that was not opened again in the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryNotReopened {
    pub id: String,
    pub display_path: String,
    pub why: String,
}

/// `history-keep`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // independent facts, each a sentence of the answer
pub struct HistoryKept {
    /// The project (`None`: every project without its own, `--all`).
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub display_path: Option<String>,
    /// The values in effect now: the project's, or those of all projects.
    pub keep: HistoryKeepValues,
    /// Whether config.toml changed.
    pub changed: bool,
    /// `--reset` of a project that has no values of its own: nothing to take back.
    pub no_own: bool,
    /// Whether a term or size got smaller for a store it touched.
    pub shorter: bool,
    /// Versions of the companion's copies removed now, and the bytes of contents that went with them.
    pub removed_points: u64,
    pub removed_bytes: u64,
    /// Open projects opened again in the server, which prunes its history as it opens them.
    pub reopened: u32,
    /// Open projects with a shorter term that were not opened again.
    pub not_reopened: Vec<HistoryNotReopened>,
    /// Whether the server runs: when it does not, it takes the term when it opens the projects.
    pub server_running: bool,
    /// Projects whose settings layer names another value: not opened again until that changes.
    pub layer_notes: Vec<HistoryLayerNote>,
}

/// `history-status`: the values in effect, the room the history takes, and the projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStatusShown {
    /// The built-in defaults.
    pub default_days: u32,
    pub default_max_mib: u32,
    /// The values of every project without its own (and of open files).
    pub all: HistoryKeepValues,
    /// Bytes all the companion's copies take, and their hard budget (not a setting).
    pub used_bytes: u64,
    pub budget_bytes: u64,
    /// Free bytes on the volume of the state folder (`None` when it cannot be read), and the floor below which
    /// writes and new copies stop (not a setting).
    #[serde(default)]
    pub free_bytes: Option<u64>,
    pub floor_bytes: u64,
    /// Who records the changes made outside the page (`[history] watch`), and how many added projects are watched
    /// how (with the companion's own watching).
    #[serde(default)]
    pub watch: HistoryWatch,
    #[serde(default)]
    pub watching: HistoryWatchingCounts,
    /// Added projects first, then removed ones whose id is remembered; one project when one was asked for.
    pub projects: Vec<HistoryStatusLine>,
}

/// How many added projects the companion's own watching watches by the system's file events, by a poll every 2
/// seconds, and not at all (or not yet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryWatchingCounts {
    pub events: u64,
    pub polling: u64,
    pub not_watched: u64,
}

/// The last check of a project's whole folder against what the companion last saw of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryLastCheck {
    /// When it ended (ms since the epoch).
    pub at_ms: u64,
    /// Changes it found and recorded: changes the system did not report, or, at the start of the watching, changes
    /// made while the companion did not watch; `None` when it only filled the index (a first walk).
    #[serde(default)]
    pub found: Option<u64>,
    /// It was the check at the start of the project's watching (the companion started, the project was added).
    #[serde(default)]
    pub at_start: bool,
}

/// What the companion's own watching did with a project's files today (UTC).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryWatchToday {
    /// Points recorded: changes kept with their text, points without text, deletions.
    pub kept: u64,
    /// Files read and found as the companion last saw them.
    pub unchanged: u64,
    /// Paths left out by rule, never opened.
    pub left_out: u64,
    /// Changes kept without their version: binary files and files above the text limit, and no room.
    pub no_text: u64,
    pub no_room: u64,
    /// Points that could not be written, files that could not be read.
    pub failed: u64,
}

/// One project of `history-status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStatusLine {
    pub id: String,
    pub display_path: String,
    /// Removed, its id remembered.
    pub removed: bool,
    pub keep: HistoryKeepValues,
    /// Bytes of the companion's copies of the project, and of the server's history of it.
    pub copies_bytes: u64,
    pub server_bytes: u64,
    /// How its files are watched for its history; `None` for a removed project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watching: Option<ProjectWatching>,
    /// More, when one project was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<HistoryStatusDetail>,
}

/// One project of `history-status <project>`, in more detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStatusDetail {
    /// Versions in the companion's copies, and when the oldest was kept (ms since the epoch).
    pub versions: u64,
    #[serde(default)]
    pub oldest_ms: Option<u64>,
    /// The folders, relative to the state folder (`snapshots/<id>/`, `server-home/data/history/<key>/`).
    pub copies_folder: String,
    pub server_folders: Vec<String>,
    pub layer_notes: Vec<HistoryLayerNote>,
    /// With the companion's own watching: its last check of the whole project in this run (`None` before the first),
    /// and what it did with the project's files today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<HistoryLastCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub today: Option<HistoryWatchToday>,
    /// The server's own history is served only for versions older than this (ms since the epoch): when the
    /// companion's own watching of the project began; `None` when all of it is served.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_until_ms: Option<u64>,
}

/// Who records in the local history the changes made outside the page (`[history] watch`, `devtab history watch`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryWatch {
    /// The companion's own watching of each added project's files (the default).
    #[default]
    Own,
    /// The server's own history, as before the companion watched by itself; kept for one release.
    Server,
}

impl HistoryWatch {
    /// The value in `config.toml` and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            HistoryWatch::Own => "own",
            HistoryWatch::Server => "server",
        }
    }
}

/// `history-watch`: the setting, whether the request changed it, and how each added project is watched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryWatchShown {
    pub setting: HistoryWatch,
    /// The setting when `config.toml` names none.
    pub default: HistoryWatch,
    pub changed: bool,
    /// The added projects, in the order of `devtab list`.
    pub projects: Vec<HistoryWatchProject>,
}

/// One added project of `history-watch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryWatchProject {
    pub id: String,
    pub display_path: String,
    pub watching: ProjectWatching,
}

/// How a project's files are watched for its local history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ProjectWatching {
    /// The server's own history records its changes (`[history] watch = "server"`).
    Server,
    /// The companion's own watching of it has not started yet.
    Starting,
    /// Watched by the system's file events since `since_ms`, with `files` files known; `full`: more than the index
    /// holds, so a check of the whole project looks only at the files it knows.
    Events {
        since_ms: u64,
        files: u64,
        full: bool,
    },
    /// Watched by a poll of the folder every 2 seconds instead of file events, since `since_ms`; `reason` says why (a
    /// limit of the system, with the command that raises it; no path).
    Polling {
        since_ms: u64,
        files: u64,
        full: bool,
        reason: String,
    },
    /// Not watched, and why.
    NotWatched { reason: NotWatchedReason },
}

/// Why a project's files are not watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotWatchedReason {
    /// The project's folder is not there (or no longer at its canonical path).
    FolderGone,
    /// The project's folder is on a network volume: it is neither watched nor polled.
    NetworkVolume,
}

/// `history-report`: how complete the local history is, counted on this machine (`devtabd`'s `snapshots::report`).
/// With `devtab history report --json` it is printed as it is, without the projects' `displayPath`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportShown {
    /// The format of this answer: 1.
    pub version: u32,
    /// The first and the last day (UTC, `YYYY-MM-DD`) the counts cover.
    pub since: String,
    pub until: String,
    /// When counting began (ms since the epoch): the first start that counted, or the last reset.
    pub began_ms: u64,
    pub rule: HistoryReportRule,
    /// Who records the changes made outside the page now (`[history] watch`): with the server's history the batches
    /// of its file events are printed too.
    #[serde(default)]
    pub watch: HistoryWatch,
    /// Working sessions: a project's day (UTC) with a batch of file events or a point recorded.
    pub sessions: u64,
    /// Of them, those with a hole, and those with a hole while the companion was running.
    pub hole_sessions: u64,
    pub running_hole_sessions: u64,
    /// Starts of the companion in the days counted.
    pub starts: u64,
    pub gaps: HistoryReportGaps,
    pub changes: HistoryReportChanges,
    pub batches: HistoryReportBatches,
    /// Added projects first, then removed ones whose id is remembered; one project when one was asked for.
    pub projects: Vec<HistoryReportProject>,
}

/// What the counts keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportRule {
    /// Days (UTC) kept.
    pub window_days: u64,
}

/// The changes the companion recorded, and those kept without their version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportChanges {
    /// Points recorded in the projects' history.
    pub recorded: u64,
    /// Changes the companion's own watching and its checks kept without their version for lack of room (a hole).
    pub no_room: u64,
    /// Points that could not be written (a hole).
    pub failed: u64,
}

/// The gaps by their cause: every cause, zeros too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportGaps {
    /// The last run ended with `devtab stop` or the menu bar's Quit.
    pub stopped: HistoryGapCounts,
    /// The last run's end was not recorded: the system's shutdown or log out, a crash, a kill.
    pub not_stopped: HistoryGapCounts,
    /// The last run ended because its server failed.
    pub server_failed: HistoryGapCounts,
    /// The project opened later in a run, after it was refused.
    pub not_open: HistoryGapCounts,
    /// No last run was known: before counting began.
    pub unknown: HistoryGapCounts,
    /// The project was added again after its removal: not a hole.
    pub readded: HistoryGapCounts,
    /// The companion was running and the system did not report some changes (it said so, or a check found them): the
    /// companion checked the whole project. A hole.
    #[serde(default)]
    pub lost_events: HistoryGapCounts,
}

/// The gaps of one cause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryGapCounts {
    pub count: u64,
    /// Of them, those whose reconciliation kept something.
    pub with_changes: u64,
    /// Their length together, and the longest one.
    pub ms: u64,
    pub longest_ms: u64,
    /// Versions the reconciliations kept ("Changed while away", "Deleted while away").
    pub paths: u64,
    /// Changed files that could not be kept (no room, or the copy failed).
    pub not_kept: u64,
    /// Files beyond the 5000 a reconciliation looks at.
    pub unchecked: u64,
}

/// The batches of the server's file events (with the server's history, the large ones were holes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportBatches {
    /// Batches with at least one path.
    pub count: u64,
    /// Batches of more than 400 and more than 500 created and modified files.
    pub over400: u64,
    pub over500: u64,
    /// Files of those batches beyond the 500th, which the server keeps no version of.
    pub server_left_out: u64,
    /// Files from the 501st on without any version after the companion's top-up.
    pub without_point: u64,
    /// Batches not looked at (the history's queue was full), and their files.
    pub dropped: u64,
    pub dropped_paths: u64,
}

/// One project of `history-report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReportProject {
    pub id: String,
    /// The project's folder (`~/…`); `devtab history report --json` leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_path: Option<String>,
    /// Removed, its id remembered.
    pub removed: bool,
    pub sessions: u64,
    pub hole_sessions: u64,
    pub running_hole_sessions: u64,
    pub gaps: HistoryReportGaps,
    pub changes: HistoryReportChanges,
    pub batches: HistoryReportBatches,
}

/// `open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// `file` (an open file of its own) or `project` (a file inside an added project).
    pub target: String,
    /// The open file's id, or the project's.
    pub id: String,
    pub display_path: String,
    /// For a file: `edit` or `read`; for a project's file: the project's class (`mine` or `view`).
    pub mode: String,
    /// Why it is read-only (`openFile.list.reason`), if it is.
    #[serde(default)]
    pub reason: Option<String>,
    /// A file that runs by itself: writable with a mark.
    #[serde(default)]
    pub executes: bool,
    /// Whether a page was told now (`open.requested`); otherwise the opening waits `wait_ms` for a page.
    pub delivered: bool,
    pub wait_ms: u64,
    /// When no page was told: what the companion did about the browser.
    #[serde(default)]
    pub browser: Option<BrowserStart>,
}

/// How an open file may be used, in words: `editable`, `read-only (a secret)`, ….
pub fn file_mode_words(mode: &str, reason: Option<&str>, executes: bool) -> String {
    match (mode, reason) {
        ("edit", _) if executes => "editable, marked as a file that runs by itself".into(),
        ("edit", _) => "editable".into(),
        (_, Some("secret")) => "read-only (a secret)".into(),
        (_, Some("executes")) => {
            "read-only (it runs by itself; `devtab files policy --executes edit` allows writing it)"
                .into()
        }
        (_, Some("remote")) => "read-only (not on a local disk)".into(),
        (_, Some("not-utf8")) => "read-only (not UTF-8 text)".into(),
        (_, Some("read-only-file")) => "read-only (you cannot write it)".into(),
        (_, Some("requested")) => "read-only (as asked)".into(),
        (_, Some("replaced")) => "read-only (replaced or moved since it was opened)".into(),
        _ => "read-only".into(),
    }
}

impl Opened {
    /// What happened, in plain words: one sentence, or the browser part's message and then where the file waits.
    pub fn sentences(&self) -> Vec<String> {
        let how = if self.target == "project" {
            format!(
                "in the project {} ({})",
                self.id,
                if self.mode == "mine" {
                    "writable"
                } else {
                    "read-only"
                }
            )
        } else {
            file_mode_words(&self.mode, self.reason.as_deref(), self.executes)
        };
        match (&self.browser, self.delivered) {
            (_, true) => vec![format!(
                "Opened {} on the DevTab.Dev page: {how}.",
                self.display_path
            )],
            (Some(b), false) if b.outcome == "claimed" => {
                let browser = b.browser.map_or("the browser", BrowserKind::display_name);
                vec![format!(
                    "Started {browser}; the DevTab.Dev page opened {}: {how}.",
                    self.display_path
                )]
            }
            (b, false) => b
                .as_ref()
                .and_then(|b| b.message.clone())
                .into_iter()
                .chain(std::iter::once(format!(
                    "{} waits two minutes for the DevTab.Dev page to be opened ({how}).",
                    self.display_path
                )))
                .collect(),
        }
    }
}

/// A browser the companion can start (Arc is not supported): the Chromium ones, and Firefox, which `config.toml` and
/// `browser.json` never name (a companion before it would read neither file; `Layout::firefox`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserKind {
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Chromium,
    Firefox,
}

impl BrowserKind {
    /// The Chromium browsers: whose profile folders are looked up and whose command line takes a profile.
    pub const CHROMIUM: [BrowserKind; 5] = [
        BrowserKind::Chrome,
        BrowserKind::Edge,
        BrowserKind::Brave,
        BrowserKind::Vivaldi,
        BrowserKind::Chromium,
    ];

    /// The name in settings and commands.
    pub fn as_str(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "chrome",
            BrowserKind::Edge => "edge",
            BrowserKind::Brave => "brave",
            BrowserKind::Vivaldi => "vivaldi",
            BrowserKind::Chromium => "chromium",
            BrowserKind::Firefox => "firefox",
        }
    }

    /// The name people know it by.
    pub fn display_name(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "Google Chrome",
            BrowserKind::Edge => "Microsoft Edge",
            BrowserKind::Brave => "Brave",
            BrowserKind::Vivaldi => "Vivaldi",
            BrowserKind::Chromium => "Chromium",
            BrowserKind::Firefox => "Firefox",
        }
    }
}

/// Which build of the extension an opening starts: the store's, or the development (unpacked) one, whose ids are
/// the ones `devtab install-host --dev` allowed; `dev` exists only in a development build of the companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionChannel {
    Store,
    Dev,
}

/// What an opening does when no page of the extension is connected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhenClosed {
    /// Start the browser in the profile with the extension, on the extension's page.
    #[default]
    Start,
    /// Only tell the person; the opening waits for the page.
    Notify,
}

/// Where a pattern of the effective list of secret names comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecretFrom {
    /// The built-in list of secret names.
    BuiltIn,
    /// A built-in exception: a template without values (`.env.example`, …).
    BuiltInException,
    /// The person's own pattern (`[secrets] names`).
    Yours,
    /// The person's own exception (`[secrets] except`).
    YourException,
}

impl SecretFrom {
    /// In words, for the terminal.
    pub fn words(self) -> &'static str {
        match self {
            SecretFrom::BuiltIn => "built-in",
            SecretFrom::BuiltInException => "built-in exception",
            SecretFrom::Yours => "yours",
            SecretFrom::YourException => "your exception",
        }
    }
}

/// One pattern of the effective list of secret names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretPattern {
    pub pattern: String,
    pub from: SecretFrom,
    /// For the person's exception: the built-in patterns it takes names from (`.env` for an exception `.env`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsecrets: Vec<String>,
}

/// `secrets-list`, `secrets-add`, `secrets-except`: the effective list after the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretsShown {
    /// The built-in patterns, the built-in exceptions, the person's patterns, the person's exceptions, in this order.
    pub patterns: Vec<SecretPattern>,
    /// Whether the request changed `config.toml`.
    pub changed: bool,
}

/// How the server inside `devtabd` runs git (`[server] git`, `devtab server git`), read once when `devtabd` starts:
/// the server's environment is set then, and the server keeps the git it found for the whole process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerGit {
    /// Through `devtab-git` next to `devtabd` (`OPENIDEA_GIT`), which marks every descriptor above 2 close-on-exec
    /// and then runs git: nothing the companion is opening at that moment reaches git (S19). The default; without
    /// `devtab-git` the server is not started.
    #[default]
    DevtabGit,
    /// The server runs git itself: a descriptor another thread of `devtabd` is opening at that very moment may reach
    /// git (the known limitation of S19, `docs/security.md`).
    Direct,
}

impl ServerGit {
    /// The value in `config.toml` and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            ServerGit::DevtabGit => "devtab-git",
            ServerGit::Direct => "direct",
        }
    }
}

/// `server-git`: what `config.toml` says (from the next start), what this `devtabd` does, and whether the request
/// changed the setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerGitShown {
    pub setting: ServerGit,
    /// Absent when the supervisor was not started as `devtabd` (the tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<ServerGit>,
    /// Why this `devtabd` did not start its server (`devtab-git` asked for and missing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub changed: bool,
}

/// The line ends of the files the server creates (`[server] line_separator`, `devtab server line-separator`, D60):
/// written into the server's settings when `devtabd` starts it, so a change takes effect at the next start. Only new
/// files: a file that exists keeps its own line ends through every save. The project's `.editorconfig`,
/// `.gitattributes` and settings layer (`.openidea/settings.toml`, `editor.codeStyle.lineSeparator`) are stronger, in
/// this order (`devtabd::line_ends`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineSeparator {
    /// LF on every system, as the page sends text. The default.
    #[default]
    Lf,
    /// CRLF on every system.
    Crlf,
    /// The system's own: LF on macOS and Linux, CRLF on Windows.
    System,
}

impl LineSeparator {
    /// Every value, in the order of the help.
    pub const ALL: [LineSeparator; 3] = [
        LineSeparator::Lf,
        LineSeparator::Crlf,
        LineSeparator::System,
    ];

    /// The value in `config.toml` and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            LineSeparator::Lf => "lf",
            LineSeparator::Crlf => "crlf",
            LineSeparator::System => "system",
        }
    }

    /// Whether a new file gets CRLF on a system (`windows`: whether it is Windows; `cfg!(windows)` for this one).
    /// The tests ask for the other system too.
    pub fn crlf_on(self, windows: bool) -> bool {
        match self {
            LineSeparator::Lf => false,
            LineSeparator::Crlf => true,
            LineSeparator::System => windows,
        }
    }
}

/// `server-line-separator`: what `config.toml` says (from the next start), what this `devtabd` gave its server when
/// it started it, and whether the request changed the setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineSeparatorShown {
    pub setting: LineSeparator,
    /// What `config.toml` said before the request (the same as `setting` when nothing changed).
    pub before: LineSeparator,
    /// Absent when the supervisor was not started as `devtabd` (the tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<LineSeparator>,
    pub changed: bool,
}

/// What a link to a file outside the added projects does (`[integration.url] outside`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkOutside {
    /// Refused in a sentence: links open only files of the added projects (the default while the companion has no
    /// window of its own to ask in).
    #[default]
    Refuse,
    /// The companion's window asks the person ("Cancel" by default, two minutes); confirmed, the file opens
    /// read-only.
    Confirm,
}

/// What `open` did about the browser when no page was connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStart {
    /// `claimed` (a page claimed the opening after the browser was started, or after a page that connected
    /// meanwhile was told), `not-claimed` (started twice, no page claimed it: the person was told), `not-started`
    /// (`message` says why and what fixes it), `notify` (`when_closed = notify`: the person was told only).
    pub outcome: String,
    /// How many times the browser was started (0, 1 or 2).
    pub attempts: u32,
    /// The browser, when one was chosen.
    #[serde(default)]
    pub browser: Option<BrowserKind>,
    /// The profile folder, when one was chosen (none when the browser was started without one and opened the
    /// profile it used last).
    #[serde(default)]
    pub profile: Option<String>,
    /// What the person was told, when they were.
    #[serde(default)]
    pub message: Option<String>,
}

/// `browser-detect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserDetected {
    /// The extension ids looked for.
    pub extension_ids: Vec<String>,
    pub browsers: Vec<DetectedBrowser>,
    /// The browser and profile an opening would start now.
    #[serde(default)]
    pub chosen: Option<ChosenProfile>,
    /// Why none would be, and what fixes it.
    #[serde(default)]
    pub problem: Option<String>,
    /// Why the browser would be started without a profile, and how to choose one (with `chosen.how` `last-used`).
    #[serde(default)]
    pub note: Option<String>,
}

/// One browser of `browser-detect`: its data folder exists, or it is the one set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedBrowser {
    pub kind: BrowserKind,
    pub data_folder: String,
    /// The executable found or set.
    #[serde(default)]
    pub executable: Option<String>,
    pub profiles: Vec<DetectedProfile>,
    /// The profile folders were looked up by name only (`Default`, `Profile 1` to `Profile 100`): on macOS always,
    /// elsewhere when the listing was refused.
    #[serde(default)]
    pub by_name: bool,
    /// The system refused to list the data folder (macOS 27 and later keeps a protected browser's data closed to
    /// other programs).
    #[serde(default)]
    pub closed: bool,
    /// Firefox only, whose profiles are not looked into: whether a DevTab.Dev page has connected from it, so that the
    /// companion knows the page's address and can start Firefox on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_known: Option<bool>,
}

/// One profile folder of `browser-detect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedProfile {
    /// The folder's name (`Default`, `Profile 1`): what `devtab browser set --profile` takes.
    pub folder: String,
    /// The profile's visible name from the browser's `Local State`, cleaned; only to tell the profiles apart here
    /// (none where the profiles are looked up by name only: `Local State` is not read there).
    #[serde(default)]
    pub label: Option<String>,
    /// `store` (an `Extensions/<id>` folder), `unpacked` (only `Local Extension Settings/<id>`), or none.
    #[serde(default)]
    pub extension: Option<String>,
    /// A page's install number was found in the extension's own settings folder.
    #[serde(default)]
    pub install: bool,
}

/// The profile an opening starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChosenProfile {
    pub kind: BrowserKind,
    /// None with `how` `last-used`: the browser is started without a profile.
    #[serde(default)]
    pub folder: Option<String>,
    /// `setting` (`devtab browser set --profile`), `started` (a page claimed an opening there after the companion
    /// started the browser in it last), `only` (the one profile holding the extension), `install` (found by a
    /// page's install number), `remembered` (found so earlier), `last-used` (none: the browser opens the profile
    /// it used last), `last-connected` (Firefox, whose page was the last to connect: it opens the profile it chooses).
    pub how: String,
}

/// `browser-show` and `browser-set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserShown {
    #[serde(default)]
    pub kind: Option<BrowserKind>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub extension: Option<ExtensionChannel>,
    pub when_closed: WhenClosed,
    /// Whether this companion is a development build (`--extension dev` exists).
    pub dev_build: bool,
    /// Whether the request changed the settings.
    #[serde(default)]
    pub changed: bool,
    /// What the person should know about the settings just made (the extension is not in that profile now, …).
    #[serde(default)]
    pub notes: Vec<String>,
}

/// `integrate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrateShown {
    pub when_closed: WhenClosed,
    pub changed: bool,
}

/// An entry of the system `devtab integrate on|off` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IntegrationEntry {
    /// "Open With" in Finder: the helper's application bundle, registered with the system.
    OpenWith,
    /// Links of the companion's own scheme (`devtab://file/…`): the second helper bundle, registered with the
    /// system for the scheme.
    Url,
    /// Every entry: `open-with` and `url`.
    All,
}

/// `integrate-status`, `integrate-on`, `integrate-off` and `integrate-refresh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationShown {
    pub when_closed: WhenClosed,
    pub open_with: OpenWithShown,
    pub url: UrlShown,
    /// What the request did, one sentence each, in order.
    #[serde(default)]
    pub done: Vec<String>,
    /// Whether the request changed anything.
    #[serde(default)]
    pub changed: bool,
}

/// The entry "Open With".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // independent facts, each one line of `devtab integrate status`
pub struct OpenWithShown {
    /// `[integration.open_with] on`.
    pub on: bool,
    /// Where the helper is, or goes when it is turned on (`~/…`).
    pub place: String,
    /// Whether the helper is there.
    pub present: bool,
    /// Whether the system knows it; `None` when the system cannot tell, or nothing is there to ask about.
    #[serde(default)]
    pub known: Option<bool>,
    /// The file types it accepts (file name extensions; `*` is any).
    pub types: Vec<String>,
    /// Whether `types` is the default list.
    pub default_types: bool,
    /// Whether files whose name has no extension are accepted (`[integration.open_with] no_extension`).
    #[serde(default)]
    pub no_extension: bool,
    /// The assembled helper `on` copies, when this companion has one (`~/…`).
    #[serde(default)]
    pub source: Option<String>,
}

/// The entry of links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // independent facts, each one line of `devtab integrate status`
pub struct UrlShown {
    /// `[integration.url] on`.
    pub on: bool,
    /// Turned off by three cancels in a row within ten minutes, until `devtab integrate on url`.
    #[serde(default)]
    pub stopped: bool,
    /// The scheme (`devtab`).
    pub scheme: String,
    /// Where the helper of links is, or goes when it is turned on (`~/…`).
    pub place: String,
    pub present: bool,
    #[serde(default)]
    pub known: Option<bool>,
    /// The bundle identifiers of other applications the system lists for the scheme; `None` when it cannot tell.
    #[serde(default)]
    pub other_handlers: Option<Vec<String>>,
    /// What a link to a file outside the added projects does.
    pub outside: LinkOutside,
    /// Whether the companion can ask the person in a window of its own now (none in this version).
    #[serde(default)]
    pub can_confirm: bool,
    /// The assembled helper of links `on` copies (`~/…`).
    #[serde(default)]
    pub source: Option<String>,
}

/// One open file of `files-list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFileLine {
    pub id: String,
    pub display_path: String,
    /// `edit` or `read`.
    pub mode: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub executes: bool,
    /// `terminal`, `open-with` or `link`.
    pub via: String,
    pub opened_ms: u64,
}

/// `files-forget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesForgotten {
    /// The display paths of the files forgotten.
    pub forgotten: Vec<String>,
}

/// `files-policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesPolicyShown {
    /// `edit` or `read`.
    pub executes: String,
    /// Whether the request changed it.
    pub changed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_scratch_names_its_language_only_when_it_has_one_and_an_older_request_still_reads() {
        let older: AdminRequest =
            serde_json::from_str(r#"{"command":"scratch-new","open":true}"#).unwrap();
        assert_eq!(
            older,
            AdminRequest::ScratchNew {
                open: true,
                language: None,
                profile: None,
            }
        );
        assert_eq!(
            serde_json::to_value(&older).unwrap(),
            serde_json::json!({"command": "scratch-new", "open": true})
        );
        let with: AdminRequest =
            serde_json::from_str(r#"{"command":"scratch-new","open":false,"language":"rust"}"#)
                .unwrap();
        assert_eq!(
            with,
            AdminRequest::ScratchNew {
                open: false,
                language: Some("rust".into()),
                profile: None,
            }
        );
        let languages: AdminRequest =
            serde_json::from_str(r#"{"command":"scratch-languages"}"#).unwrap();
        assert_eq!(languages, AdminRequest::ScratchLanguages);
    }

    #[test]
    fn the_terminal_requests_read_as_devtab_and_the_menu_bar_send_them() {
        let set: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-set","position":"allow"}"#).unwrap();
        assert_eq!(
            set,
            AdminRequest::TerminalSet {
                position: TerminalPosition::Allow,
                via: None
            }
        );
        assert_eq!(
            serde_json::to_value(&set).unwrap(),
            serde_json::json!({"command": "terminal-set", "position": "allow"})
        );
        let from_menu: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-set","position":"off","via":"menu-bar"}"#)
                .unwrap();
        assert_eq!(
            from_menu,
            AdminRequest::TerminalSet {
                position: TerminalPosition::Off,
                via: Some("menu-bar".into())
            }
        );
        let end: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-end","page":true}"#).unwrap();
        assert_eq!(
            end,
            AdminRequest::TerminalEnd {
                session: None,
                page: true,
                without_view: false,
            }
        );
        assert!(TerminalPosition::Off < TerminalPosition::Watch);
        assert!(TerminalPosition::Watch < TerminalPosition::Allow);
        let reveal: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-reveal","notice":"n_q2x7aak3m9"}"#)
                .unwrap();
        assert_eq!(
            reveal,
            AdminRequest::TerminalReveal {
                notice: "n_q2x7aak3m9".into()
            }
        );
    }

    #[test]
    fn a_notice_of_the_supervisor_has_no_reveal_and_a_terminal_s_has_its_id() {
        let own = Notice {
            title: "DevTab.Dev".into(),
            body: "a message".into(),
            reveal: None,
        };
        assert_eq!(
            serde_json::to_value(&own).unwrap(),
            serde_json::json!({"title": "DevTab.Dev", "body": "a message"})
        );
        // An older supervisor's notice reads as one without it.
        let older: Notice = serde_json::from_str(r#"{"title":"t","body":"b"}"#).unwrap();
        assert_eq!(older.reveal, None);
        let terminal: Notice =
            serde_json::from_str(r#"{"title":"Terminal","body":"b","reveal":"n_q2x7aak3m9"}"#)
                .unwrap();
        assert_eq!(terminal.reveal.as_deref(), Some("n_q2x7aak3m9"));
    }

    #[test]
    fn sessions_without_a_view_in_requests_and_words() {
        let lost: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-lost-after","after":"8h"}"#).unwrap();
        assert_eq!(
            lost,
            AdminRequest::TerminalLostAfter {
                after: "8h".into(),
                via: None
            }
        );
        let end: AdminRequest =
            serde_json::from_str(r#"{"command":"terminal-end","without_view":true}"#).unwrap();
        assert_eq!(
            end,
            AdminRequest::TerminalEnd {
                session: None,
                page: false,
                without_view: true,
            }
        );
        // A request without it reads as before, and is written as before.
        let page = AdminRequest::TerminalEnd {
            session: None,
            page: true,
            without_view: false,
        };
        assert_eq!(
            serde_json::to_value(&page).unwrap(),
            serde_json::json!({"command": "terminal-end", "session": null, "page": true})
        );
        // menu_lines: the line of the menu bar and `devtab status`.
        let line = TerminalLine {
            position: TerminalPosition::Allow,
            sessions: 4,
            page_sessions: 3,
            without_view: 2,
            lost_after: Some(LostAfter::Hours24),
        };
        assert_eq!(
            line.words(),
            "Terminal: allowed · 4 sessions (3 from the page) · 2 without a view"
        );
        // An older supervisor's line has neither.
        let older: TerminalLine =
            serde_json::from_str(r#"{"position":"watch","sessions":1,"pageSessions":1}"#).unwrap();
        assert_eq!((older.without_view, older.lost_after), (0, None));
        assert_eq!(older.words(), "Terminal: watch only · 1 session");
        let shown = |after, by: &str| LostAfterShown {
            after,
            since_ms: 7,
            by: by.into(),
        };
        assert_eq!(
            shown(LostAfter::Hours24, "default").sentence("00:00"),
            "Sessions without a view end after 24 hours."
        );
        assert_eq!(
            shown(LostAfter::Hours8, "page").sentence("14:02"),
            "Sessions without a view end after 8 hours (set by the extension's page at 14:02)."
        );
        assert_eq!(
            shown(LostAfter::Never, "menu-bar").sentence("14:02"),
            "Sessions without a view are kept until you end them (set from the menu bar at 14:02)."
        );
        let set = |after| LostAfterSet {
            after,
            changed: true,
            warning: None,
        };
        assert_eq!(
            set(LostAfter::Hours8).sentence(),
            "Sessions without a view now end after 8 hours. Change it with devtab terminal lost-after \
             <15m|1h|8h|24h|1w|never>."
        );
        assert_eq!(
            set(LostAfter::Never).sentence(),
            "Sessions without a view are now kept until you end them. Change it with devtab terminal lost-after \
             <15m|1h|8h|24h|1w|never>."
        );
        assert_eq!(
            ended_without_view_words(3),
            "Ended 3 sessions that had no view."
        );
        assert_eq!(
            LostAfter::ALL.map(LostAfter::label),
            [
                "15 Minutes",
                "1 Hour",
                "8 Hours",
                "24 Hours",
                "1 Week",
                "Never"
            ]
        );
    }

    #[test]
    fn the_mirror_speaks_its_own_frames() {
        let open: AdminRequest = serde_json::from_str(
            r#"{"command":"terminal-mirror","title":"vim","columns":120,"rows":40}"#,
        )
        .unwrap();
        assert_eq!(
            open,
            AdminRequest::TerminalMirror {
                title: "vim".into(),
                columns: 120,
                rows: 40
            }
        );
        let frames = [
            (
                r#"{"kind":"output","data":"aGk="}"#,
                MirrorFrame::Output {
                    data: "aGk=".into(),
                },
            ),
            (
                r#"{"kind":"resize","columns":100,"rows":30}"#,
                MirrorFrame::Resize {
                    columns: 100,
                    rows: 30,
                },
            ),
            (r#"{"kind":"gap","bytes":5}"#, MirrorFrame::Gap { bytes: 5 }),
            (
                r#"{"kind":"exit","code":null}"#,
                MirrorFrame::Exit { code: None },
            ),
            (
                r#"{"kind":"exit","code":3221225786}"#,
                MirrorFrame::Exit {
                    code: Some(3_221_225_786),
                },
            ),
        ];
        for (text, frame) in frames {
            assert_eq!(serde_json::from_str::<MirrorFrame>(text).unwrap(), frame);
            assert_eq!(serde_json::to_string(&frame).unwrap(), text);
        }
        for bad in [
            r#"{"kind":"input","data":"aGk="}"#,
            r#"{"kind":"exit","code":0,"more":1}"#,
        ] {
            assert!(serde_json::from_str::<MirrorFrame>(bad).is_err(), "{bad}");
        }
        assert_eq!(
            serde_json::to_string(&MirrorClosed::Closed {
                reason: "position".into()
            })
            .unwrap(),
            r#"{"kind":"closed","reason":"position"}"#
        );
        assert!(mirror_title_ok("vim") && mirror_title_ok(&"x".repeat(64)));
        assert!(!mirror_title_ok("") && !mirror_title_ok(&"x".repeat(65)));
        assert!(!mirror_title_ok("a\u{1b}b"));
    }

    #[test]
    fn the_terminal_in_words() {
        let line = |position, sessions, page_sessions| {
            TerminalLine {
                position,
                sessions,
                page_sessions,
                without_view: 0,
                lost_after: None,
            }
            .words()
        };
        assert_eq!(
            line(TerminalPosition::Allow, 2, 1),
            "Terminal: allowed · 2 sessions (1 from the page)"
        );
        assert_eq!(
            line(TerminalPosition::Allow, 0, 0),
            "Terminal: allowed · no sessions"
        );
        assert_eq!(
            line(TerminalPosition::Allow, 1, 0),
            "Terminal: allowed · 1 session"
        );
        assert_eq!(
            line(TerminalPosition::Watch, 1, 0),
            "Terminal: watch only · 1 session"
        );
        assert_eq!(line(TerminalPosition::Off, 0, 0), "Terminal: off");
        let shown = |position, by: &str| TerminalShown {
            position,
            since_ms: 7,
            by: by.into(),
            changed: false,
            ended: 0,
            sessions: Vec::new(),
            warning: None,
            lost_after: None,
        };
        assert_eq!(
            shown(TerminalPosition::Off, "default").sentence("00:00"),
            "Terminal: off (the default)."
        );
        assert_eq!(
            shown(TerminalPosition::Allow, "terminal").sentence("14:05"),
            "Terminal: allowed since 14:05, set here."
        );
        assert_eq!(
            shown(TerminalPosition::Watch, "menu-bar").sentence("14:05"),
            "Terminal: watch only since 14:05, set from the menu bar."
        );
        assert_eq!(
            shown(TerminalPosition::Watch, "page").sentence("14:05"),
            "Terminal: watch only since 14:05, set by the extension's page."
        );
        assert_eq!(ended_words(1), "Ended 1 session the page had opened.");
        assert_eq!(ended_words(3), "Ended 3 sessions the page had opened.");
    }
}
