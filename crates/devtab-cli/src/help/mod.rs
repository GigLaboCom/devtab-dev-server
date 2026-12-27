//! The help of every command: what it does, what it changes on this machine, whether a person must be at the
//! machine, how to undo it, examples and exit codes. `tests/help.rs` fails when a command or flag has no help or
//! a command has no example; `docs/commands.md`, the man pages and the completions are generated from the same
//! definitions (`cargo run -p xtask -- gen-docs`).

pub const ROOT_ABOUT: &str = "The DevTab.Dev companion: lets the extension's Projects page read your local projects, and edit and commit in writable ones";

pub const ROOT_LONG: &str = "\
The DevTab.Dev companion lets the extension's Projects page look at local git repositories: the file tree, files, \
search, status, diffs and local history — and, in writable projects, save, create and rename files, put earlier \
versions back, and commit with your git (a commit runs the repository's hooks, as in your terminal). Nothing in a \
read-only project is run.

Each project you add is read-only (\"view\") or writable (\"mine\"). In a writable project the page may change, \
create and rename files, never secrets (.env, keys) or anything under .git; the companion keeps a copy of a file \
before every write, in its state folder. Deleting from the page goes to the Trash (the Recycle Bin on Windows) or not \
at all (delete = \"trash\", the only value, not changeable); on macOS and Linux this version has no Trash yet, so it is refused. You decide in your terminal: `devtab add` in a project's folder adds it read-only, `devtab add \
--write` writable, and `devtab trust <folder>` makes every project you add inside a folder writable. The page can \
only ask; what it asks outside trusted folders needs the companion's window, which this version does not have yet \
(the page then shows the command to run instead).

Pushing from the page sends the current branch to its remote with your git and your credentials; with \
\"Check for new commits\" (a fetch, only where a push may go) it is the only time the companion uses the network \
for a project. Besides them, a release build asks once a day for a newer version of itself (`devtab update`). \
The first push of a project to a remote needs your permission: `devtab push-allow` in the project's folder (the \
companion's window, in a later version). The page's Pull only fast-forwards to what was fetched.

It is three programs: `devtabd`, the supervisor, which runs the pinned OpenIDEA server inside itself, in its \
restricted mode, and decides what the browser may do; `devtab-host`, the relay the browser starts for the extension; and `devtab`, this \
command line. Two helpers sit beside them: `devtab-open` for Finder's Open With and links devtab:// \
(`devtab integrate`), and the menu bar program `devtab-menubar` (`devtab menubar`). Everything they keep is in ~/Library/Application Support/DevTab.Dev/.

Commands by group:
  Setting up:       init, install-host, uninstall
  Projects:         add, read-only, remove, list
  Browser profiles: profile list, profile rename, profile use, profile clear
  Trusted folders:  trust, untrust
  Push:             push-allow, push-forget
  Environment:      env capture, env show, env path-add, env keep
  History:          history purge, history exclude, history include
  Open files:       open, files list, files forget, files policy
  Scratches:        scratch new, scratch list, scratch open, scratch path, scratch dir
  Secrets:          secrets list, secrets add, secrets except
  Browser:          browser detect, browser set, browser show, browser open, integrate
  Running:          start, stop, status, pause, resume, resume-requests, server git,
                    server line-separator
  Menu bar:         menubar on, menubar off, menubar status
  Terminal:         terminal status, terminal allow, terminal watch, terminal off, terminal end,
                    terminal lost-after, terminal reveal, run
  Diagnosing:       doctor (--commit), journal, log status, log level, log tail, log path, log init,
                    log clear, about
  Shell:            completions, shell-integration

Documentation: docs/guide/ in the companion's repository; `devtab help <command>` for each command.";

pub const ROOT_AFTER: &str = "\
Examples:
  $ devtab init
  $ cd ~/code/app && devtab add
  $ devtab trust ~/work --name Work

Exit codes:
  0  done
  1  failed (the message says why and which command fixes it)
  2  wrong usage
  3  refused by the companion's rules, or not confirmed
  4  the companion is not running (`devtab start`, or `devtab init` the first time)";

pub const INIT_ABOUT: &str =
    "Set up the companion once: start its background agent and connect it to the browser";

#[cfg(not(windows))]
pub const INIT_LONG: &str = "\
One-time setup after installing; every step can be run again, and running init again breaks nothing.

Steps:
  1. Registers the launchd agent dev.devtab.companion (it starts devtabd now and at every login) and waits for it.
     On Windows it is a task of the Task Scheduler, registered again when the one there is another build's. A
     companion that was stopped is started, and the helpers `devtab integrate on` placed are copied again when they
     are another build's (nothing is turned on). On macOS and Linux a companion that runs another build than the
     installed devtabd (an update replaced it) is stopped and started again, so an update needs no `devtab stop`.
  2. Puts the companion's icon in the menu bar (the same as `devtab menubar on`); --no-menubar skips it.
  3. Registers the Native Messaging host in every browser found (the same as `devtab install-host`):
     for the extension from the browsers' stores, when this version knows its id there, and with
     --extension-id for a development one. With neither, the step is skipped.
  4. Captures the environment for git hooks from your login shell (the same as `devtab env capture`) and prints
     the PATH folders it took and the git it found.
  5. Asks whether to trust a folder of projects (for example ~/work) and its name; Enter skips. The answer goes
     through the same rules as `devtab trust`, and for a folder other than the current one you type its name to
     confirm.
  6. When run inside a git repository, offers to add it read-only (`devtab add`).
  7. Says how the companion updates itself: auto, which installs a new version when no terminal session is busy
     (`devtab update mode notify|off` changes it; nothing is written while it is the default).
  8. Prints the companion's state and what to do in the browser.
With --yes, or without a terminal, steps 5 and 6 are skipped: nothing is asked.

What changes on this machine:
  ~/Library/LaunchAgents/dev.devtab.companion.plist   the agent (loaded into launchd with `launchctl bootstrap`)
  ~/Library/LaunchAgents/dev.devtab.menubar.plist     the menu bar program's agent, unless --no-menubar
  <browser profile>/NativeMessagingHosts/dev.devtab.companion.json   one per browser, by step 3
  ~/Library/Application Support/DevTab.Dev/           the companion's state (created by devtabd); config.toml
                                                      gets the captured environment, and the trusted folder and
                                                      project if you answered yes
Your login shell runs once, in your home folder, to capture the environment; only PATH, LANG, LC_CTYPE and \
GNUPGHOME are kept.

No window asks you anything: the command itself is your consent.

To undo: `devtab untrust <folder>` and `devtab remove` for what step 5 and 6 added; `devtab menubar off`; \
`devtab install-host --remove`, then
  launchctl bootout gui/$(id -u)/dev.devtab.companion
  rm ~/Library/LaunchAgents/dev.devtab.companion.plist
(`devtab uninstall` does all of it, and removes the companion too).";

#[cfg(windows)]
pub const INIT_LONG: &str = "\
One-time setup after installing; every step can be run again, and running init again breaks nothing.

Steps:
  1. Registers the Task Scheduler task \\DevTab.Dev\\dev.devtab.companion (it starts devtabd now and at every
     sign-in) and waits for it; the task is registered again when the one there is another build's. A companion
     that was stopped is started, and the helpers `devtab integrate on` placed are copied again when they are
     another build's (nothing is turned on).
  2. Puts the companion's icon in the notification area (the same as `devtab menubar on`); --no-menubar skips it.
  3. Registers the Native Messaging host in every browser found (the same as `devtab install-host`):
     for the extension from the browsers' stores, when this version knows its id there, and with
     --extension-id for a development one. With neither, the step is skipped.
  4. Captures the environment for git hooks from the environment Windows built at sign-in (the same as
     `devtab env capture`; Windows has no login shell) and prints the PATH folders it took and the git it found.
  5. Asks whether to trust a folder of projects (for example ~/work) and its name; Enter skips. The answer goes
     through the same rules as `devtab trust`, and for a folder other than the current one you type its name to
     confirm.
  6. When run inside a git repository, offers to add it read-only (`devtab add`).
  7. Says how the companion updates itself: auto, which installs a new version when no terminal session is busy
     (`devtab update mode notify|off` changes it; nothing is written while it is the default).
  8. Prints the companion's state and what to do in the browser.
With --yes, or without a terminal, steps 5 and 6 are skipped: nothing is asked.

What changes on this machine (nothing under HKEY_LOCAL_MACHINE, no administrator):
  the task \\DevTab.Dev\\dev.devtab.companion of the Task Scheduler: the companion, at every sign-in
  HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run, value dev.devtab.menubar: the notification
    area program, unless --no-menubar
  HKCU\\Software\\<browser>\\NativeMessagingHosts\\dev.devtab.companion: one key per browser,
    by step 3, naming %LOCALAPPDATA%\\DevTab.Dev\\NativeMessagingHosts\\dev.devtab.companion.json
  %LOCALAPPDATA%\\DevTab.Dev\\: the companion's state (created by devtabd); config.toml gets the
    captured environment, and the trusted folder and project if you answered yes
The environment Windows built at sign-in is read once to capture it (or the shell SHELL names runs once, in your \
home folder, when set); only PATH, LANG, LC_CTYPE and GNUPGHOME are kept.

No window asks you anything: the command itself is your consent.

To undo: `devtab untrust <folder>` and `devtab remove` for what step 5 and 6 added; `devtab menubar off`; \
`devtab stop`; `devtab install-host --remove`, then
  schtasks /delete /tn \\DevTab.Dev\\dev.devtab.companion /f
For a development install, packaging\\uninstall-dev.ps1 does all of it:
  powershell -ExecutionPolicy Bypass -File packaging\\uninstall-dev.ps1";

pub const INIT_AFTER: &str = "\
Examples:
  Set up with the extension from the browser's store:
  $ devtab init

  Set up with the development build of the extension (its id is on chrome://extensions):
  $ devtab init --extension-id abcdefghijklmnopabcdefghijklmnop

  Set up without questions (a script, a session without a terminal):
  $ devtab init --yes

  See what would be written, without writing anything:
  $ devtab init --dry-run

  Without the icon in the menu bar:
  $ devtab init --no-menubar

Exit codes: 0 set up; 1 a step failed (the others are reported); 2 wrong usage.";

pub const ADD_ABOUT: &str =
    "Add a project: read-only, or writable with --write; the current folder by default";

pub const ADD_LONG: &str = "\
Adds a git repository to the companion. The extension's Projects page can then read it: the file tree (ignored \
files dimmed, .git never shown), files — secrets such as .env included, marked and read-only — search, git status, \
diffs and local history. Nothing in the project is run: no hooks, no language servers, no project settings.

Classes:
  view   read-only, the default outside trusted folders: the page reads, nothing more.
  mine   writable, with --write or inside a writable trusted folder (`devtab trust`): the page may also save,
         create and rename files — never secrets or anything under .git, a copy kept before each write — and
         commit, roll back and undo a commit with your git; a commit runs the repository's hooks — and push
         (the first push to each remote after `devtab push-allow`), check for new commits there (a fetch) and
         fast-forward to them (a pull).
An added project with --write becomes writable. A project you made read-only (`devtab read-only`) stays read-only \
inside a trusted folder until you run --write.

Without a window: the current folder or a folder inside it (your home folder as the current folder does not count: \
it says nothing about which project you mean); with --write also a folder inside a writable trusted folder. For \
another folder, --write asks you on this terminal to type the folder's name; without a terminal it is refused \
(another program could run devtab too). A read-only add needs no confirmation.

The folder must be a git repository (a .git folder, or a worktree whose main repository is added — and writable \
first, for --write), not your home folder or a folder above it, not inside ~/Library, ~/.ssh, ~/.gnupg, ~/.config, \
~/.aws or ~/.kube or a system folder, and on a local volume.

With several browser profiles, each has its own projects (`devtab help profile`). The project goes to the profiles \
named with --profile, else to the one of `devtab profile use`, else to the one whose page was active last; the command \
says which, and an open page of it shows the project at once. A folder another profile has already joins with the same \
id, class and history.

What changes on this machine: one entry in ~/Library/Application Support/DevTab.Dev/config.toml, and its id in \
profiles.json; the server starts keeping a local history of the project's files (in the companion's state folder).

What the browser page can do now: read every file of this project, secrets included; with --write, also save, \
create and rename its files (secrets and .git never), including files that run code such as hooks and .envrc.

To undo: `devtab read-only` takes writing back; `devtab remove` removes the project.";

pub const ADD_AFTER: &str = "\
Examples:
  Add the project you are in, read-only:
  $ cd ~/code/app && devtab add

  Add it writable (or make an added project writable):
  $ cd ~/code/app && devtab add --write

  Add a repository inside the current folder:
  $ cd ~/code && devtab add app

  Make a project in another folder writable (you type its name to confirm):
  $ devtab add --write ~/code/other

  Show it in two browser profiles:
  $ cd ~/code/app && devtab add --profile Work --profile Home

Exit codes: 0 added (or already added); 1 no such browser profile; 3 refused (the message says which rule) or not confirmed; 4 the companion \
is not running.";

pub const READ_ONLY_ABOUT: &str = "Make a project read-only (\"view\") at once";

pub const READ_ONLY_LONG: &str = "\
Makes a project read-only: the page can read it and nothing more. Lowering needs no confirmation, from anywhere. \
The project is remembered as made read-only by you: a trusted folder it lies in does not make it writable again, \
not even after a restart or another `devtab add`.

What changes on this machine: the project's entry in config.toml.

To undo: `devtab add --write` in the project's folder.";

pub const READ_ONLY_AFTER: &str = "\
Examples:
  $ cd ~/work/shop && devtab read-only
  $ devtab read-only p_abcdefgh23

Exit codes: 0 done (or already read-only); 1 no such project; 4 the companion is not running.";

pub const PROFILE_ABOUT: &str =
    "The browser profiles and what each shows: list them, name them, choose where new folders go";
pub const PROFILE_LONG: &str = "\
One companion serves the extension of every browser profile you use, and each profile has its own projects and \
scratches: a folder added in one does not appear in the other. A profile is known by a number its page names when it \
connects; the companion never looks into the browser for it. The first time a new profile connects while others are \
known, its page asks whether it is new or continues as one of them.

It keeps things apart for you, it does not guard them: every profile is yours, on your machine. A project's class \
(read-only or writable), its permissions to push, the trusted folders and the local history belong to the folder and \
are the same in every profile that has it.

  devtab profile list     the profiles: in which browser, how many projects and scratches, when last seen
  devtab profile rename   give one a name (the page's settings do the same)
  devtab profile use      choose where `devtab add`, `devtab scratch new` and the menu bar put things
  devtab profile clear    take out of one what another profile has too

`devtab add`, `devtab remove`, `devtab scratch new` and `devtab scratch list` take --profile.

What changes on this machine: profiles.json in ~/Library/Application Support/DevTab.Dev/ (`list` changes nothing). No \
project folder and no scratch is touched.

To undo: each command's help says how.";
pub const PROFILE_AFTER: &str = "\
Examples:
  $ devtab profile list
  $ devtab profile rename DevTabDev-3f2a Work
  $ devtab profile use Work
  $ devtab add --profile Work

Exit codes: 0 done; 1 no such profile; 3 a name the rules refuse, or one several profiles have; 4 the companion is \
not running.";

pub const PROFILE_LIST_ABOUT: &str = "List the browser profiles and what each has";
pub const PROFILE_LIST_LONG: &str = "\
Prints each browser profile the companion knows: its id, its name (its browser's, or DevTabDev- and 4 characters, until \
you name it), its browser (Chrome, Firefox and so on; two when one browser continues as the profile of another; - until \
its page has said it), how many projects and scratches it has, and whether its page is connected or when it last was. \
The last line says where a folder added without --profile goes. `devtab list` names the profiles of each project.

Changes nothing.";
pub const PROFILE_LIST_AFTER: &str = "\
Examples:
  $ devtab profile list

Exit codes: 0 listed; 1 profiles.json cannot be read (`devtab doctor` says what to do); 4 the companion is not running.";

pub const PROFILE_RENAME_ABOUT: &str = "Give a browser profile a name";
pub const PROFILE_RENAME_LONG: &str = "\
Gives a profile the name you type. Its open pages show it at once, a closed one when it connects next. A name can be \
given in the page's settings too; the later of the two counts. It is a name of DevTab.Dev's: the browser's own name of \
the profile is neither read nor changed. Two profiles may have the same name; the commands then need the id.

What changes on this machine: the name in profiles.json.

To undo: rename it back.";
pub const PROFILE_RENAME_AFTER: &str = "\
Examples:
  $ devtab profile rename DevTabDev-3f2a Work
  $ devtab profile rename b_abcdefgh23 \"Side projects\"

Exit codes: 0 renamed; 1 no such profile; 3 a name the rules refuse (empty, too long, or with one of / \\ : * ? \" < > |), \
or several profiles have the name given first; 4 the companion is not running.";

pub const PROFILE_USE_ABOUT: &str = "Choose the browser profile new folders and scratches go to";
pub const PROFILE_USE_LONG: &str = "\
Folders and scratches you add from the terminal, the menu bar and Open With go to this profile when --profile names \
none. Without a choice they go to the profile whose page was active last. What a page adds always goes to its own.

A folder or a scratch that came without a profile (added by an older version of the companion, or put there by hand) \
goes to this profile too when the companion starts; without a choice, to every one.

What changes on this machine: `use` in profiles.json.

To undo: `devtab profile use --none`.";
pub const PROFILE_USE_AFTER: &str = "\
Examples:
  $ devtab profile use Work
  $ devtab profile use --none

Exit codes: 0 done; 1 no such profile; 3 several profiles have that name; 4 the companion is not running.";

pub const PROFILE_CLEAR_ABOUT: &str = "Take out of a browser profile what another profile has too";
pub const PROFILE_CLEAR_LONG: &str = "\
After an update every browser profile has all the projects and scratches there were. This empties one of what the \
others have as well: nothing is removed from the companion. What only this profile has stays in it and is printed, so \
that nothing is lost; remove those one by one.

What changes on this machine: the lists of this profile in profiles.json. Its open pages show it at once.

To undo: `devtab add --profile <name>` in a project's folder brings the project back to the profile. A scratch cannot \
be put back into a profile yet: it stays in the others.";
pub const PROFILE_CLEAR_AFTER: &str = "\
Examples:
  $ devtab profile clear Home

Exit codes: 0 done (also when there was nothing to take out); 1 no such profile; 3 several profiles have that name; 4 \
the companion is not running.";

pub const TRUST_ABOUT: &str =
    "Trust a folder: projects added inside it are writable without asking; or list trusted folders";

pub const TRUST_LONG: &str = "\
Names a folder of projects you trust: a project you add inside it — with `devtab add`, or the page with \"Add \
project\" — is added without a window and is writable (\"mine\"); with --read-only, added without a window but \
read-only. A project counts as inside when its real folder (symlinks resolved) lies \
inside the trusted folder's real folder, at any depth; a symlink inside that leads out does not count. Nothing \
appears on the page by itself: a project shows only after it is added.

Each folder has a name the page groups projects by (default: the folder's own name; 1–40 characters, unique). \
Run trust again on a trusted folder to rename it (--name) or change its mode.

Refused as too broad: /, your home folder and the folders above it, /Users, /Volumes and volume roots, system \
folders, ~/Library, ~/Desktop, ~/Documents, ~/Downloads, the companion's state, ~/.ssh, ~/.config and the like. \
A folder with more than 50 repositories or on a network volume is trusted with a warning. The page can list \
trusted folders but never create, change or remove one.

For a folder other than the current one (or a folder inside it; your home folder as the current folder does not \
count), trusting it writable asks you on this terminal to type its name; without a terminal it is refused. \
--read-only and --name need no confirmation.

What changes on this machine: the folder in ~/Library/Application Support/DevTab.Dev/config.toml; projects \
already added inside it become writable (unless you made them read-only).

What the browser page can do now: save, create and rename files in every project added inside the folder — \
including repositories cloned into it later — and add projects inside it without asking you.

To undo: `devtab untrust <folder>`; `devtab trust <folder> --read-only` keeps the folder but takes writing back.";

pub const TRUST_AFTER: &str = "\
Examples:
  Trust two folders of projects, each with a name:
  $ devtab trust ~/work --name Work
  $ devtab trust ~/self --name Self

  Trust the folder you are in, without being asked:
  $ cd ~/work && devtab trust .

  Keep projects inside read-only, added without a window:
  $ devtab trust ~/clients --read-only

  Rename a trusted folder, make it writable again:
  $ devtab trust ~/clients --name Clients --writable

  List the trusted folders:
  $ devtab trust --list

Exit codes: 0 done; 3 refused (the message says which rule) or not confirmed; 4 the companion is not running.";

pub const UNTRUST_ABOUT: &str =
    "Stop trusting a folder; projects writable only through it become read-only";

pub const UNTRUST_LONG: &str = "\
Removes a trusted folder. Projects that were writable only through it become read-only at once; projects made \
writable on their own (`devtab add --write`, the companion's window) stay writable. Nothing is removed from the \
projects list and nothing in the folder is touched. Lowering needs no confirmation.

What changes on this machine: the folder leaves config.toml.

To undo: `devtab trust <folder>`.";

pub const UNTRUST_AFTER: &str = "\
Examples:
  $ devtab untrust ~/work
  $ devtab untrust Work

Exit codes: 0 done; 1 no such trusted folder; 4 the companion is not running.";

pub const ENV_ABOUT: &str =
    "The environment git and its hooks run with: capture it, show it, add folders and variables";

#[cfg(not(windows))]
pub const ENV_LONG: &str = "\
When the Projects page commits in a writable project, the companion runs your git, and git runs the repository's \
hooks; hooks need your tools (node, npx, linters) on PATH. The companion takes PATH and a few named variables from \
your login shell once, when you say so, and keeps them; it never reads your shell in the background. Git and the \
hooks get only: the captured PATH, LANG, LC_CTYPE and GNUPGHOME, the names you keep, HOME, USER, LOGNAME, SHELL, \
TMPDIR, SSH_AUTH_SOCK, GIT_TERMINAL_PROMPT=0, GIT_EDITOR=:, GIT_PAGER=cat and SSH_ASKPASS_REQUIRE=never.

  devtab env capture    run your login shell now and keep PATH, LANG, LC_CTYPE, GNUPGHOME (and kept names)
  devtab env show       print what was captured and added
  devtab env path-add   put a folder in front of PATH, for every project or one
  devtab env keep       keep a variable: a name from your shell, or NAME=VALUE for one project

What changes on this machine: `capture`, `path-add` and `keep` write config.toml; `show` changes nothing.

To undo: capture again after changing your shell's startup files; `path-add --remove`, `keep --remove`.";

#[cfg(windows)]
pub const ENV_LONG: &str = "\
When the Projects page commits in a writable project, the companion runs your git, and git runs the repository's \
hooks; hooks need your tools (node, npx, linters) on PATH. The companion takes PATH and a few named variables from \
the environment Windows built at sign-in (or the shell SHELL names, when set) once, when you say so, and keeps them; it never reads them in the background. Git and the \
hooks get only: the captured PATH, LANG, LC_CTYPE and GNUPGHOME, the names you keep, HOME, USER, LOGNAME, SHELL, \
TMPDIR, SSH_AUTH_SOCK, GIT_TERMINAL_PROMPT=0, GIT_EDITOR=:, GIT_PAGER=cat and SSH_ASKPASS_REQUIRE=never.

  devtab env capture    capture now and keep PATH, LANG, LC_CTYPE, GNUPGHOME (and kept names)
  devtab env show       print what was captured and added
  devtab env path-add   put a folder in front of PATH, for every project or one
  devtab env keep       keep a variable: a name from the capture, or NAME=VALUE for one project

What changes on this machine: `capture`, `path-add` and `keep` write config.toml; `show` changes nothing.

To undo: capture again after changing your environment; `path-add --remove`, `keep --remove`.";

pub const ENV_AFTER: &str = "\
Examples:
  $ devtab env capture
  $ devtab env show
  $ devtab env path-add --project . ~/.nvm/versions/node/v22.12.0/bin
  $ devtab env keep --project . NODE_ENV=development

Exit codes: 0 done; 1 the capture failed or the name or folder is refused (the message says why); 3 refused (a \
project other than the current folder's without a terminal to confirm on); 4 the companion is not running.";

pub const ENV_PATH_ADD_ABOUT: &str =
    "Put a folder in front of PATH for git and its hooks, in every project or one";

#[cfg(not(windows))]
pub const ENV_PATH_ADD_LONG: &str = "\
For what your login shell's PATH does not give: a version manager that sets PATH only inside a project (nvm with an \
.nvmrc, mise without shims), a tool installed somewhere of its own. The folder goes in front of the captured PATH \
when git and the hooks run: with --project only for that project (its folder or id), otherwise for every project. \
Project folders come first, then folders for every project, then the captured PATH.

The folder must be an absolute path without `:`, `.` or `..`. A folder inside an added project is refused unless \
you add --inside-project: hooks run in the project's root, and a PATH into the project runs programs from its own \
files (anything the page wrote there too). Folders inside projects that come from the captured PATH are dropped.

For a project other than the one of your current folder, you type the project's folder name on this terminal to \
confirm; without a terminal it is refused.

What changes on this machine: the folder in config.toml.

To undo: the same command with --remove.";

#[cfg(windows)]
pub const ENV_PATH_ADD_LONG: &str = "\
For what the captured PATH does not give: a version manager that sets PATH only inside a project (nvm with an \
.nvmrc, mise without shims), a tool installed somewhere of its own. The folder goes in front of the captured PATH \
when git and the hooks run: with --project only for that project (its folder or id), otherwise for every project. \
Project folders come first, then folders for every project, then the captured PATH.

The folder must be an absolute path without `:`, `.` or `..`. A folder inside an added project is refused unless \
you add --inside-project: hooks run in the project's root, and a PATH into the project runs programs from its own \
files (anything the page wrote there too). Folders inside projects that come from the captured PATH are dropped.

For a project other than the one of your current folder, you type the project's folder name on this terminal to \
confirm; without a terminal it is refused.

What changes on this machine: the folder in config.toml.

To undo: the same command with --remove.";

pub const ENV_PATH_ADD_AFTER: &str = "\
Examples:
  For the project you are in:
  $ cd ~/code/app && devtab env path-add --project . ~/.nvm/versions/node/v22.12.0/bin

  For every project:
  $ devtab env path-add /opt/tools/bin

  Take it away:
  $ devtab env path-add --remove /opt/tools/bin

Exit codes: 0 done; 1 the folder is refused or no such project; 3 not confirmed; 4 the companion is not running.";

#[cfg(not(windows))]
pub const ENV_KEEP_NAME: &str =
    "NAME to take from your login shell (every project), or NAME=VALUE with --project";

#[cfg(windows)]
pub const ENV_KEEP_NAME: &str = "NAME to take from the environment Windows built at sign-in (every project), or NAME=VALUE with --project";

#[cfg(not(windows))]
pub const ENV_KEEP_ABOUT: &str = "Keep a variable for git and its hooks: a name from your login shell, or NAME=VALUE for one project";

#[cfg(windows)]
pub const ENV_KEEP_ABOUT: &str = "Keep a variable for git and its hooks: a name from the captured environment, or NAME=VALUE for one project";

#[cfg(not(windows))]
pub const ENV_KEEP_LONG: &str = "\
Without --project, NAME is taken from your login shell at every capture, besides PATH, LANG, LC_CTYPE and \
GNUPGHOME (run `devtab env capture` afterwards to take its value now). With --project, NAME=VALUE is set for that \
project only — what direnv would set inside it (.envrc is never loaded by the companion).

Refused, because they change what git runs, where git looks or what a program loads: every GIT_* name \
(GIT_CONFIG_COUNT, GIT_DIR, GIT_SSH_COMMAND, …), DYLD_*, NODE_OPTIONS, BASH_ENV, ENV, PYTHONSTARTUP, PERL5OPT, \
RUBYOPT, XDG_CONFIG_HOME, SSH_ASKPASS*. Refused because the companion sets them itself: HOME, USER, LOGNAME, SHELL, \
TMPDIR, SSH_AUTH_SOCK, GIT_TERMINAL_PROMPT, GIT_EDITOR, GIT_PAGER, SSH_ASKPASS_REQUIRE; PATH is changed with \
`devtab env path-add`.

For a project other than the one of your current folder, you type the project's folder name on this terminal to \
confirm; without a terminal it is refused. Values are kept in config.toml (0600) and shown by `devtab env show`: do \
not keep secrets this way.

What changes on this machine: the name (and value) in config.toml.

To undo: the same command with --remove and the name only.";

#[cfg(windows)]
pub const ENV_KEEP_LONG: &str = "\
Without --project, NAME is taken from the environment Windows built at sign-in (or the shell SHELL names, when set) at every capture, besides PATH, LANG, LC_CTYPE and \
GNUPGHOME (run `devtab env capture` afterwards to take its value now). With --project, NAME=VALUE is set for that \
project only — what direnv would set inside it (.envrc is never loaded by the companion).

Refused, because they change what git runs, where git looks or what a program loads: every GIT_* name \
(GIT_CONFIG_COUNT, GIT_DIR, GIT_SSH_COMMAND, …), DYLD_*, NODE_OPTIONS, BASH_ENV, ENV, PYTHONSTARTUP, PERL5OPT, \
RUBYOPT, XDG_CONFIG_HOME, SSH_ASKPASS*. Refused because the companion sets them itself: HOME, USER, LOGNAME, SHELL, \
TMPDIR, SSH_AUTH_SOCK, GIT_TERMINAL_PROMPT, GIT_EDITOR, GIT_PAGER, SSH_ASKPASS_REQUIRE; PATH is changed with \
`devtab env path-add`.

For a project other than the one of your current folder, you type the project's folder name on this terminal to \
confirm; without a terminal it is refused. Values are kept in config.toml (0600) and shown by `devtab env show`: do \
not keep secrets this way.

What changes on this machine: the name (and value) in config.toml.

To undo: the same command with --remove and the name only.";

#[cfg(not(windows))]
pub const ENV_KEEP_AFTER: &str = "\
Examples:
  Take JAVA_HOME from your login shell for every project:
  $ devtab env keep JAVA_HOME && devtab env capture

  Set a variable for the project you are in:
  $ cd ~/code/app && devtab env keep --project . NODE_ENV=development

  Forget it:
  $ devtab env keep --project . --remove NODE_ENV

Exit codes: 0 done; 1 the name or value is refused or no such project; 3 not confirmed; 4 the companion is not \
running.";

#[cfg(windows)]
pub const ENV_KEEP_AFTER: &str = "\
Examples:
  Take JAVA_HOME from the captured environment for every project:
  $ devtab env keep JAVA_HOME && devtab env capture

  Set a variable for the project you are in:
  $ cd ~/code/app && devtab env keep --project . NODE_ENV=development

  Forget it:
  $ devtab env keep --project . --remove NODE_ENV

Exit codes: 0 done; 1 the name or value is refused or no such project; 3 not confirmed; 4 the companion is not \
running.";

#[cfg(not(windows))]
pub const ENV_CAPTURE_ABOUT: &str = "Capture PATH and named variables from your login shell now";

#[cfg(windows)]
pub const ENV_CAPTURE_ABOUT: &str =
    "Capture PATH and named variables from the environment Windows built at sign-in now";

#[cfg(not(windows))]
pub const ENV_CAPTURE_LONG: &str = "\
The supervisor runs your login shell (SHELL, or your account's shell) as `-ilc`, in your home folder — not here: \
version managers read the current folder's settings — with stdin closed, and gives it 10 seconds. It keeps only \
PATH (empty and relative entries dropped), LANG, LC_CTYPE and GNUPGHOME, and remembers the first git on that PATH. \
Everything else your shell prints, tokens and keys included, is dropped at once: never stored, never logged.

The page can ask for the same (\"capture again\"); that needs the companion's window, which this version does not \
have.

What changes on this machine: the captured values and their time in config.toml.

To undo: capture again.";

#[cfg(windows)]
pub const ENV_CAPTURE_LONG: &str = "\
Windows has no login shell: the supervisor takes the environment Windows gave the companion at sign-in, not \
this terminal's. When SHELL names a shell, it runs that one instead as \
`-ilc`, in your home folder, with stdin closed, and gives it 10 seconds. It keeps only \
PATH (empty and relative entries dropped), LANG, LC_CTYPE and GNUPGHOME, and remembers the first git on that PATH. \
Everything else it finds or a shell prints, tokens and keys included, is dropped at once: never stored, never logged.

The page can ask for the same (\"capture again\"); that needs the companion's window, which this version does not \
have.

What changes on this machine: the captured values and their time in config.toml.

To undo: capture again.";

pub const ENV_CAPTURE_AFTER: &str = "\
Examples:
  $ devtab env capture

Exit codes: 0 captured; 1 the shell did not finish or printed nothing; 4 the companion is not running.";

pub const ENV_SHOW_ABOUT: &str = "Print the captured environment and what was added to it";

#[cfg(not(windows))]
pub const ENV_SHOW_LONG: &str = "\
Prints when the environment was captured, the PATH folders in order, LANG, LC_CTYPE, GNUPGHOME and kept names if \
set, the git found, the login shell the companion runs to capture, and the folders and variables added for every \
project and for single projects.

Changes nothing.";

#[cfg(windows)]
pub const ENV_SHOW_LONG: &str = "\
Prints when the environment was captured, the PATH folders in order, LANG, LC_CTYPE, GNUPGHOME and kept names if \
set, the git found, the shell the companion runs to capture (none: the environment Windows built at sign-in), and the folders and variables added for every \
project and for single projects.

Changes nothing.";

pub const ENV_SHOW_AFTER: &str = "\
Examples:
  $ devtab env show

Exit codes: 0 printed; 4 the companion is not running.";

pub const PUSH_ALLOW_ABOUT: &str =
    "Let the page push the project of the current folder to a remote (the first push needs it)";

pub const PUSH_ALLOW_LONG: &str = "\
Allows the extension's Projects page to push the project of the current folder (a writable one) to a remote: \
the remote you name, or the one a push of the current branch goes to — its upstream's remote, or for a branch \
without one `branch.<name>.pushRemote`, `remote.pushDefault`, the only remote, `origin`. A push sends the current \
branch only, never forced, never skipping the pre-push hook, never tags, with your git's own credentials (its \
credential helper, your ssh agent); nothing ever asks for a password on the page.

The permission is for the remote's push address as it is now, after `url.<base>.insteadOf` and `pushInsteadOf`: \
when the address changes (you change it, a file your git configuration includes changes it), the next push needs \
your permission again. It is forgotten when the project is made read-only (`devtab read-only`, the page's \
\"read-only\", the trusted folder that made it writable removed), when it is removed, and by `devtab push-forget`. \
Without it, the page's first push answers with this command; the companion's window will ask instead in a later \
version. The page also answers with this command when the remote's address has control, invisible or bidirectional \
characters, which a window would not show plainly: look at the address first (`git remote -v`); this command prints \
it with those characters written out (`\\u{202e}`).

The same permission lets the page check for new commits there (\"Check for new commits\": a fetch of that remote \
with your git's credentials, running no hook of the project), when the remote's fetch address is on the same host \
as the push address allowed (for a local path, the same address); a fetch has no permission of its own.

What changes on this machine: config.toml keeps the remote's name and a hash of its push address (never the \
address, which may carry a token).

To undo: `devtab push-forget` in the project's folder.";

pub const PUSH_ALLOW_AFTER: &str = "\
Examples:
  Allow pushes to the remote the current branch goes to:
  $ cd ~/work/shop && devtab push-allow

  Allow pushes to the remote named upstream:
  $ cd ~/work/shop && devtab push-allow upstream

Exit codes: 0 done (or already allowed); 3 refused (not in a writable project, no such remote, no remote can be \
chosen); 4 the companion is not running.";

pub const PUSH_FORGET_ABOUT: &str =
    "Forget the page's permissions to push the project of the current folder";

pub const PUSH_FORGET_LONG: &str = "\
Forgets what `devtab push-allow` (or the companion's window) allowed for the project of the current folder: \
the permission for the remote you name, or every one. The page's next push to such a remote needs your permission \
again, and so does a fetch from the page (\"Check for new commits\"), which goes only where a push may. Pushes \
and fetches already made are not touched.

What changes on this machine: the project's permissions leave config.toml.

To undo: `devtab push-allow` in the project's folder.";

pub const PUSH_FORGET_AFTER: &str = "\
Examples:
  Forget every permission of the project you are in:
  $ cd ~/work/shop && devtab push-forget

  Forget only the one for origin:
  $ cd ~/work/shop && devtab push-forget origin

Exit codes: 0 done (also when there was nothing to forget); 3 refused (not in a writable project); 4 the \
companion is not running.";

pub const RESUME_REQUESTS_ABOUT: &str =
    "Accept the page's requests for confirmation again after three declines";

pub const RESUME_REQUESTS_LONG: &str = "\
When you decline three of the page's requests in the companion's window within ten minutes, the companion stops \
showing the page's requests (the page is told to use the terminal) until you run this. It is also reset when the \
companion restarts.

What changes on this machine: nothing on disk; the running companion accepts the page's requests again.

To undo: decline three requests again.";

pub const RESUME_REQUESTS_AFTER: &str = "\
Examples:
  $ devtab resume-requests

Exit codes: 0 done; 4 the companion is not running.";

pub const PAUSE_ABOUT: &str = "Switch writing off everywhere: the page keeps reading, but writes nothing until `devtab resume`";

pub const PAUSE_LONG: &str = "\
Pauses every write the page can make, in every project and every open file: saving, creating files and folders, \
renaming, deleting, restoring from history, committing, rolling back, undoing a commit, and writing an open file. \
Each of them is refused with `paused`, and the page shows the command that turns writing on again. Reading goes \
on: the tree, files, search, status, diffs and history. Making a project read-only or removing it still works (they \
only take rights away), and so do the page's requests to you. A write that had already started finishes.

The page can pause writing too (its own switch), but only you, in a terminal, can turn it on again. The pause is \
kept when the companion restarts or the computer reboots, until `devtab resume`. `devtab status` and `devtab \
doctor` show it; the journal records who paused and when writing came back on.

What changes on this machine: pause.json in the companion's state folder (removed by `devtab resume`); the pages \
that are connected are told.

To undo: devtab resume";

pub const PAUSE_AFTER: &str = "\
Examples:
  Stop all writes while you look at something:
  $ devtab pause
  $ devtab status

Exit codes: 0 paused (or already paused); 4 the companion is not running.";

pub const RESUME_ABOUT: &str = "Switch writing on again after `devtab pause` or the page paused it";

pub const RESUME_LONG: &str = "\
Turns writing on again: the page can save, create, rename, delete, restore, commit, roll back, undo a commit and \
write open files again, as the project's class and the rules allow. It does not matter who paused — you with \
`devtab pause` or the page; only this command, typed in a terminal, resumes. It prints who had paused and how long \
ago.

What changes on this machine: pause.json leaves the companion's state folder; the pages that are connected are told.

To undo: devtab pause";

pub const RESUME_AFTER: &str = "\
Examples:
  $ devtab resume

Exit codes: 0 writing is on (or was not paused); 1 the pause could not be ended (the message says why); 4 the \
companion is not running.";

pub const TERMINAL_ABOUT: &str = "The terminal in the extension's page: off, watch only, or allowed; who set it and the sessions";

pub const TERMINAL_LONG: &str = "\
One setting guards the terminal in the extension's page, for every project and every page:

  devtab terminal off      no terminal (the default until you choose)
  devtab terminal watch    watch only: the page shows the sessions you start with devtab run,
                           and types nothing
  devtab terminal allow    the page opens shells on this computer and types into them as you
  devtab terminal lost-after
                           after how long a session the page opened ends once no page shows it
                           (24 hours until you choose)
  devtab terminal status   the position, since when, who set it, and the sessions
  devtab terminal end      end one session, or every session the page opened
  devtab terminal reveal   bring the terminal of a notification to the front (the menu bar does it
                           on a click)

The menu bar's icon switches it too, and so may the extension's page; the extension decides when it offers that. \
Allowing it (`watch` or `allow` from `off`, `allow` from `watch`) needs a process the system says is not sandboxed: \
where it cannot tell, the companion refuses and `devtab doctor` says why. Turning it down always works. Without a \
command, it prints the status.

What changes on this machine: `off`, `watch` and `allow` write terminal.json in the companion's state folder (the \
position, when and who set it; it stays across restarts); `lost-after` writes terminal-lost.json beside it; `end` \
ends sessions; `status` changes nothing.

To undo: set the position you had before (`devtab terminal status` shows it); `devtab terminal off` turns it off.";

pub const TERMINAL_AFTER: &str = "\
Examples:
  Where it stands and who set it:
  $ devtab terminal

  Let the page open shells:
  $ devtab terminal allow

  Turn it off again:
  $ devtab terminal off

Exit codes: 0 done; 3 refused (a process whose sandboxing the system cannot tell may not allow it); 4 the \
companion is not running.";

pub const RUN_ABOUT: &str = "Run a program in this terminal and show its screen in the extension's page, which never types into it";

pub const RUN_LONG: &str = "\
Runs the program here, in this terminal, as it runs without devtab: you type into it, it has this terminal's size, \
it ends as it would, and devtab run ends with its exit code. Everything after -- is the program and its arguments, \
as you would type them.

It also shows the program's screen in the browser while the terminal is set to watch or allow; the page can never \
type into it. devtab run keeps the program's pseudo terminal itself and sends the companion only a copy of what the \
program prints; when the copy cannot keep up, a part of it is left out — the program never waits for the browser. \
With the terminal off, or without the companion, the program runs all the same and one line on stderr says that it \
is not shown. When the terminal is turned off or the companion stops, the browser stops showing it, one line says \
so, and the program goes on.

What changes on this machine: nothing is written. While the program runs, the companion keeps the last 4 MiB of its \
output in memory, and the last 256 KiB for 30 minutes after; the journal has a line when it starts and when it ends, never the \
program, its arguments, its title or its output.

To undo: end the program as you would anyway; `devtab terminal off` stops showing every session.";

pub const RUN_AFTER: &str = "\
Examples:
  Edit a file and watch it in the browser:
  $ devtab run -- vim notes.md

  A build, under a title of its own:
  $ devtab run --title build -- npm run build

Exit codes: the program's own (128 and the signal's number when a signal ended it); 2 wrong usage; 127 the program \
could not be started.";

pub const TERMINAL_STATUS_ABOUT: &str =
    "Print the terminal's position, since when, who set it last, and its sessions";

pub const TERMINAL_STATUS_LONG: &str = "\
Prints the position — off, watch only or allowed — since when and who set it last: here (`devtab terminal`), from \
the menu bar, or by the extension's page; `off (the default)` when nobody has set it yet. The next line says after \
how long a session the page opened ends once no page shows it (`devtab terminal lost-after`), and who set that. Then \
one line per session: its id, who started it (the page, or you with devtab run), whether it runs, its title, its \
size, when it started and how many pages show it; for a session of the page that no page shows, since when and when \
it ends. Changes nothing.";

pub const TERMINAL_STATUS_AFTER: &str = "\
Examples:
  $ devtab terminal status
  $ devtab terminal

Exit codes: 0 done; 4 the companion is not running.";

pub const TERMINAL_ALLOW_ABOUT: &str = "Allow the terminal: the extension's page can open shells on this computer and type into them as you";

pub const TERMINAL_ALLOW_LONG: &str = "\
Allows the terminal in the extension's page: it can open shells on this computer, as you, and type into them — \
anything you could type in a terminal of your own, in any folder. The page also shows the sessions you start with \
devtab run. Only a process the system says is not sandboxed may allow it: where the system cannot tell, the \
companion refuses (exit code 3) and `devtab doctor` says why.

What changes on this machine: terminal.json in the companion's state folder (the position, when and who set it).

To undo: devtab terminal off (it also ends the sessions the page opened), or devtab terminal watch.";

pub const TERMINAL_ALLOW_AFTER: &str = "\
Examples:
  $ devtab terminal allow

Exit codes: 0 allowed (or already allowed); 3 refused (a process whose sandboxing the system cannot tell); 4 the \
companion is not running.";

pub const TERMINAL_WATCH_ABOUT: &str =
    "Watch only: the page shows the sessions you start with devtab run, and types nothing";

pub const TERMINAL_WATCH_LONG: &str = "\
Sets the terminal to watch only: the extension's page shows the sessions you start yourself with devtab run, and \
types nothing into them; it opens no shell. From `allow` it ends the shells the page opened. From `off` it needs a \
process the system says is not sandboxed, as `allow` does.

What changes on this machine: terminal.json in the companion's state folder (the position, when and who set it).

To undo: devtab terminal off, or devtab terminal allow.";

pub const TERMINAL_WATCH_AFTER: &str = "\
Examples:
  $ devtab terminal watch

Exit codes: 0 done (or already watch only); 3 refused (a process whose sandboxing the system cannot tell); 4 the \
companion is not running.";

pub const TERMINAL_OFF_ABOUT: &str =
    "Turn the terminal off: the page opens no shell and shows no session";

pub const TERMINAL_OFF_LONG: &str = "\
Turns the terminal in the extension's page off: the page opens no shell, types nothing and shows no session; the \
sessions the page opened end. It always works, from any process: it only takes rights away.

What changes on this machine: terminal.json in the companion's state folder (the position, when and who set it); \
the sessions the page opened end.

To undo: devtab terminal allow, or devtab terminal watch (the ended sessions do not come back).";

pub const TERMINAL_OFF_AFTER: &str = "\
Examples:
  $ devtab terminal off

Exit codes: 0 off (or already off); 4 the companion is not running.";

pub const TERMINAL_LOST_AFTER_ABOUT: &str = "Set after how long a session the page opened ends once no page shows it: 15m, 1h, 8h, 24h, 1w or never";

pub const TERMINAL_LOST_AFTER_LONG: &str = "\
A shell the extension's page opened lives in the companion, not in the tab: when the last page that shows it \
closes, the session is kept — without a view — so that a page can show it again. This sets how long it is kept: \
15 minutes, 1 hour, 8 hours, 24 hours (the default), 1 week, or never (until you end it). The time runs from the \
moment the last page stopped showing it, not from its last output, and it ends whether or not a program still runs \
in it; after a sleep of the computer the page gets a few minutes to come back first. Sessions you start with devtab \
run are never ended so. The menu bar sets it too, and so may the extension's page; the last one wins. \
`devtab terminal status` shows it and when each session without a view ends.

What changes on this machine: terminal-lost.json in the companion's state folder (the setting, when and who set \
it; it stays across restarts).

To undo: set the one you had before (`devtab terminal status` shows it); 24h is the default.";

pub const TERMINAL_LOST_AFTER_AFTER: &str = "\
Examples:
  Keep them for a working day:
  $ devtab terminal lost-after 8h

  Keep them until you end them:
  $ devtab terminal lost-after never

Exit codes: 0 done (also when it was set so already); 2 wrong usage; 4 the companion is not running.";

pub const TERMINAL_END_ABOUT: &str = "End a session by its id, every session the page opened (--page), or the ones no page shows (--without-view)";

pub const TERMINAL_END_LONG: &str = "\
Ends one session — its id comes from `devtab terminal status` — or, with --page, every session the extension's page \
opened, or, with --without-view, every session the page opened that no page shows now. The programs in it are told \
to stop (as when a terminal's window closes), and stopped if they do not. The position stays as it is.

What changes on this machine: the sessions end.

To undo: an ended session does not come back; the page can open a new one while the terminal is allowed.";

pub const TERMINAL_END_AFTER: &str = "\
Examples:
  $ devtab terminal end t_k3m9q2x7aa
  $ devtab terminal end --page
  $ devtab terminal end --without-view

Exit codes: 0 done (also when there was no such session: it says so); 4 the companion is not running.";

pub const TERMINAL_REVEAL_ABOUT: &str =
    "Tell the page that asked for a terminal's notification to bring that terminal to the front";

pub const TERMINAL_REVEAL_LONG: &str = "\
The extension's page may ask the companion for a system notification about one of its terminal sessions — a program \
waits for you, a command finished — which the menu bar program shows. A click on it runs this: the page that asked \
is told to bring the session's tab to the front. The menu bar program lets the browser come to the front first; \
this command does not. The companion remembers the last 64 notifications until it restarts; for an older one, or \
when that page has closed, it says so and nothing happens.

What changes on this machine: nothing; the page shows the terminal.

To undo: nothing to undo.";

pub const TERMINAL_REVEAL_AFTER: &str = "\
Examples:
  $ devtab terminal reveal n_q2x7aak3m9

Exit codes: 0 done (also when no page waits for that notification: it says so); 4 the companion is not running.";

pub const SHELL_INTEGRATION_ABOUT: &str =
    "Print the marks of prompts and commands for your shell's start file (DevTab.Dev's terminal)";

pub const SHELL_INTEGRATION_LONG: &str = "\
Prints a script for bash, zsh, fish or PowerShell that marks each prompt and each command in the terminal of the \
extension's page (OSC 133), so that the page can tell when a command finished and with which exit code. The \
companion adds the same marks itself to the shells the page opens when the page asks, without your files; add \
them to your start file instead when you start shells yourself (devtab run), or when your start files change the \
prompt in a way the companion's marks miss. The script does nothing outside DevTab.Dev's terminal \
(TERM_PROGRAM=DevTab.Dev), nothing a second time in one shell, and writes no file. Nothing is written by the \
command itself.

  bash, at the end of ~/.bashrc:
    eval \"$(devtab shell-integration bash)\"
  zsh, at the end of ~/.zshrc:
    eval \"$(devtab shell-integration zsh)\"
  fish, in ~/.config/fish/config.fish:
    devtab shell-integration fish | source
  PowerShell, in $PROFILE:
    devtab shell-integration pwsh | Out-String | Invoke-Expression

What changes on this machine: nothing; your start file, when you add the line.

To undo: remove the line from your start file.";

pub const SHELL_INTEGRATION_AFTER: &str = "\
Examples:
  $ echo 'eval \"$(devtab shell-integration zsh)\"' >> ~/.zshrc
  $ devtab shell-integration bash

Exit codes: 0.";

pub const REMOVE_ABOUT: &str =
    "Remove a project from the companion (nothing in the project is touched)";

pub const REMOVE_LONG: &str = "\
Removes a project: the browser page no longer sees it. The project's folder is not touched. Its local history \
stays in the companion's state folder, and adding the same folder again gives the project its old id back. The \
companion's server closes the project and its index of the project's names (for completion and navigation by \
name) is deleted; the server builds it anew if the project is added again.

Without --profile the project leaves every browser profile. With it, only that one: while another profile has the \
project, nothing else changes; when none has it any more, it is removed as without the flag.

What changes on this machine: the entry leaves config.toml (its id is remembered for that folder) and profiles.json; \
server-home/data/index/<key>/ of the project is deleted. Taken out of one profile of several: profiles.json only.

To undo: `devtab add` in the project's folder.";

pub const REMOVE_AFTER: &str = "\
Examples:
  Remove the project you are in:
  $ cd ~/code/app && devtab remove

  Remove a project by its id (from `devtab list`):
  $ devtab remove p_abcdefgh23

  Take it out of one browser profile, and leave it in the others:
  $ cd ~/code/app && devtab remove --profile Work

Exit codes: 0 removed; 1 no such project or browser profile; 3 that profile does not have the project; 4 the companion is not running.";

pub const LIST_ABOUT: &str = "List the projects with their class, state and folder";

pub const LIST_LONG: &str = "\
Prints each added project: its id, its class (view: read-only; mine: writable), how it got that class (terminal, \
dialog — the companion's window, location — a trusted folder, person — you made it read-only), its state (open, \
missing when the folder moved or is gone, error), its folder, the trusted folder it lies in in [brackets] and the \
browser profiles that have it in (parentheses).

Changes nothing.";

pub const LIST_AFTER: &str = "\
Examples:
  $ devtab list

Exit codes: 0 listed; 4 the companion is not running.";

pub const STATUS_ABOUT: &str =
    "Show whether the companion and its server run, and how many projects it has";

pub const STATUS_LONG: &str = "\
Prints the companion's version, who started it (launchd or a terminal), the state of the pinned OpenIDEA server \
inside it (running, restarting, refused) and its version, the number of projects and of open browser connections, \
whether writing is on or paused (by whom, how long ago; `devtab pause`, `devtab resume`), any problem, and last the \
product's website when the build has its address. With --verbose, also where the server comes from — OpenIDEA's \
repository and the commit it is built from — and how it runs git (`devtab server git`).

Changes nothing. For a full check use `devtab doctor`.";

pub const STATUS_AFTER: &str = "\
Examples:
  $ devtab status
  $ devtab status --verbose

Exit codes: 0 running; 4 not running.";

pub const SERVER_ABOUT: &str =
    "The OpenIDEA server inside the companion: how it runs git, the line ends of new files";

pub const SERVER_LONG: &str = "\
The companion runs the pinned OpenIDEA server inside devtabd, in its restricted mode (`devtab status --verbose` shows \
its version and commit). These commands set how that server runs git and the line ends of the files it creates.

  devtab server git              whether the server runs git through devtab-git (the default) or directly
  devtab server line-separator   the line ends of new files: lf (the default), crlf or system

What changes on this machine: `git --use` writes `[server] git` in config.toml, `line-separator --use` writes \
`[server] line_separator`. Both take effect when the companion starts again.

To undo: `devtab server git --use devtab-git`, `devtab server line-separator --use lf` (the defaults), then restart \
the companion.";

pub const SERVER_AFTER: &str = "\
Examples:
  $ devtab server git
  $ devtab server git --use direct
  $ devtab server line-separator --use crlf

Exit codes: 0 done; 1 config.toml could not be written; 4 the companion is not running.";

pub const SERVER_GIT_ABOUT: &str =
    "Choose whether the server runs git through devtab-git or directly";

pub const SERVER_GIT_LONG: &str = "\
The server inside the companion runs git for some of the page's reads: a file's log, and the status, a file at a \
commit or the changed lines when its own reading of the repository is not enough. With --use devtab-git (the \
default) it runs devtab-git, a second name of devtab next to devtabd, which closes every file and socket of the \
companion's process except the standard streams and then runs git (/usr/bin/git) with the same arguments. With --use \
direct the server runs git itself, and a pipe or socket the companion is making at that very moment may reach git: on \
macOS one is kept out of new programs only a moment after it is made (a known limitation, docs/security.md). Either \
way git runs nothing a repository names.

The companion reads the setting when it starts: a change takes effect after `devtab stop` and `devtab start`, and the \
command says so. When the setting asks for devtab-git and it is missing, the server is not started; `devtab status` \
and `devtab doctor` say why and how to repair it. Without --use the command prints the setting and what the running \
companion does.

What changes on this machine: `[server] git` in config.toml.

To undo: run it again with the other value, then restart the companion.";

pub const SERVER_GIT_AFTER: &str = "\
Examples:
  Let the server run git itself, from the next start:
  $ devtab server git --use direct
  $ devtab stop && devtab start

  Through devtab-git again (the default):
  $ devtab server git --use devtab-git

  Print the setting:
  $ devtab server git

Exit codes: 0 done; 1 config.toml could not be written; 4 the companion is not running.";

pub const SERVER_LINE_SEPARATOR_ABOUT: &str =
    "Choose the line ends of the files the page creates: LF, CRLF or the system's";

pub const SERVER_LINE_SEPARATOR_LONG: &str = "\
The page sends text with LF line ends. A file that exists keeps its own line ends through every save, whatever this \
setting says; the setting decides the line ends of a file the server creates — `file.create` from the page, a file \
restored from history after it was deleted — and of an empty file the page writes text into.

  lf       LF on every system (the default)
  crlf     CRLF on every system
  system   the system's own: LF on macOS and Linux, CRLF on Windows

The project's own settings are stronger, in this order — the first that has a say decides:

  1. .editorconfig       `end_of_line` of the sections that match the file (in its folder and the folders above, \
up to `root = true`)
  2. .gitattributes      `eol=crlf` or `eol=lf` for the file's path; `text` or `text=auto` without `eol` is the \
system's line ends (git's own answer, `git check-attr`)
  3. the project layer   `editor.codeStyle.lineSeparator` in the project's .openidea/settings.toml: lf, crlf or system
  4. this setting

Different line ends by kind of file (`*.bat` with CRLF, `*.sh` with LF) come only from .editorconfig or \
.gitattributes, which match paths. Your own git settings `core.autocrlf` and `core.eol` are not read: git applies them \
when you commit or check out, not to the file the page makes.

The companion writes the setting into its server's settings when it starts the server: a change takes effect after \
`devtab stop` and `devtab start`, and the command says so. Without --use it prints the setting and what the running \
companion gives new files. `devtab doctor` shows it too.

What changes on this machine: `[server] line_separator` in config.toml.

To undo: run it again with the value it had (the command prints it), then restart the companion.";

pub const SERVER_LINE_SEPARATOR_AFTER: &str = "\
Examples:
  New files with CRLF, from the next start:
  $ devtab server line-separator --use crlf
  $ devtab stop && devtab start

  The system's line ends (CRLF on Windows only):
  $ devtab server line-separator --use system

  LF again (the default):
  $ devtab server line-separator --use lf

  Print the setting:
  $ devtab server line-separator

Exit codes: 0 done; 1 config.toml could not be written; 4 the companion is not running.";

pub const DOCTOR_ABOUT: &str =
    "Check the installation and the running companion, and say what to fix";

pub const DOCTOR_LONG: &str = "\
Checks, and prints one line per check (ok, warn or fail):
  - the launchd agent's file and whether launchd has it loaded;
  - the Native Messaging host manifests in each browser and the extension ids they allow (a development id is a \
warning), and Firefox when it is there and not registered;
  - on Linux, with a Firefox from a Snap: whether the system keeps a no to its question if Firefox may start the \
companion, and the command to be asked again;
  - the relay and the supervisor binaries;
  - from the running supervisor: the permissions of its folders and sockets (0700 and 0600), the server's state, \
version and commit, the line ends of new files (`devtab server line-separator`), that the server trusts nothing, \
whether sandboxed processes can be recognised, that this version \
has no confirmation window, whether writing is paused (and by whom), whether the page's requests are off, the captured environment, trusted folders that \
moved, each project's state, class and volume.

With --commit <PATH|ID>, it also checks a writable project's commit: it prints the environment git and the hooks \
get (the PATH folders and the variable names), the hooks present, and runs the project's pre-commit hook the way a \
commit would — `git hook run pre-commit`, with a temporary index holding HEAD, within the commit's time limit — and \
prints what it printed. When the hook cannot find a program, it names it and says how to add its folder. The hook \
really runs: whatever it does, it does.

Project folders are not printed unless --verbose. Changes nothing. (The hook --commit runs does what it does when \
you commit in a terminal.)";

pub const DOCTOR_AFTER: &str = "\
Examples:
  $ devtab doctor
  $ devtab doctor --verbose
  $ cd ~/code/app && devtab doctor --commit .

Exit codes: 0 nothing failed; 1 a check failed; 4 the companion is not running (the local checks are still printed).";

pub const JOURNAL_ABOUT: &str = "Print the companion's action journal (no paths, no contents)";

pub const JOURNAL_LONG: &str = "\
Prints the last lines of the action journal: time, channel (browser or devtab), method, project id, outcome and \
duration. The journal never holds paths, file contents, git output or identities. It lives in \
~/Library/Application Support/DevTab.Dev/journal/ and rotates at 1 MiB (five files).

Changes nothing.";

pub const JOURNAL_AFTER: &str = "\
Examples:
  $ devtab journal
  $ devtab journal --lines 200

Exit codes: 0 printed; 4 the companion is not running.";

pub const LOG_ABOUT: &str = "The companion's debug log: its levels, its lines, its files";

pub const LOG_LONG: &str = "\
The companion's debug log says what devtabd did and what went wrong, for you and for a bug report: its start and \
stop, the OpenIDEA server inside it, refusals, failures, and at the level debug every call of the page. It is not \
the action journal (`devtab journal`), which records what was done.

The log is logs/devtabd.log in ~/Library/Application Support/DevTab.Dev/ (folder 0700, files 0600): JSON Lines by \
default, one record per line (time, level, target, message, fields such as conn and call), or text. It never holds \
the contents of files, tokens or values of fields named like secrets; a path is written relative to its project \
(p_<id>:src/a.rs), any other path as <path>, the home folder as ~. It rotates at 4 MiB, five files kept, and the \
whole folder keeps to 64 MiB.

What it writes is set in ~/Library/Application Support/DevTab.Dev/logging.toml (`devtab log init` writes one with \
every setting explained); without it the defaults hold. The companion picks up a change within a few seconds, at once \
when `devtab log` made it. A mistake in the file never stops the companion: `devtab doctor` names it.

  devtab log status   the levels in effect, where they come from, the files and their sizes
  devtab log level    change the levels (writes [filter] directives in logging.toml)
  devtab log tail     the last lines of the log, as text; -f follows it
  devtab log browser  accept the extension's diagnostics (logs/browser.log), or stop
  devtab log path     the folder of the logs
  devtab log init     write logging.toml with the defaults
  devtab log clear    delete the logs (not the journal)

What changes on this machine: `level`, `browser` and `init` write logging.toml; `clear` deletes the logs. The other \
commands change nothing.

To undo: `devtab log level --reset`, or delete logging.toml.";

pub const LOG_AFTER: &str = "\
Examples:
  $ devtab log status
  $ devtab log level devtabd::git=debug
  $ devtab log tail -f
  $ open \"$(devtab log path)\"

Exit codes: 0 done; 1 failed (the message says why); 2 wrong usage (a bad directive).";

pub const LOG_STATUS_ABOUT: &str = "Print the debug log's levels, its files and their sizes";

pub const LOG_STATUS_LONG: &str = "\
Prints the levels in effect and where they come from (logging.toml, the defaults, or DEVTAB_LOG in the environment \
of a devtabd started in a terminal), the format, how the files rotate, each file of the logs folder with its size, \
whether records from the extension are accepted and from which level (with how many were written and dropped), \
and what is wrong in logging.toml. When the \
companion is not running, it prints what logging.toml says, which the companion takes when it starts.

Changes nothing.";

pub const LOG_STATUS_AFTER: &str = "\
Examples:
  $ devtab log status

Exit codes: 0 printed; 1 logging.toml or the logs folder cannot be read.";

pub const LOG_LEVEL_ABOUT: &str = "Change the debug log's levels";

pub const LOG_LEVEL_LONG: &str = "\
Sets the levels of the debug log: [filter] directives in logging.toml, written with the rest of the file and its \
comments kept (the file is created with the defaults first when there is none). The running companion takes them \
at once.

Each directive is a level for everything else, or target=level; a directive for a target already there replaces it. \
Levels: trace, debug, info, warn, error, off. A target takes every target it starts: devtabd is the supervisor \
(devtabd::api its calls, devtabd::git its git, devtabd::snapshots its history), ide is the OpenIDEA server inside it \
(ide_host, ide_lsp, …). Careful: devtab would take devtabd and devtab_host both. The default is warn,devtabd=info.

At debug the log has a line for every call of the page (method, project id, outcome, duration) and the server's \
details, which may be many; the companion keeps the folder to its budget (64 MiB by default).

What changes on this machine: [filter] directives in ~/Library/Application Support/DevTab.Dev/logging.toml (0600).

To undo: `devtab log level --reset`.";

pub const LOG_LEVEL_AFTER: &str = "\
Examples:
  Every call of the page, and the companion's git in detail:
  $ devtab log level devtabd=debug devtabd::git=debug

  The server's informational lines too:
  $ devtab log level ide=info

  Back to the defaults:
  $ devtab log level --reset

Exit codes: 0 done (the companion took it, or takes it when it starts); 1 logging.toml cannot be read or written; \
2 wrong usage (a bad directive).";

pub const LOG_TAIL_ABOUT: &str = "Print the last lines of the companion's debug log";

pub const LOG_TAIL_LONG: &str = "\
Prints the last lines of the logs, oldest first, reading the rotated files too when the current one is shorter: \
devtabd.log and the extension's records in browser.log (`devtab log browser on`), in the order of their time; \
--source companion or --source browser prints one of them. Each JSON record is printed as one line of text (time, \
level, target, message, fields; a record of the extension as \"browser: …\", its own fields as fields.<name>); \
--json prints the lines as they are. --level keeps a level and above, --conn the records of one connection of the \
page — the page's calls of one tab and what that page itself logged. With --follow it keeps printing lines as they \
are written, across a rotation, until Ctrl-C. The files are read directly: the companion need not be running. \
Characters that could hide or forge text on a terminal are printed as \\u{…}.

Changes nothing.";

pub const LOG_TAIL_AFTER: &str = "\
Examples:
  $ devtab log tail
  $ devtab log tail --lines 200 --level warn
  $ devtab log tail -f --conn 7
  $ devtab log tail --source browser --level warn
  $ devtab log tail --json | jq .msg

Exit codes: 0 printed (or followed until Ctrl-C); 1 the log cannot be read.";

pub const LOG_BROWSER_ABOUT: &str = "Accept the extension's diagnostics, or stop accepting them";

pub const LOG_BROWSER_LONG: &str = "\
Turns on or off the records the extension's pages send to the companion (`log.write`): what the page logged — a \
save retried, a call that failed — next to the companion's own lines of the same connection. Off by default; the \
page cannot turn it on, and sends nothing until you do (and its own setting, Settings > Projects & Companion, allows \
it).

The page's records are untrusted input. They go to logs/browser.log only — never to devtabd.log or the journal — with \
the target browser and src \"browser\", the companion's time and the connection's number (never the page's own); \
as text they read \"browser: …\". They are cleaned like the companion's own (the home folder as ~, tokens and \
fields named like secrets as ***, a path in the message as <path>), cut when long, limited to 600 records a minute \
for all pages together, not written below 2 GiB of free space, and browser.log keeps to its own 8 MiB with its \
rotated files. What is dropped is said once a minute in devtabd.log. --level sets the most detail taken (warn by \
default); a directive browser=<level> in [filter] can make it stricter, never looser.

A page connected before you turn it on sees it in its state and sends once it connects again; turning it off stops \
every page at once.

What changes on this machine: [browser] accept (and level, with --level) in \
~/Library/Application Support/DevTab.Dev/logging.toml (0600); the running companion takes it at once.

To undo: `devtab log browser off`; `devtab log clear` deletes what was written.";

pub const LOG_BROWSER_AFTER: &str = "\
Examples:
  $ devtab log browser on
  $ devtab log browser on --level debug
  $ devtab log tail --source browser
  $ devtab log browser off

Exit codes: 0 done (the companion took it, or takes it when it starts); 1 logging.toml cannot be read or written.";

pub const LOG_PATH_ABOUT: &str = "Print the folder of the companion's logs";

pub const LOG_PATH_LONG: &str = "\
Prints the folder that holds the companion's logs: devtabd.log (the supervisor and the OpenIDEA server inside it), \
browser.log (the extension's records, once `devtab log browser on`) and devtabd.stderr.log (what devtabd wrote to its \
stderr under launchd: a panic before its log started), each with its rotated files, and devtab-menubar.stderr.log \
(what the menu bar program wrote to its stderr). The menu bar's Open Logs Folder opens the same folder. The \
companion need not be running.

Changes nothing.";

pub const LOG_PATH_AFTER: &str = "\
Examples:
  $ devtab log path
  Open it in Finder:
  $ open \"$(devtab log path)\"

Exit codes: 0 printed.";

pub const LOG_INIT_ABOUT: &str = "Write logging.toml with the defaults, each setting explained";

pub const LOG_INIT_LONG: &str = "\
Writes ~/Library/Application Support/DevTab.Dev/logging.toml with the default setting and a comment on every key: \
the levels ([filter]), the format and the time ([output]), the sizes ([files]), what records may hold ([privacy]), \
and records from the extension ([browser], off). The defaults are what the companion uses \
without the file, so writing it changes nothing in the log until you edit it. An existing file is left as it is \
unless --force. The running companion reads it at once.

What changes on this machine: ~/Library/Application Support/DevTab.Dev/logging.toml (0600).

To undo: delete logging.toml (the defaults hold again).";

pub const LOG_INIT_AFTER: &str = "\
Examples:
  $ devtab log init
  $ devtab log init --force

Exit codes: 0 written; 1 it exists (without --force) or cannot be written.";

pub const LOG_CLEAR_ABOUT: &str = "Delete the companion's logs (not the journal)";

pub const LOG_CLEAR_LONG: &str = "\
Deletes every file of the logs folder: devtabd.log, browser.log and their rotated files, and the files of earlier \
versions (server.log); devtabd.stderr.log and devtab-menubar.stderr.log are emptied, as launchd keeps them open. The action journal (`devtab journal`) is not \
touched. The running companion starts a new devtabd.log with its next record. On a terminal it asks first; without \
one, or with --yes, it does not ask (without a terminal it needs --yes).

What changes on this machine: the files in ~/Library/Application Support/DevTab.Dev/logs/ are deleted.

To undo: nothing brings them back (Time Machine may have a copy).";

pub const LOG_CLEAR_AFTER: &str = "\
Examples:
  $ devtab log clear
  $ devtab log clear --yes

Exit codes: 0 deleted; 1 a file could not be deleted; 3 not confirmed (or no terminal and no --yes).";

pub const INSTALL_HOST_ABOUT: &str =
    "Register the companion with the browsers (Native Messaging host manifests)";

pub const INSTALL_HOST_LONG: &str = "\
Writes the Native Messaging host manifest dev.devtab.companion.json into each browser found (Google Chrome, Chrome \
Beta, Chrome Canary, Chromium, Brave, Microsoft Edge, Firefox), so that the extension can reach the relay devtab-host. \
The manifest names the relay's path and the extension ids allowed to connect; nothing else can connect. Firefox reads \
its manifests from a folder of its own, and the extension has one id there, for every build. On Linux a Firefox from \
a Snap is registered the same way; the system asks once whether it may start the companion.

Without an id it allows the extension from the browsers' stores, by the ids this version knows there (a version that \
knows none asks for one). A development id allowed before stays allowed.

An unpacked (development) extension has no fixed id unless its manifest has a key: give the id shown on \
chrome://extensions with --dev --extension-id. It is allowed beside the stores', in place of the development id given \
before. The id is checked: 32 letters a to p.

What changes on this machine:
  <browser profile>/NativeMessagingHosts/dev.devtab.companion.json   one per browser found
  ~/Library/Application Support/Mozilla/NativeMessagingHosts/dev.devtab.companion.json   for Firefox
  ~/Library/Application Support/DevTab.Dev/host.toml                 the allowed origins and the manifests written

What the browser can do now: the extension with that id can connect to the companion and read the projects you \
added. Running it again replaces the manifests.

To undo: `devtab install-host --remove`.";

pub const INSTALL_HOST_AFTER: &str = "\
Examples:
  Register the extension from the browser's store in every browser found:
  $ devtab install-host

  Register the development extension in every browser found:
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop

  Register it for a browser profile folder of your own (a test profile):
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop --browser-dir ~/test-profile

  See what would be written:
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop --dry-run

  Remove every manifest written:
  $ devtab install-host --remove

Exit codes: 0 done; 1 nothing could be written; 2 wrong usage (a bad id).";

pub const UNINSTALL_ABOUT: &str =
    "Remove the companion from this account; your projects and history stay unless --purge";

pub const UNINSTALL_LONG: &str = "\
Undoes `devtab init` and the install, whichever way it was installed: the one-command install script, an archive put \
in place by hand, or packaging/install-dev.sh. On macOS and Linux; on Windows, remove it as the install guide says.

Steps, each run even when one before it failed:
  1. Takes DevTab.Dev out of Finder's Open With and stops links devtab:// (the same as
     `devtab integrate off all`). A companion that does not run is started for it when one of
     them was ever turned on.
  2. Takes the companion's icon out of the menu bar (the same as `devtab menubar off`).
  3. Stops the companion (the same as `devtab stop`).
  4. Removes the browsers' host manifests (the same as `devtab install-host --remove`): the
     extension can no longer reach the companion.
  5. Unloads the launchd agent dev.devtab.companion and removes its file (Linux: the systemd
     user unit).
  6. Removes ~/.local/bin/devtab when it links into the state folder, and the line marked
     \"# DevTab.Dev\" that the install script added to a shell's startup file (~/.zshrc,
     ~/.bashrc, ~/.bash_profile, ~/.bash_login, ~/.profile, fish's conf.d/devtab.fish);
     nothing else in those files changes.
  7. Removes the programs from the state folder: bin/, bin.previous/, and what updates
     downloaded (versions/, updates/).
With --purge the whole state folder goes too: your projects list, settings, local history, the \
scratches kept there, the journal and the logs. Your projects' own files and their git history are \
never touched.

What changes on this machine:
  ~/Library/LaunchAgents/dev.devtab.companion.plist             removed
  ~/Library/LaunchAgents/dev.devtab.menubar.plist               removed
  <browser profile>/NativeMessagingHosts/dev.devtab.companion.json   removed, one per browser
  ~/.local/bin/devtab, the marked line of a startup file        removed
  ~/Library/Application Support/DevTab.Dev/bin/                 removed, with bin.previous/,
                                                                versions/ and updates/
  ~/Library/Application Support/DevTab.Dev/                     kept; removed with --purge

--purge asks first on this terminal; --yes skips the question (for scripts). Without a terminal and without --yes, \
--purge is refused and nothing is removed.

To undo: install the companion again and run `devtab init`; without --purge, your projects and history are still \
there. What --purge deleted cannot be brought back.";

pub const UNINSTALL_AFTER: &str = "\
Examples:
  Remove the companion, keeping your projects list and local history:
  $ devtab uninstall

  See what would be removed:
  $ devtab uninstall --dry-run

  Remove it with everything it kept, without a question:
  $ devtab uninstall --purge --yes

Exit codes: 0 removed; 1 a step failed (the others were still done; the message says which); 3 --purge was not \
confirmed.";

pub const START_ABOUT: &str = "Start the companion through launchd";

pub const START_LONG: &str = "\
Asks launchd to start the agent dev.devtab.companion (`launchctl kickstart`) and waits until it answers. The agent \
must be registered first (`devtab init`). The extension starts the companion the same way when it is not running. \
When the menu bar's icon is on (`devtab menubar on`) but gone after its Quit, it is started too. On Linux and \
Windows that is whenever its autostart entry exists, even if the system's own switch turned the start at login off \
(X-GNOME-Autostart-enabled=false, Task Manager's Startup apps); an entry deleted with Hidden=true counts as none.

Changes nothing on disk.

To undo: `devtab stop`.";

pub const START_AFTER: &str = "\
Examples:
  $ devtab start

Exit codes: 0 running; 1 it did not start (see `devtab doctor`).";

pub const STOP_ABOUT: &str = "Stop the companion and its server";

pub const STOP_LONG: &str = "\
Stops devtabd: it closes the server's input (the server's normal stop), waits for it, removes its sockets and exits. \
launchd does not restart it after a clean stop; it starts again at the next login, by `devtab start`, or when the \
extension connects. The menu bar's icon stays, dimmed (its Quit stops both).

Changes nothing on disk except the removed sockets.

To undo: `devtab start`.";

pub const STOP_AFTER: &str = "\
Examples:
  $ devtab stop

Exit codes: 0 stopped; 4 it was not running.";

pub const ABOUT_ABOUT: &str = "Print versions, licences, and the pinned server's notices";

pub const ABOUT_LONG: &str = "\
Prints the companion's version and licence (Fair Core License, Version 1.0, ALv2 Future License: FCL-1.0-ALv2), \
the version of the OpenIDEA server inside devtabd and the commit of OpenIDEA it is built from, and where the \
server's licence (Apache License 2.0) and notices are, and the product's links the build has: the website, the \
source on GitHub, what is new in this version (its release on GitHub) and where to report a problem; with --licence, prints the companion's licence and the server's licence and notice in full, and names the file of the notices of the third-party parts built into the server.

Changes nothing.";

pub const ABOUT_AFTER: &str = "\
Examples:
  $ devtab about
  $ devtab about --licence

Exit codes: 0.";

pub const COMPLETIONS_ABOUT: &str = "Print shell completions for devtab";

pub const COMPLETIONS_LONG: &str = "\
Prints a completion script for bash, zsh or fish to standard output. Save it where your shell looks for \
completions; nothing is written by the command itself.

  zsh:  a folder in $fpath, as _devtab
  bash: ~/.local/share/bash-completion/completions/devtab
  fish: ~/.config/fish/completions/devtab.fish

To undo: delete the saved file.";

pub const COMPLETIONS_AFTER: &str = "\
Examples:
  $ devtab completions zsh > ~/.zfunc/_devtab
  $ devtab completions fish > ~/.config/fish/completions/devtab.fish

Exit codes: 0.";

pub const HISTORY_ABOUT: &str = "The local history of your projects: how long it is kept, delete a project's, choose what the companion's copies leave out, put labels";

pub const HISTORY_LONG: &str = "\
The Projects page shows every earlier version of a file it can find: the companion's own local history (each \
change on disk it sees while it runs — by an editor, a script, `git checkout` —, each save from the page, a copy \
before each write from the page, the files with uncommitted changes when a project is added or made writable, what \
changed while the companion was not running, found when it starts again), the local history of the companion's \
server from before the companion watched the project itself (`devtab history watch`), and the commits. In a \
writable project the page can put a version back; a copy of what was there is kept first.

The companion's copies leave out .git, files git ignores, secrets (.env, keys, …) and the names the server's \
history left out (node_modules, target, .DS_Store, …); of a binary file or one above 5 MiB only the moment of a \
change is kept; `exclude` adds patterns of your own. Everything is kept in ~/Library/Application Support/DevTab.Dev/ \
(server-home/data/history/ and snapshots/), readable only by you, by default for five working days and at most \
512 MiB per project in each store (`devtab history keep`), 2 GiB for all copies together.

  devtab history purge     delete a project's local history (the server's and the companion's copies)
  devtab history exclude   leave paths matching a pattern out of a project's automatic copies
  devtab history include   take such a pattern back
  devtab history keep      set how long and how much is kept, for a project or for all
  devtab history status    show how long and how much is kept, and the room it takes
  devtab history watch     show or choose who records the changes made outside the page
  devtab history label     put a label — a name for this moment — in a project's history
  devtab history labels    list a project's labels
  devtab history relabel   rename a label
  devtab history unlabel   delete a label
  devtab history report    count how complete the history is: working sessions, gaps, lost events

What changes on this machine: `purge` deletes the project's history folders and the server's index of it; \
`exclude`, `include`, `keep` and `watch` write config.toml; a shorter term in `keep` removes the versions older than \
it; `label`, `relabel` and `unlabel` write the project's labels in snapshots/<id>/marks.jsonl; `report --reset` \
clears history-report.json.

To undo: `include` takes back an `exclude`; `keep --reset` takes back a term, not the versions it removed; `watch` \
with the other value takes back a `watch`; `unlabel` takes back a `label`; a purge cannot be undone.";

pub const HISTORY_AFTER: &str = "\
Examples:
  $ cd ~/code/app && devtab history purge
  $ devtab history exclude --project ~/code/app 'logs/'
  $ devtab history include --project ~/code/app 'logs/'
  $ devtab history keep --all --days 10
  $ devtab history status
  $ devtab history watch
  $ devtab history label \"before refactoring\"
  $ devtab history report

Exit codes: 0 done; 1 no such project, or the pattern or value is refused (the message says why); 2 wrong usage; \
3 not confirmed, or a label refused; 4 the companion is not running.";

pub const HISTORY_PURGE_ABOUT: &str =
    "Delete a project's local history: the server's and the companion's copies of its files";

pub const HISTORY_PURGE_LONG: &str = "\
Closes the project in the companion's server, deletes the server's history folder of that project, the server's \
index of the project's names and the companion's copies of its files (also the copies kept before the page's \
writes, and its record of gaps), and opens the project again; history starts anew from then, and the server builds \
the index anew. The project's files and its git history are not touched, nor is \
any other folder. A removed project whose id the companion remembers can be purged too (by its folder or id); its \
id is then forgotten.

You type the project's folder name on this terminal to confirm; --yes skips the question (for scripts). Without a \
terminal and without --yes it is refused. The page can ask for the same (\"delete history\"); that needs the \
companion's window, which this version does not have: the page shows this command instead.

What changes on this machine: server-home/data/history/<key>/ and server-home/data/index/<key>/ of the project and \
snapshots/<id>/ are deleted.

To undo: it cannot be undone; the versions are gone.";

pub const HISTORY_PURGE_AFTER: &str = "\
Examples:
  Purge the history of the project you are in:
  $ cd ~/code/app && devtab history purge

  In a script, without the question:
  $ devtab history purge ~/code/app --yes

Exit codes: 0 deleted; 1 no such project, or a folder could not be deleted; 3 not confirmed, or no terminal to ask \
on (use --yes); 4 the companion is not running.";

pub const HISTORY_EXCLUDE_ABOUT: &str =
    "Leave paths matching a pattern out of a project's automatic copies";

pub const HISTORY_EXCLUDE_LONG: &str = "\
The companion copies files by itself when a project is added or made writable, after it was not running, and what \
the server leaves out. A pattern leaves matching paths out of those copies from now on: `*` stands for any run of \
characters in a name, `?` for one character, `**` for any number of folders; a pattern without / matches a name \
anywhere (`*.log`, `build`), one with / matches from the project's root (`docs/private`); either matches a folder's \
contents; a trailing / matches folders only. The copy kept before a write from the page is always kept: without it \
the write could not be undone. Copies already kept stay until they age out or `devtab history purge`. The \
server's own history is not changed by a pattern.

What changes on this machine: the pattern in config.toml.

To undo: `devtab history include` with the same pattern.";

pub const HISTORY_EXCLUDE_AFTER: &str = "\
Examples:
  Leave log files out, in the project you are in:
  $ cd ~/code/app && devtab history exclude '*.log'

  Leave a folder out, by the project's id:
  $ devtab history exclude --project p_abcdefgh23 'fixtures/large/'

Exit codes: 0 done; 1 no such project, or the pattern is refused; 4 the companion is not running.";

pub const HISTORY_INCLUDE_ABOUT: &str =
    "Take back a pattern excluded from a project's automatic copies";

pub const HISTORY_INCLUDE_LONG: &str = "\
Removes a pattern `devtab history exclude` added; matching paths are copied again from now on. The defaults — .git, \
files git ignores, secrets, binary files, files above 5 MiB — cannot be taken back. The command prints the patterns \
left.

What changes on this machine: the pattern leaves config.toml.

To undo: `devtab history exclude` with the same pattern.";

pub const HISTORY_INCLUDE_AFTER: &str = "\
Examples:
  $ cd ~/code/app && devtab history include '*.log'

Exit codes: 0 done; 1 no such project, or the pattern is not excluded; 4 the companion is not running.";

pub const HISTORY_KEEP_ABOUT: &str =
    "Set how long and how much local history the companion keeps, for a project or for all";

pub const HISTORY_KEEP_LONG: &str = "\
Sets the term — how many working days are kept: days (UTC) on which something was kept; days without changes do \
not count — and the size kept per project, in each of the two stores: the server's history and the companion's \
copies. --all sets them for every project without its own (and for open files); --project for one project, also a \
removed one whose id the companion remembers; otherwise the project of the current folder. A project's own value \
comes first, then the one for all projects, then the defaults: 5 working days and 512 MiB, each value on its own. \
The term is 1 to 365 working days; the size 64 MiB to 2 GiB, written with its unit (512 MiB, 1 GiB). There is no \
term without end. A copy kept before a write from the page lives at least 24 hours whatever the term. The hard \
budget of 2 GiB for all the companion's copies and the floor of free disk space are not settings.

A shorter term or a smaller size removes versions at once: the companion first lists what goes from its copies and \
which open projects it opens again in its server (which prunes its own history as it opens them), and asks you to \
type the project's folder name, or all for --all; --yes skips the question (for scripts). Without a terminal and \
without --yes it is refused. A longer term removes nothing, and does not bring back what was removed. If a \
project's .openidea/settings.toml names files.localHistoryDays or files.localHistoryMaxMb with another value, the \
companion does not open that project again until the key is removed or set to the same value; the command says so.

What changes on this machine: [history] in config.toml; with a shorter term, the versions older than it in \
snapshots/ and, as the projects open, in server-home/data/history/.

To undo: `devtab history keep --project <id> --reset` (or `--all --reset`) takes the setting back; removed versions \
do not come back.";

pub const HISTORY_KEEP_AFTER: &str = "\
Examples:
  Keep 30 working days of the project you are in:
  $ cd ~/code/app && devtab history keep --days 30

  Keep 2 working days of every project without its own, after the question:
  $ devtab history keep --all --days 2

  1 GiB per store for one project, in a script:
  $ devtab history keep --project p_abcdefgh23 --size 1GiB --yes

  Back to the defaults:
  $ devtab history keep --all --reset

Exit codes: 0 done, or nothing to change; 1 no such project, a value out of its bounds, or config.toml cannot be \
written; 2 wrong usage (--project with --all, no value, --reset with a value); 3 not confirmed, or no terminal to \
ask on (use --yes); 4 the companion is not running.";

pub const HISTORY_STATUS_ABOUT: &str =
    "Show how long and how much local history is kept, and the room it takes";

pub const HISTORY_STATUS_LONG: &str = "\
Prints the term and size in effect for every project without its own, the room all the companion's copies take of \
their hard budget and the free disk space (neither is a setting), and for each project — added first, then removed \
ones whose id is remembered — its term and size with where each comes from (its own, all projects, the default) and \
the room its copies and its server's history take. With a project, also how many versions its copies hold, the \
oldest one's date (UTC), its folders, and whether its .openidea/settings.toml names another term or size.

Changes nothing.";

pub const HISTORY_STATUS_AFTER: &str = "\
Examples:
  $ devtab history status
  $ devtab history status ~/code/app

Exit codes: 0; 1 no such project; 4 the companion is not running.";

pub const HISTORY_WATCH_ABOUT: &str = "Show or choose who records the changes made outside the page: the companion's own watching, or the server's history as before";

pub const HISTORY_WATCH_LONG: &str = "\
Changes made outside the page — by an editor, a script, `git checkout` — are recorded in the local history by one \
of two. own: the companion watches the files of every added project itself, from its start, whether or not its \
server has the project open; this is the default. server: the companion's server records them in its own history, \
as before; that way is kept for one release. Without a value the command prints which one records, and how each added project is watched: since when and how many files \
are known, checked every 2 seconds instead of by the system's file events (with why), or not watched (with why).

The copies kept before the page's writes, the term and the size do not change either way. After going back to the \
server's history, a change both recorded meanwhile shows twice in a file's history; nothing is lost.

What changes on this machine: `[history] watch` in config.toml, written only when it is not the default.

To undo: run it again with the other value.";

pub const HISTORY_WATCH_AFTER: &str = "\
Examples:
  Who records, and how each project is watched:
  $ devtab history watch

  The companion's own watching:
  $ devtab history watch own

  Back to the server's own history:
  $ devtab history watch server

Exit codes: 0 printed or set; 1 config.toml could not be written; 2 neither own nor server; 4 the companion is not \
running.";

pub const HISTORY_LABEL_ABOUT: &str =
    "Put a label — a name for this moment — in a project's local history";

pub const HISTORY_LABEL_LONG: &str = "\
Puts a label with the time of now in the history of a project: \"before refactoring\", \"tests pass\". A label \
copies nothing and changes nothing in the project; it names a moment. The Projects page shows it among the \
versions of the project and, in a file's history, with the file as it was at that moment (once the file has a \
version from before it); \"Changes since\" there shows what changed after it. It works in any added project, \
read-only ones too, and while writing is paused (`devtab pause`).

A name is 1 to 100 characters after the spaces around it are trimmed, without a line end, a tab or an invisible \
or bidirectional character; two labels may have the same name. A project keeps at most 1000 labels. A label lives \
as long as the versions around it: it goes with the versions of its day, and `devtab history purge` deletes it.

What changes on this machine: the label in snapshots/<id>/marks.jsonl.

To undo: `devtab history unlabel` with the id the command prints.";

pub const HISTORY_LABEL_AFTER: &str = "\
Examples:
  Label this moment of the project you are in:
  $ cd ~/code/app && devtab history label \"before refactoring\"

  By the project's id, printing the label as JSON:
  $ devtab history label --project p_abcdefgh23 --json \"tests pass\"

Exit codes: 0 done; 1 no such project; 3 refused: the name breaks the rule, or the project keeps 1000 labels \
already; 4 the companion is not running.";

pub const HISTORY_LABELS_ABOUT: &str = "List the labels in a project's local history, newest first";

pub const HISTORY_LABELS_LONG: &str = "\
Prints the labels of a project's history, newest first: when (local time), the id, the kind and the name. The kind \
is `label` for one a person put (on the page or with `devtab history label`), or the git operation the companion \
marked. --json prints the companion's answer as one line of JSON.

Changes nothing.";

pub const HISTORY_LABELS_AFTER: &str = "\
Examples:
  $ cd ~/code/app && devtab history labels
  $ devtab history labels --project p_abcdefgh23 --json

Exit codes: 0; 1 no such project; 4 the companion is not running.";

pub const HISTORY_RELABEL_ABOUT: &str = "Rename a label in a project's local history";

pub const HISTORY_RELABEL_LONG: &str = "\
Gives a label another name, by the label's id (`devtab history labels` lists them). Its time and id stay. The name \
follows the rule of `devtab history label`. Only a label a person put is renamed; one the companion put for its git \
operation is not.

What changes on this machine: the label in snapshots/<id>/marks.jsonl.

To undo: `devtab history relabel` with the old name, which the command prints.";

pub const HISTORY_RELABEL_AFTER: &str = "\
Examples:
  $ devtab history relabel --project p_abcdefgh23 m_k3j5h7g9a2 \"before the parser rewrite\"

Exit codes: 0 done; 1 no such project or label; 3 refused: the name breaks the rule, or the label is the \
companion's; 4 the companion is not running.";

pub const HISTORY_UNLABEL_ABOUT: &str = "Delete a label from a project's local history";

pub const HISTORY_UNLABEL_LONG: &str = "\
Deletes a label, by its id (`devtab history labels` lists them), of either kind. Only the label goes: no version of \
any file is deleted.

What changes on this machine: the label leaves snapshots/<id>/marks.jsonl.

To undo: it cannot be undone as it was; put a label again with `devtab history label` — it gets the time of now, \
not its old time.";

pub const HISTORY_UNLABEL_AFTER: &str = "\
Examples:
  $ devtab history unlabel --project p_abcdefgh23 m_k3j5h7g9a2

Exit codes: 0 done; 1 no such project or label; 4 the companion is not running.";

pub const HISTORY_REPORT_ABOUT: &str = "Count how complete the local history is: working sessions, gaps, lost events, changes kept without their version";

pub const HISTORY_REPORT_LONG: &str = "\
Prints how often the local history had a hole, as the companion counted it on this machine: working sessions and \
those with a hole, the gaps by their cause, the file events the system lost, the changes recorded and those kept \
without their version, the starts of the companion; with `devtab history watch server` also the batches of the \
server's file events above 400 and above 500 files and those not looked at. Each project too; --project for one, also \
a removed one whose id the companion remembers.

A working session is a project's day (UTC) on which its files changed or a version was kept. A hole is a gap with \
changed files (the companion did not watch the project and files changed meanwhile), file events the system lost \
while the companion was running (it checked the whole project then), or a change kept without its version for lack \
of room or a failed write. A gap without changed files, and one of a project added again after its removal, are \
counted but are not holes. A gap's cause is how the companion's last run ended — devtab stop or the menu bar's Quit, \
the server failed, or it ended without devtab stop (the system's shutdown or log out, a crash, a kill) — or that the \
project could not be opened. The working session is not the working day of the history's term (`devtab history \
keep`).

Only the last 90 days (UTC) are kept. Nothing leaves this machine: the counts are project ids, days and numbers, \
never a path or a file's content; --json prints them without the folders, to attach to a discussion.

What changes on this machine: nothing; --reset clears history-report.json.

To undo: a reset cannot be undone; the history itself is not touched.";

pub const HISTORY_REPORT_AFTER: &str = "\
Examples:
  Every project, and each one:
  $ devtab history report

  One project, by its folder:
  $ devtab history report --project ~/code/app

  As JSON, to attach to a discussion:
  $ devtab history report --json > report.json

  Start counting again:
  $ devtab history report --reset

Exit codes: 0 printed (or reset), with holes or without; 1 no such project; 2 --reset with --project or --json; 4 \
the companion is not running.";

pub const OPEN_ABOUT: &str =
    "Open one file on the extension's Projects page, writable unless a rule makes it read-only";

pub const OPEN_LONG: &str = "\
Opens one file — also outside your projects — on the extension's Projects page, the way a plain text editor would: \
the page can read it and, unless a rule below makes it read-only, save it. Nothing else is touched: no git, no \
hooks, no other file of its folder; the companion's server is not started on the folder.

If a DevTab.Dev page is connected, the one you focused last shows the file now. Otherwise the companion starts your \
browser in the profile that holds the extension, on the extension's page (`devtab help browser`), and waits up to five \
seconds for the page to take the file; if it does not, it starts the same command line once more, and then tells you. \
With `devtab integrate --when-closed notify` it only tells you. Either way the file waits two minutes for the page. A \
file inside a project you added opens as that project's file, with the project's class.

Read-only:
  secrets          .env and other secrets' names, ~/.ssh, ~/.aws, ~/.gnupg, keychains,
                   browsers' data, the companion's own state — also through a symlink
  not UTF-8 text   shown, never written
  another volume   not on a local disk
  not yours        a file you cannot write
  --read-only      as asked
Files that run by themselves (~/.zshrc, ~/.bashrc, ~/.profile, ~/.gitconfig, the fish configuration, launch agents, \
…) are writable and marked: every write gets its own line in the journal and a copy of the file before it; \
`devtab files policy --executes read` makes them read-only. Binary files and files above 5 MiB are not opened.

The companion keeps at most 20 open files: opening one more forgets the one opened longest ago, and a file not \
opened for 30 days is forgotten. A file replaced, moved or turned into a symlink after it was opened becomes \
read-only until you open it again. A save writes a new file beside it and renames it over the file, keeping its \
permissions, byte order mark and line ends.

No window asks you anything: the command itself is your consent. A program in a sandbox the companion recognises is \
refused.

What changes on this machine: the file's entry in ~/Library/Application Support/DevTab.Dev/open-files.json; when the \
page saves the file, a copy of what was there in snapshots/<file id>/ (five working days by default, `devtab history \
keep`); when no page is open, your \
browser is started (see above).

To undo: `devtab files forget <file>` takes the page's right back and deletes the companion's copies of the file.";

pub const OPEN_AFTER: &str = "\
Examples:
  Open a note:
  $ devtab open ~/notes/todo.md

  Open at line 42, column 7:
  $ devtab open src/main.rs --line 42:7

  Open read-only:
  $ devtab open ~/.zshrc --read-only

Exit codes: 0 opened (shown now, or waiting for the page); 1 no such file, binary or too large; 3 refused (too many \
openings at once, a file under .git, a sandbox); 4 the companion is not running.";

pub const FILES_ABOUT: &str = "The files you opened with `devtab open`: list them, forget them, choose whether files that run by themselves are writable";

pub const FILES_LONG: &str = "\
`devtab open` gives the Projects page the right to one file (see `devtab help open`). These commands show and take \
back those rights, and set what happens to files that run by themselves.

  devtab files list     the open files, the most recently opened first
  devtab files forget   take the page's right to a file back (or to every file)
  devtab files policy   whether files that run by themselves (~/.zshrc, launch agents, …) are writable

What changes on this machine: `forget` removes entries from open-files.json and deletes the companion's copies of \
those files; `policy --executes` writes config.toml.

To undo: `devtab open` the file again; `devtab files policy --executes edit` (the default).";

pub const FILES_AFTER: &str = "\
Examples:
  $ devtab files list
  $ devtab files forget ~/notes/todo.md
  $ devtab files policy --executes read

Exit codes: 0 done; 1 no such open file; 4 the companion is not running.";

pub const FILES_LIST_ABOUT: &str = "List the open files with their mode";

pub const FILES_LIST_LONG: &str = "\
Prints each open file: its id, its mode (edit or read, and why read-only), how it came, when you last opened it and \
its path. A file marked [executes] runs by itself. Changes nothing.";

pub const FILES_LIST_AFTER: &str = "\
Examples:
  $ devtab files list

Exit codes: 0 done; 4 the companion is not running.";

pub const FILES_FORGET_ABOUT: &str =
    "Take the page's right to an open file back, at once (or to every one)";

pub const FILES_FORGET_LONG: &str = "\
Forgets an open file: the Projects page can no longer read or write it, an opening of it still waiting for the page \
is dropped, and the companion's copies of the file are deleted. The file itself is not touched. Name it by its path \
or by its id from `devtab files list`; --all forgets every open file.

What changes on this machine: the entry leaves open-files.json; snapshots/<file id>/ is deleted.

To undo: `devtab open` the file again (its earlier copies stay deleted).";

pub const FILES_FORGET_AFTER: &str = "\
Examples:
  $ devtab files forget ~/notes/todo.md
  $ devtab files forget f_abcdefgh23
  $ devtab files forget --all

Exit codes: 0 forgotten; 1 no such open file; 4 the companion is not running.";

pub const FILES_POLICY_ABOUT: &str =
    "Choose whether open files that run by themselves are writable or read-only";

pub const FILES_POLICY_LONG: &str = "\
Files that run by themselves — ~/.zshrc, ~/.zshenv, ~/.bashrc, ~/.profile, ~/.gitconfig, the fish configuration, \
launch agents, autostart entries, systemd user units — can change what your machine runs. With --executes edit (the \
default) the page may write them when you open them, marked, with a line in the journal and a copy before each write; \
with --executes read they open read-only. The setting applies to the files already open too. Without --executes the \
command prints the setting.

What changes on this machine: `[files] executes` in config.toml.

To undo: run it again with the other value.";

pub const FILES_POLICY_AFTER: &str = "\
Examples:
  Make files that run by themselves read-only:
  $ devtab files policy --executes read

  Writable again, with a mark (the default):
  $ devtab files policy --executes edit

  Print the setting:
  $ devtab files policy

Exit codes: 0 done; 1 config.toml could not be written; 4 the companion is not running.";

pub const SCRATCH_ABOUT: &str = "The scratches the page keeps on disk: make one and open the page on it, list them, find or change their folder";

pub const SCRATCH_LONG: &str = "\
A scratch is a file of no project that the Projects page makes, edits and downloads. The companion keeps the page's \
scratches on disk, by default in its own folder (~/Library/Application Support/DevTab.Dev/scratches/; another one \
with `devtab scratch dir`): one file each, named by its id and its language's extension, private to you (0600 in a \
folder 0700). The page names a scratch only by that id, never by a path, and can reach nothing outside the folder; \
it never chooses or sees the folder.

  devtab scratch new     make an empty scratch (plain text, or --language) and open the page on it (the menu bar's
                         New Scratch…)
  devtab scratch list    the scratches with their names, languages, sizes and files
  devtab scratch languages  the languages a scratch can be made in, as the page named them
  devtab scratch open    open the page on a scratch
  devtab scratch path    print the folder, to open it in your own editor or Finder
  devtab scratch dir     keep them in another folder, or back in the default one

What changes on this machine: `new` writes a file in the scratches' folder and starts the browser on the page; \
`open` starts the browser; `dir` with a folder writes config.toml and moves the scratches; `list`, `languages` and \
`path` change nothing.

To undo: delete the scratch on the page (it is kept in the folder's .deleted/ for 30 days); \
`devtab scratch dir --default` brings the folder back.";

pub const SCRATCH_AFTER: &str = "\
Examples:
  $ devtab scratch new
  $ devtab scratch new --language python
  $ devtab scratch list
  $ devtab scratch open s_abcdefgh23
  $ open \"$(devtab scratch path)\"
  $ devtab scratch dir ~/scratches

Exit codes: 0 done; 1 no such scratch, too many scratches, or not a language id; 3 a folder the rules refuse; 4 the \
companion is not running.";

pub const SCRATCH_NEW_ABOUT: &str =
    "Make an empty scratch (plain text, or --language) and open the page on it";

pub const SCRATCH_NEW_LONG: &str = "\
Makes an empty scratch in plain text, or in the language --language names (an id of the page's editor: `devtab \
scratch languages` lists them; another lowercase word is kept too, its file .txt), named as the page names a new one \
(scratch, scratch_1, …), and shows it: in the open DevTab.Dev page, when one is connected that takes scratches \
(it has five seconds to take it), else in the page started on it — the browser and profile an opening would start \
(`devtab browser detect`), at the scratch's address. The menu bar's New Scratch… and its shortcut do the same after \
you chose the language in their window. Writing paused (`devtab pause`) does not stop it: you asked. When the browser \
cannot be started, the scratch is made all the same and the message says why.

With several browser profiles the scratch belongs to one: --profile, else the one of `devtab profile use`, else the \
one whose page was active last. A page of that profile shows it.

What changes on this machine: a file in the scratches' folder; the open page shows it, or the browser is started (a \
new tab of the page).

To undo: delete the scratch on the page.";

pub const SCRATCH_NEW_AFTER: &str = "\
Examples:
  $ devtab scratch new
  $ devtab scratch new --language python
  $ devtab scratch new --no-open
  $ devtab scratch new --profile Work

Exit codes: 0 made (and opened, unless the message says why not); 1 too many scratches, not a language id, or no such \
browser profile; 4 the companion is not running.";

pub const SCRATCH_LANGUAGES_ABOUT: &str =
    "List the languages a scratch can be made in, as the page named them";

pub const SCRATCH_LANGUAGES_LONG: &str = "\
Prints each language of the page's editor: its id (what `devtab scratch new --language` takes), its name as the page \
shows it, and its file extensions. The page names them when it connects to the companion, which keeps the last list \
on disk; until a page has connected, the companion's own list. The menu bar's New Scratch… offers the same. Changes \
nothing.";

pub const SCRATCH_LANGUAGES_AFTER: &str = "\
Examples:
  $ devtab scratch languages

Exit codes: 0 done; 4 the companion is not running.";

pub const SCRATCH_LIST_ABOUT: &str = "List the scratches on disk with their files";

pub const SCRATCH_LIST_LONG: &str = "\
Prints each scratch the page keeps on disk: its id, its language, its size, when its text last changed, its name, its \
file and the browser profiles that have it in (parentheses). With --profile, only those of one profile. Changes \
nothing.";

pub const SCRATCH_LIST_AFTER: &str = "\
Examples:
  $ devtab scratch list
  $ devtab scratch list --profile Work

Exit codes: 0 done; 1 no such browser profile; 4 the companion is not running.";

pub const SCRATCH_OPEN_ABOUT: &str = "Open the page on a scratch, by its id";

pub const SCRATCH_OPEN_LONG: &str = "\
Shows a scratch (its id from `devtab scratch list`): in the open DevTab.Dev page, when one is connected that takes \
scratches, else in the page started on it, in the browser and profile an opening would start.

What changes on this machine: the open page shows it, or the browser is started (a new tab of the page); no file \
changes.

To undo: close the tab.";

pub const SCRATCH_OPEN_AFTER: &str = "\
Examples:
  $ devtab scratch open s_abcdefgh23

Exit codes: 0 opened; 1 no such scratch, or the browser could not be started; 4 the companion is not running.";

pub const SCRATCH_PATH_ABOUT: &str = "Print the scratches' folder";

pub const SCRATCH_PATH_LONG: &str = "\
Prints the folder the companion keeps the page's scratches in, without asking the companion: the one config.toml \
names ([scratches] dir, set by `devtab scratch dir`), else the default. Where it comes from goes to stderr, so the \
folder alone is what a script reads. A scratch edited there in another editor gets a new version: the page sees the \
change and does not write over it. Changes nothing.";

pub const SCRATCH_PATH_AFTER: &str = "\
Examples:
  $ devtab scratch path
  $ open \"$(devtab scratch path)\"

Exit codes: 0 done.";

pub const SCRATCH_DIR_ABOUT: &str =
    "Keep the scratches in another folder, or back in the default one";

pub const SCRATCH_DIR_LONG: &str = "\
Without arguments, prints the scratches' folder in effect and where it comes from. With a folder, the companion keeps \
the page's scratches there from now on and moves the ones it has, deleted ones too, one file at a time (a rename on \
the same disk; to another disk, a copy flushed and renamed into place before the original goes). A scratch that \
cannot move (one with the same id already there, a file that cannot be read) stays where it was, and the message \
names it and that folder. --default goes back to the default folder, \
~/Library/Application Support/DevTab.Dev/scratches/, the same way. Only you change it, here or in the menu bar's \
settings window: the page never chooses or sees the folder.

The folder: an absolute path (a relative one is taken from the current folder); its parent must exist (only the \
last folder is made, 0700); not a symlink, a file or another user's folder; not the root, your home folder or a \
folder holding it; not inside the companion's own folder or an added project (scratches are files of no project). \
An existing folder keeps its mode: the scratches in it are 0600 all the same.

macOS guards Desktop, Documents, Downloads, iCloud Drive, cloud storage folders and other volumes from programs in \
the background: the companion runs as a launchd agent, so the system may ask you about it, or refuse until you allow \
it in System Settings, Privacy & Security, Files and Folders. Choosing such a folder works, with a warning; until it \
is allowed, the page keeps its scratches in the browser and `devtab doctor` says why.

What changes on this machine: config.toml ([scratches] dir), the new folder (made if needed), the scratches' files \
moved there.

To undo: `devtab scratch dir --default` (or the folder before), which moves them back.";

pub const SCRATCH_DIR_AFTER: &str = "\
Examples:
  Keep the scratches in ~/scratches:
  $ devtab scratch dir ~/scratches

  Back to the default folder:
  $ devtab scratch dir --default

  Print the folder in effect:
  $ devtab scratch dir

Exit codes: 0 done; 1 the folder could not be made, or config.toml could not be written; 3 a folder the rules \
refuse; 4 the companion is not running.";

pub const SECRETS_ABOUT: &str = "Which file names are secrets: the built-in list, your own patterns, and names that are not secrets";

pub const SECRETS_LONG: &str = "\
The companion knows a secret by its file name only. A secret is shown to the page read-only and flagged, never \
written from the page (saved, created, renamed to or from, deleted, restored), left out of the companion's automatic \
copies; an open file with such a name opens read-only (reason secret), and a link to one is refused like a missing \
file. The built-in list: .env, .env.*, *.pem, *.key, *.p12, *.pfx, *.keystore, *.jks, id_rsa*, id_ed25519*, \
id_ecdsa*, .npmrc, .pypirc, .netrc, .git-credentials, credentials.json, *.tfvars; templates without values are not \
secrets: .env.example, .env.sample, .env.template, .env.dist, .env.*.example. Names are compared without case; `*` \
stands for any run of characters.

  devtab secrets list     the list in effect, and where each pattern comes from
  devtab secrets add      make files with a name of your own secrets (--remove takes it back)
  devtab secrets except   make a name not a secret even where a pattern matches (--remove takes it back)

Which wins, from the first: your exceptions, your patterns, the built-in exceptions, the built-in patterns. The page \
can neither see nor change your lists. Exceptions apply to names only: files in secret places (~/.ssh, ~/.gnupg, \
~/.aws, the keychains, …) stay secret. A secret written into another file is not found by its name: catch it with \
your repository's hooks (pre-commit, pre-push with gitleaks or similar), which a commit and a push from the page run.

What changes on this machine: `add` and `except` write `[secrets]` in config.toml; the change applies at once.

To undo: the same command with --remove.";

pub const SECRETS_AFTER: &str = "\
Examples:
  $ devtab secrets list
  $ devtab secrets add '*.vault'
  $ devtab secrets except public.vault
  $ devtab secrets add --remove '*.vault'

Exit codes: 0 done; 1 the pattern is refused or not in your list, or config.toml could not be written; 4 the \
companion is not running.";

pub const SECRETS_LIST_ABOUT: &str =
    "Print the secret names in effect, and where each pattern comes from";

pub const SECRETS_LIST_LONG: &str = "\
Prints every pattern of the list in effect — built-in, built-in exception, yours, your exception — and, for an \
exception of yours, the built-in patterns it takes names from.

Changes nothing.";

pub const SECRETS_LIST_AFTER: &str = "\
Examples:
  $ devtab secrets list

Exit codes: 0 printed; 4 the companion is not running.";

pub const SECRETS_ADD_ABOUT: &str =
    "Make files with a name of your own secrets, or take such a pattern back";

pub const SECRETS_ADD_LONG: &str = "\
Adds a name pattern to your own secrets: a file name, or a name with one `*` for any run of characters, compared \
without case, in every folder. Refused: an empty pattern, a path (/ or \\), control or invisible characters, more \
than one `*`, `*` alone, more than 128 characters, more than 100 patterns. A pattern of yours wins over a built-in \
exception: `devtab secrets add .env.example` makes templates secrets again.

From now on such files are read-only for the page, never written from it, left out of the companion's automatic \
copies (copies kept before stay until they age out or `devtab history purge`), open read-only when you open them \
(also those open now), and a link to one is refused. A built-in pattern cannot be removed: `devtab secrets except` \
makes the names it matches not secret.

What changes on this machine: `[secrets] names` in config.toml.

To undo: the same command with --remove.";

pub const SECRETS_ADD_AFTER: &str = "\
Examples:
  Make every file ending in .vault a secret, in every project:
  $ devtab secrets add '*.vault'

  Take it back:
  $ devtab secrets add --remove '*.vault'

Exit codes: 0 done; 1 the pattern is refused, is one of your exceptions or not one of your patterns, or config.toml \
could not be written; 4 the companion is not running.";

pub const SECRETS_EXCEPT_ABOUT: &str =
    "Make a name not a secret even where a pattern matches, or take such an exception back";

pub const SECRETS_EXCEPT_LONG: &str = "\
Adds a name pattern to your exceptions, with the same syntax and checks as `devtab secrets add`. Your exceptions win \
over every pattern, built-in or yours: the page may then write such files in a writable project, and the \
companion's automatic copies keep them. Excepting a name a built-in pattern covers (.env, *.key, …) takes that \
protection away; `devtab doctor` warns about each such exception. Names only: files in secret places (~/.ssh, \
~/.gnupg, ~/.aws, the keychains, …) stay secret, and an open file that opened read-only as a secret stays so until \
you open it again.

What changes on this machine: `[secrets] except` in config.toml.

To undo: the same command with --remove.";

pub const SECRETS_EXCEPT_AFTER: &str = "\
Examples:
  A public file that a pattern of yours would cover:
  $ devtab secrets except public.vault

  Take it back:
  $ devtab secrets except --remove public.vault

Exit codes: 0 done; 1 the pattern is refused, is one of your patterns or not one of your exceptions, or config.toml \
could not be written; 4 the companion is not running.";

pub const BROWSER_ABOUT: &str =
    "The browser `devtab open` starts when no DevTab.Dev page is open: find it, set it, show it";

pub const BROWSER_LONG: &str = "\
When you open a file (`devtab open`) and no DevTab.Dev page is connected, the companion starts your browser in the \
profile that holds the extension, on the extension's page, which then shows the file. These commands show what it \
would start and let you choose.

  devtab browser detect   the browsers, their profiles with the extension, and the profile it would start
  devtab browser set      choose the browser, its executable, the profile, the extension
  devtab browser show     print what you set
  devtab browser open     open the DevTab.Dev page itself there (the menu bar's \"Open DevTab.Dev\")

Supported: Google Chrome, Microsoft Edge, Brave, Vivaldi, Chromium, Firefox (not Arc). The companion starts only the \
browser's own executable — the one in /Applications or ~/Applications, or the one you set — with two arguments: \
--profile-directory=<the profile folder> and the extension page's address with a one-time number of the opening (only \
the address when no profile could be chosen: the browser then opens the profile it used last). It checks first that \
the profile folder exists and holds the extension: a browser given a profile folder that does not exist creates an \
empty one. A browser that is not running is started through Launch Services (`open -a`), so that it answers for \
itself to macOS's privacy questions (camera, microphone, Downloads), not the companion.

Firefox gets one argument, the extension page's address, and chooses the profile itself. That address is another in \
every Firefox profile, so the page tells it to the companion when it connects: until a DevTab.Dev page has connected \
from Firefox once, the companion cannot open one there. With Firefox beside another browser, and none set, the one \
whose page was the last to connect is started.

What changes on this machine: `browser set` writes [browser] in config.toml, or firefox.json for Firefox; browser.json \
notes the profile the page opened in after the companion started the browser there (it is started first next time); \
firefox.json notes the addresses pages of Firefox told.

To undo: `devtab browser set --reset`.";

pub const BROWSER_AFTER: &str = "\
Examples:
  $ devtab browser detect
  $ devtab browser set --browser chrome --profile \"Profile 1\"
  $ devtab browser show
  $ devtab browser open

Exit codes: 0 done; 1 failed (the message says why); 2 wrong usage; 3 refused; 4 the companion is not running.";

pub const BROWSER_DETECT_ABOUT: &str = "Find the browsers and their profiles that hold the extension, and which one `devtab open` would start";

pub const BROWSER_DETECT_LONG: &str = "\
Looks for Google Chrome, Microsoft Edge, Brave, Vivaldi and Chromium (or only the browser you set): each one's data \
folder in ~/Library/Application Support, its executable in /Applications or ~/Applications, and its profile folders \
by their names only — Default, Profile 1 to Profile 100: macOS (since macOS 27) does not let other programs list or \
read a browser's data folder, and the companion does not ask for that access. For each profile it says whether the \
extension is in it — installed from a store (Extensions/<id>) or unpacked (only Local Extension Settings/<id>) — by \
looking up those two folders, nothing else. It says when macOS keeps a data folder closed (the companion tries to \
list it here only to tell you), as against a folder with no profile.

Which profile `devtab open` starts:
  1. the one you set with `devtab browser set --profile`;
  2. else the one the DevTab.Dev page opened in the last time the companion started the browser
     there, while it still holds the extension;
  3. else the one profile that holds the extension;
  4. else none: the browser is started without a profile and opens the one it used last; choose
     one with `devtab browser set --profile` (the folder's name is the last part of Profile Path
     on the browser's page chrome://version).

On Linux and Windows the data folder is listed instead, each profile's visible name is read from the browser's Local \
State file only to tell the profiles apart here (only the name, not kept), and with several profiles the one whose \
extension settings hold the install number the page told the companion is taken (noted in browser.json); with \
several and none found, it asks you to choose.

Firefox is listed with its executable, and with whether a DevTab.Dev page has connected from it: the companion does \
not look into its folder, and does not say which of its profiles have the extension.

What changes on this machine: nothing on macOS; on Linux and Windows browser.json in the companion's state folder \
notes a profile found by the install number (an install number and a profile folder's name). The browser is not \
started.

To undo: delete ~/Library/Application Support/DevTab.Dev/browser.json (the companion forgets the profiles it noted, \
and looks again next time).";

pub const BROWSER_DETECT_AFTER: &str = "\
Examples:
  $ devtab browser detect

Exit codes: 0 a profile would be started; 1 none would be (the message says what to do); 4 the companion is not \
running.";

pub const BROWSER_SET_ABOUT: &str =
    "Choose the browser, its executable, the profile and the extension `devtab open` starts";

pub const BROWSER_SET_LONG: &str = "\
Sets what the companion starts when no DevTab.Dev page is open. What you do not set it finds by itself \
(`devtab browser detect` says how).

  --browser     chrome, edge, brave, vivaldi, chromium or firefox; another browser than the
                one set forgets its --path and --profile
  --path        its executable, when it is not in /Applications or ~/Applications
  --profile     the profile folder as `devtab browser detect` lists it (Default, Profile 1),
                or as Profile Path on chrome://version ends; it must exist: the companion
                never makes the browser create a profile; not for firefox, which opens the
                profile it chooses itself
  --extension   store, or dev for the unpacked development extension (a development build
                only; its ids are the ones `devtab install-host --dev` allowed)
  --reset       forget all of it

Nothing from a file's path ever reaches the browser's command line: only this executable, the profile folder and the \
extension page's address. In Firefox the page tells that address, and only one of its exact form is taken \
(moz-extension://, a UUID and /).

What changes on this machine: [browser] in ~/Library/Application Support/DevTab.Dev/config.toml; for Firefox, \
firefox.json in the same folder.

To undo: `devtab browser set --reset`, or set another value.";

pub const BROWSER_SET_AFTER: &str = "\
Examples:
  Start Chrome's second profile:
  $ devtab browser set --browser chrome --profile \"Profile 1\"

  Chromium, from a place of its own:
  $ devtab browser set --browser chromium --path ~/tools/Chromium.app/Contents/MacOS/Chromium

  The development extension (a development build of the companion):
  $ devtab browser set --extension dev

  Let the companion find everything again:
  $ devtab browser set --reset

Exit codes: 0 set; 1 no such executable or profile folder; 2 wrong usage; 3 refused (--extension dev in a released \
companion); 4 the companion is not running.";

pub const BROWSER_SHOW_ABOUT: &str =
    "Print the browser settings and what happens when no page is open";

pub const BROWSER_SHOW_LONG: &str = "\
Prints [browser] — the browser, its executable, the profile and the extension you set (\"found\" for what the \
companion finds by itself) — and what `devtab open` does when no page is open (`devtab integrate`). Changes nothing.";

pub const BROWSER_SHOW_AFTER: &str = "\
Examples:
  $ devtab browser show

Exit codes: 0 done; 4 the companion is not running.";

pub const BROWSER_OPEN_ABOUT: &str =
    "Open the DevTab.Dev page in the browser and profile `devtab open` would start";

pub const BROWSER_OPEN_LONG: &str = "\
Starts the browser and profile `devtab browser detect` names — the same executable and the same \
--profile-directory=<the profile folder> as `devtab open` — on the extension's page itself, \
chrome-extension://<id>/src/app/index.html (in Firefox its own address), with no file to show. A browser already running opens it in a new tab. \
The menu bar's \"Open DevTab.Dev\" does exactly this.

Changes nothing on disk; it starts the browser (a line `browser.start` in the journal, without paths or profiles).

To undo: close the tab.";

pub const BROWSER_OPEN_AFTER: &str = "\
Examples:
  $ devtab browser open

Exit codes: 0 the browser was started; 1 it was not (the message says why and what fixes it, as `devtab browser \
detect` would); 4 the companion is not running.";

pub const MENUBAR_ABOUT: &str = "The companion's icon in the menu bar (the tray on Linux and Windows): its state, Open DevTab.Dev, open a file, pause, the logs, settings, notifications";

pub const MENUBAR_LONG: &str = "\
The menu bar program (DevTab.Dev Companion.app, `devtab-menubar`) puts the companion's icon in the menu bar — on \
Linux in the desktop's tray (a StatusNotifierItem: KDE Plasma, GNOME with the AppIndicator extension; plain GNOME \
shows none), on Windows in the notification area. The icon is lit while the companion answers and dimmed when it \
does not. Its menu:

  the state            whether the companion and its server run, how many pages are connected, whether
                       writing is paused, whether `devtab doctor` has problems to show — counts only,
                       never a project's name or a path (screenshots, screen sharing)
  Open DevTab.Dev      the extension's page in your browser (`devtab browser open`)
  Open File in DevTab.Dev…
                       the system's window to choose a file, then the file in the page's
                       editor, as `devtab open <file>` opens it; also the system-wide
                       shortcut, ⌃⌥⌘O (Ctrl+Alt+Super+O, Ctrl+Alt+Win+O) unless you choose another
                       in Settings; Wayland gives a program none
  New Scratch…         a window to choose the scratch's language (the recent ones first), then
                       an empty scratch on disk and the page on it, as `devtab scratch new
                       --language`; also the system-wide shortcut, ⌃⌥⌘N (Ctrl+Alt+Super+N,
                       Ctrl+Alt+Win+N)
  Pause Writing        the same as `devtab pause`; Resume Writing, the same as `devtab resume`
  Open Logs Folder     the companion's logs folder in Finder, the file manager or Explorer
                       (`devtab log path`)
  Settings…            the shortcuts of Open File and New Scratch…, recorded by pressing them
                       (with ⌘ or ⌃, Ctrl or Super); one that Chrome, the system or the page uses
                       is named
  About                versions and licences
  Quit                 stops the companion (`devtab stop`) and the menu bar program until the next login,
                       `devtab start` or `devtab menubar on`

It also shows the companion's notifications (\"No DevTab.Dev page is open…\"): on macOS a notification comes from \
an application, and the companion itself is not one. macOS asks once whether DevTab.Dev may send them. On Linux they \
are the desktop's notifications; on Windows toasts under the name DevTab.Dev (Windows keeps that name in \
HKCU\\Software\\Classes\\AppUserModelId\\dev.devtab.menubar, which `off` removes).

It can do nothing `devtab` cannot: it talks to the companion through the same socket, with the same requests, and \
answers no confirmation. Its own settings (the shortcuts, the recent languages of New Scratch…) are menubar.toml in \
the state folder (macOS: ~/Library/Application Support/DevTab.Dev/, Linux: ~/.local/share/devtab/, Windows: \
%LOCALAPPDATA%\\DevTab.Dev\\), \
which its Settings window writes; the companion does not read it.

  devtab menubar on          put the icon in the menu bar, now and at every login (`devtab init` does it)
  devtab menubar off         take it away
  devtab menubar status      whether it is on
  devtab menubar autostart   whether it starts at login, as Settings' \"Start at login\" (on, off, status)

What changes on this machine: what starts it at login (`on` writes it, `off` removes it) — macOS: the launchd agent \
~/Library/LaunchAgents/dev.devtab.menubar.plist; Linux: the autostart entry \
~/.config/autostart/dev.devtab.menubar.desktop; Windows: the value dev.devtab.menubar of \
HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run; menubar.toml when you change the shortcut in Settings.

To undo: `devtab menubar off`; the shortcut: Settings → Use the default, or remove menubar.toml.";

pub const MENUBAR_AFTER: &str = "\
Examples:
  $ devtab menubar status
  $ devtab menubar off
  $ devtab menubar on

Exit codes: 0 done; 1 failed (the message says why); 2 wrong usage.";

pub const MENUBAR_ON_ABOUT: &str =
    "Put the companion's icon in the menu bar (or the tray), now and at every login";

pub const MENUBAR_ON_LONG: &str = "\
Starts the menu bar program (in the state folder's bin/, where the install put it; on macOS inside DevTab.Dev \
Companion.app in bin/helpers.noindex/) now and writes what starts it at every login, with `--autostart`. A running \
one ends first, so that a newly installed one takes over; after its Quit it is started again. Start at login turned \
off in the system (Windows' Startup apps, the desktop's startup applications, `devtab menubar autostart off`) stays \
off. On Windows a program of an older build, which knows neither `--autostart` nor `--quit`, is not registered: \
the command says so and fails. `devtab init` does this as its second step.

What changes on this machine:
  macOS     ~/Library/LaunchAgents/dev.devtab.menubar.plist, loaded into launchd (`launchctl bootstrap`), which
            also starts it again if it fails — not after its own Quit
  Linux     ~/.config/autostart/dev.devtab.menubar.desktop (XDG Autostart): the desktop starts it once it is up;
            the systemd user unit dev.devtab.menubar.service of an earlier install is disabled and removed
  Windows   the value dev.devtab.menubar of HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run; the task
            \\DevTab.Dev\\dev.devtab.menubar of an earlier install is deleted
  and logs/devtab-menubar.stderr.log in the state folder, the program's stderr (0600)

To undo: `devtab menubar off`.";

pub const MENUBAR_ON_AFTER: &str = "\
Examples:
  $ devtab menubar on

  See what would be written, without writing anything:
  $ devtab menubar on --dry-run

Exit codes: 0 on; 1 the program is not installed, or the service manager did not start it (a session without a \
desktop).";

pub const MENUBAR_OFF_ABOUT: &str = "Take the companion's icon out of the menu bar (or the tray)";

pub const MENUBAR_OFF_LONG: &str = "\
Ends the menu bar program and removes what starts it at login, so that it does not start at the next login: \
launchd's agent on macOS, the autostart entry on Linux, the Run value on Windows (and there the name its \
notifications came under); an earlier install's systemd user unit or Task Scheduler's task goes too. On Windows the program is asked to quit first (`devtab-menubar \
--quit`), so that its icon goes with it; the task is ended when it has not quit within 5 seconds. The companion itself keeps running; its notifications then wait unshown (`devtab journal` \
lists them as browser.notify). Running `devtab init` again turns the icon back on unless you pass --no-menubar.

What changes on this machine: macOS: ~/Library/LaunchAgents/dev.devtab.menubar.plist is removed; Linux: \
~/.config/autostart/dev.devtab.menubar.desktop; Windows: the Run value dev.devtab.menubar and its StartupApproved \
entry, and HKCU\\Software\\Classes\\AppUserModelId\\dev.devtab.menubar, with AppUserModelId itself when the program made it \
and it is left empty).

To undo: `devtab menubar on`.";

pub const MENUBAR_OFF_AFTER: &str = "\
Examples:
  $ devtab menubar off

  See what would be removed, without removing anything:
  $ devtab menubar off --dry-run

Exit codes: 0 off; 1 the service manager did not unload it, or the file could not be removed.";

pub const MENUBAR_STATUS_ABOUT: &str =
    "Print whether the companion's icon is in the menu bar (or the tray)";

pub const MENUBAR_STATUS_LONG: &str = "\
Prints whether it starts at login, as the system has it (`devtab menubar autostart`), whether the agent file is \
there (Linux, Windows: an earlier install's), whether the service manager has it (launchd: loaded; systemd: enabled; the \
Task Scheduler: registered), where the menu bar program is, and its shortcuts of Open File and New Scratch as \
menubar.toml sets them (the default, none, or the keys). On Linux also whether the desktop shows the icon (a \
StatusNotifierItem host on the session's bus: plain GNOME has none) and whether the session is Wayland, where a \
program gets no system-wide shortcut. Whether the system registered a shortcut only the program knows: its Settings \
window says. Changes nothing.";

pub const MENUBAR_STATUS_AFTER: &str = "\
Examples:
  $ devtab menubar status

Exit codes: 0 done.";

pub const MENUBAR_AUTOSTART_ABOUT: &str =
    "Whether the menu bar program starts at login (Settings' \"Start at login\"): on, off, status";

pub const MENUBAR_AUTOSTART_LONG: &str = "\
Shows or changes whether the system starts the menu bar program at login, as its Settings window's \"Start at \
login\" does. The system's own entry is the truth, read here and at every start of the program; an entry for a \
program that moved is written again at its next start. On is the default: `devtab init` turns it on.

  macOS     the launchd agent dev.devtab.menubar stays; off is launchd's own switch (`launchctl disable \
gui/<uid>/dev.devtab.menubar`), on clears it. Needs the agent: `devtab menubar on`
  Linux     ~/.config/autostart/dev.devtab.menubar.desktop (or under $XDG_CONFIG_HOME); turned off by the desktop \
(Hidden=true, X-GNOME-Autostart-enabled=false) it counts as off, and on writes it again
  Windows   the value dev.devtab.menubar of HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run; turned off in \
Task Manager or Settings → Apps → Startup it counts as off, and on clears that

Changes nothing of the program now running. To undo: the other one of on and off.";

pub const MENUBAR_AUTOSTART_AFTER: &str = "\
Examples:
  $ devtab menubar autostart
  $ devtab menubar autostart off
  $ devtab menubar autostart on

Exit codes: 0 done; 1 the program is not installed, or the system's entry could not be written; 2 wrong usage.";

pub const INTEGRATE_ABOUT: &str = "How the companion meets your system: Finder's Open With, links devtab://, and what happens when no DevTab.Dev page is open";

pub const INTEGRATE_LONG: &str = "\
The system's entries, each off until you turn it on:

  devtab integrate status          what is on, where the helpers are, whether the system knows them
  devtab integrate on open-with    put DevTab.Dev into Finder's Open With menu (text, sources)
  devtab integrate off open-with   take it out again
  devtab integrate on url          let links devtab://file/… ask the companion to show a file
  devtab integrate off url         stop taking such links

A link has one form, and asks only to show a file, at a line and column counted from 1:

  devtab://file/<absolute path, percent-encoded>[?line=N[&column=M]]

Any web page, message or program can make a link, so a link is only a request: it opens a file of an added project \
(as that project's file) or a file already among your open files, never a secret (it answers as if there were no \
such file) and never a file that runs by itself (~/.zshrc, launch agents); any other file is refused.

With --when-closed start (the default), `devtab open` and Open With start your browser on the extension's page when \
no DevTab.Dev page is open (`devtab help browser`); with --when-closed notify they only tell you, and the file waits \
two minutes for you to open the page. Without a command or --when-closed, it prints the status.

What changes on this machine: [integration] in ~/Library/Application Support/DevTab.Dev/config.toml; `on` and `off` \
also what `devtab help integrate on` says.

To undo: --when-closed with the other value; `devtab integrate off open-with` or `off url` after `on`.";

pub const INTEGRATE_AFTER: &str = "\
Examples:
  What is on:
  $ devtab integrate status

  DevTab.Dev in Finder's Open With menu:
  $ devtab integrate on open-with

  Links devtab://file/… to files of your projects:
  $ devtab integrate on url

  Only tell me when no page is open:
  $ devtab integrate --when-closed notify

  Start the browser again (the default):
  $ devtab integrate --when-closed start

Exit codes: 0 done; 1 config.toml could not be written; 4 the companion is not running.";

pub const INTEGRATE_STATUS_ABOUT: &str = "Print what is on: Finder's Open With and links, their helpers, the file types, what happens without a page";

pub const INTEGRATE_STATUS_LONG: &str = "\
Prints whether Open With is on, where its helper application is (~/Applications/DevTab.Dev/DevTab.Dev Open.app) and \
whether it is there and known to the system, the file types it opens; whether links are on (or stopped after three \
cancels), where their helper is (~/Applications/DevTab.Dev/DevTab.Dev Link.app), what a link to a file outside the \
added projects does, and whether another application claims devtab:// links; the assembled helpers `on` would copy, \
and what happens when no DevTab.Dev page is open. Changes nothing.";

pub const INTEGRATE_STATUS_AFTER: &str = "\
Examples:
  $ devtab integrate status

Exit codes: 0 done; 4 the companion is not running.";

pub const INTEGRATE_ON_ABOUT: &str = "Turn on an entry of the system: open-with puts DevTab.Dev into Finder's Open With menu, url lets links devtab:// in";

pub const INTEGRATE_ON_LONG: &str = "\
open-with: copies the helper application DevTab.Dev Open.app (it comes with the companion, next to devtabd) to \
~/Applications/DevTab.Dev/ and registers it with the system. Finder's Open With then lists DevTab.Dev for text and \
source files; choosing it opens the file on the DevTab.Dev page — editable, unless it is a secret (read-only) — or \
starts your browser on the page. The helper shows no window and no Dock icon. Your default applications do not \
change: DevTab.Dev is only an alternative in the menu. Running it again copies the helper anew (after an update).

  --types          the file types it opens: file name extensions (md,txt,py), * for any
                   file, or default. A file of another type is refused with a sentence;
                   Finder's menu itself lists DevTab.Dev for every text file.
  --no-extension   accept (the default) or refuse files whose name has no extension:
                   .zshrc, .gitconfig, LICENSE, id_rsa. Accepted, they open by the rules
                   of places: secrets read-only, files that run by themselves editable
                   with a mark (`devtab help files`).

url: copies the helper application DevTab.Dev Link.app (the same helper, declaring only the scheme devtab) to \
~/Applications/DevTab.Dev/ and registers it with the system. A link devtab://file/<path>[?line=N[&column=M]] — from \
a terminal (`open 'devtab://file/…'`), a build's message, a document or a web page (the browser asks first) — then \
asks the companion to show that file on the DevTab.Dev page: a file of an added project opens as that project's \
file, a file already among your open files as it is there; a secret answers as if there were no such file, a file \
that runs by itself is refused. Running it again turns links on again after three cancels.

  --outside        a link to any other file: refuse (the default) or confirm — the
                   companion's window asks (Cancel by default, two minutes), and a confirmed
                   file opens read-only. This version has no window, so such a link is
                   refused either way. Three cancels within ten minutes turn links off
                   until `devtab integrate on url`.

all: both.

What changes on this machine: ~/Applications/DevTab.Dev/DevTab.Dev Open.app or DevTab.Dev Link.app (and the folders \
they need), the system's list of applications (Launch Services), [integration.open_with] or [integration.url] in \
config.toml, integration.json in the state folder.

To undo: `devtab integrate off open-with` or `devtab integrate off url` — each removes exactly what `on` put there.";

pub const INTEGRATE_ON_AFTER: &str = "\
Examples:
  DevTab.Dev in Open With for text and source files:
  $ devtab integrate on open-with

  Only Markdown and plain text:
  $ devtab integrate on open-with --types md,txt

  The default file types again:
  $ devtab integrate on open-with --types default

  Refuse files without an extension (.zshrc, LICENSE):
  $ devtab integrate on open-with --no-extension refuse

  Links devtab://file/… (files of your projects, and files you opened):
  $ devtab integrate on url

  Then, for example:
  $ open 'devtab://file/Volumes/work/shop/src/main.rs?line=42&column=7'

  Both entries:
  $ devtab integrate on all

Exit codes: 0 done; 1 the helper could not be copied or registered, or a setting belongs to the other entry; 2 wrong \
usage; 3 refused (something that is not the companion's is in the way); 4 the companion is not running.";

pub const INTEGRATE_OFF_ABOUT: &str = "Turn off an entry of the system: open-with takes DevTab.Dev out of Finder's Open With menu, url stops links devtab://";

pub const INTEGRATE_OFF_LONG: &str = "\
open-with: unregisters the helper application from the system and removes ~/Applications/DevTab.Dev/DevTab.Dev \
Open.app, and the folders `on` made for it when they are empty — exactly what `devtab integrate on open-with` put \
there, nothing else. Files already open stay open; the file types you chose are kept for the next `on`.

url: the same for DevTab.Dev Link.app: links devtab://file/… no longer come to the companion (your browser or the \
system says that no application opens them). Files already open stay open; --outside is kept for the next `on`.

all: both.

What changes on this machine: the helper and its folders are removed, the system forgets it, [integration.open_with] \
or [integration.url] on = false in config.toml.

To undo: `devtab integrate on open-with` or `devtab integrate on url`.";

pub const INTEGRATE_OFF_AFTER: &str = "\
Examples:
  $ devtab integrate off open-with

  Stop links devtab://file/…:
  $ devtab integrate off url

  Both entries:
  $ devtab integrate off all

Exit codes: 0 done (also when it was off); 1 the helper could not be removed; 4 the companion is not running.";

pub const UPDATE_ABOUT: &str =
    "Check for a new version of the companion, install it, and choose how updates happen";

pub const UPDATE_LONG: &str = "\
Once a day the companion asks the release service whether a newer version exists, and GitHub when the service does \
not answer. The request carries nothing about you, your projects or this machine; those services see your IP \
address. A version is taken only when its statement is signed by a key built into the companion and it is newer than \
this one.

  devtab update --check       ask now and say what was found (downloads nothing)
  devtab update               ask now, download and check a newer version, and install it
  devtab update status        the mode, channel and source and where each comes from, the last check, the version waiting
  devtab update mode auto|notify|off
  devtab update channel stable|beta
  devtab update source auto|github

The modes: auto (the default) downloads and checks a newer version and installs it when no terminal session runs a \
program, no git operation runs, no confirmation waits and nothing was typed or written in the page for ten minutes; \
notify downloads and checks it, tells you once, and installs it when you run `devtab update` or choose it in the \
menu bar; off asks nothing unless you do.

Installing restarts the companion: the shells of the page's terminal sessions close, and a session that runs a \
program is closed only after you say yes (or --yes). If the new version does not answer with its server running \
within two minutes, the version before comes back and the new one is not installed again by itself. Only a release \
build installed in the companion's own folder and started by the service manager installs itself; any other (a \
development build, a package, a companion started by hand) only tells you what it found.

What changes on this machine: `devtab update` replaces the bin folder in ~/Library/Application Support/DevTab.Dev/ \
(the one before is kept as bin.previous) and restarts the companion; `mode`, `channel` and `source` write [update] \
in config.toml there.

To undo: `devtab update mode off` stops the checks by the clock; a version taken back stays refused (`devtab update \
status` lists it), and `devtab update` offers it again only when you ask.";

pub const UPDATE_AFTER: &str = "\
Examples:
  Is there a newer version?
  $ devtab update --check

  The same, for a script:
  $ devtab update --check --json

  Install a newer version now, even if terminal sessions run programs:
  $ devtab update --yes

  Only tell me about new versions:
  $ devtab update mode notify

Exit codes: --check: 0 nothing newer, 1 a newer version, 2 the check failed or was refused. Without --check: 0 \
installed (or nothing newer); 2 refused, not installed, or taken back.";

pub const UPDATE_STATUS_ABOUT: &str = "Print the update's mode, channel and source, where each comes from, the last check and the version waiting";

pub const UPDATE_STATUS_LONG: &str = "\
Prints the mode, the channel and the order of the sources, each with where it comes from (DEVTAB_UPDATE_SOURCE in \
the companion's environment, config.toml, or the default); what this build was given (a release build or not, the \
release service's host, the GitHub repository, how many update keys); whether a proxy is used (the one `devtab env \
capture` keeps, when you kept HTTPS_PROXY with `devtab env keep`); the highest version an update installed and the \
versions taken back; when a source last answered and which; and the version waiting and what it waits for.

What changes on this machine: nothing.

To undo: nothing to undo.";

pub const UPDATE_STATUS_AFTER: &str = "\
Examples:
  $ devtab update status

Exit codes: 0 printed; 4 the companion is not running.";

pub const UPDATE_MODE_ABOUT: &str = "Choose how updates happen: auto, notify or off";

pub const UPDATE_MODE_LONG: &str = "\
auto (the default): once a day the companion asks for a newer version, downloads and checks it, and installs it when \
no terminal session runs a program, no git operation runs, no confirmation waits and nothing was typed or written \
in the page for ten minutes. You get one notification after it is installed.

notify: the same up to the installation; you get one notification per version, and it is installed when you run \
`devtab update` or choose \"Update to …\" in the menu bar.

off: nothing is asked unless you run `devtab update` or choose \"Check for Updates…\". A companion that stays on an \
old version keeps the problems that newer versions fix.

The extension's page cannot change this setting.

What changes on this machine: [update] mode in ~/Library/Application Support/DevTab.Dev/config.toml; the companion \
follows it within a second.

To undo: `devtab update mode auto`.";

pub const UPDATE_MODE_AFTER: &str = "\
Examples:
  Only tell me about new versions:
  $ devtab update mode notify

  Back to the default:
  $ devtab update mode auto

Exit codes: 0 set; 1 config.toml could not be written; 2 not a mode; 4 the companion is not running.";

pub const UPDATE_CHANNEL_ABOUT: &str =
    "Choose the channel: stable, or beta (the stable versions until a beta is published)";

pub const UPDATE_CHANNEL_LONG: &str = "\
stable (the default) offers the released versions. beta will offer beta versions as well; no beta is published yet, \
so until there is one it offers exactly what stable offers, and `devtab update status` says so.

What changes on this machine: [update] channel in ~/Library/Application Support/DevTab.Dev/config.toml.

To undo: `devtab update channel stable`.";

pub const UPDATE_CHANNEL_AFTER: &str = "\
Examples:
  $ devtab update channel stable

Exit codes: 0 set; 1 config.toml could not be written; 2 not a channel; 4 the companion is not running.";

pub const UPDATE_SOURCE_ABOUT: &str =
    "Choose which source is asked first: auto (the release service) or github";

pub const UPDATE_SOURCE_LONG: &str = "\
auto (the default) asks the release service first, and GitHub Releases when the service does not answer; github \
asks GitHub first, and the service when GitHub does not answer. Both serve the same signed statements, and a version \
from either is checked the same way.

DEVTAB_UPDATE_SOURCE=auto|github in the companion's own environment takes the place of this setting. The companion \
is started by the service manager and does not see your shell's variables, so this command is the way to make the \
choice last.

What changes on this machine: [update] source in ~/Library/Application Support/DevTab.Dev/config.toml.

To undo: `devtab update source auto`.";

pub const UPDATE_SOURCE_AFTER: &str = "\
Examples:
  Ask GitHub first:
  $ devtab update source github

Exit codes: 0 set; 1 config.toml could not be written; 2 not a source; 4 the companion is not running.";

pub const UPDATE_APPLY_ABOUT: &str =
    "Install a version the companion downloaded and checked (run by the companion, not by you)";

pub const UPDATE_APPLY_LONG: &str = "\
Run by the companion itself, apart from it, when it leaves to be updated: waits until the companion that handed \
over has ended, checks the downloaded archive's sha256 again, keeps a copy of the companion's small settings files \
(updates/VERSION/state-before/), puts the new version's bin folder in the place of the companion's own (the old one \
is kept as bin.previous), starts the companion again through the service manager (launchd, systemd --user, the \
Task Scheduler) and waits up to 120 seconds for the new version to answer with its server running.

When it does, update-state.json remembers it as the highest version installed, the menu bar program is started \
again on its new file, the copies of the \"Open With\" helpers are renewed, as `devtab init` does, and the kept \
copies are removed. When it does not, the old bin folder and the kept settings files are put back, the companion is \
started again, and that version is not offered again automatically.

Only a release build that runs from the companion's own bin folder does it, and only for a version the companion \
handed over (updates/VERSION/job.json in the companion's folder); anything else is refused and changes nothing.

What changes on this machine: in the companion's folder, bin, bin.previous, versions/, updates/ and \
update-state.json; the companion and the menu bar program are restarted.

To undo: nothing to run. A version that does not answer is taken back by this command itself; the version before \
an update stays in bin.previous until the next update.";

pub const UPDATE_APPLY_AFTER: &str = "\
Examples:
  What the companion runs when it leaves to be updated to 0.2.0:
  $ devtab update apply 0.2.0

Exit codes: 0 installed; 1 the new version did not answer, or the service manager or the swap failed, and the old \
one is back; 2 refused, nothing changed (not a release build, not the companion's own bin folder, no version handed \
over, the archive changed, the companion that handed over did not end).";
