//! The help of every command: what it does, what it changes on this machine, whether a person must be at the
//! machine, how to undo it, examples and exit codes. `tests/help.rs` fails when a command or flag has no help or
//! a command has no example; `docs/commands.md`, the man pages and the completions are generated from the same
//! definitions (`cargo run -p xtask -- gen-docs`).

pub const ROOT_ABOUT: &str =
    "The DevTab.Dev companion: lets the extension's Projects page read your local projects";

pub const ROOT_LONG: &str = "\
The DevTab.Dev companion lets the extension's Projects page look at local git repositories: the file tree, files, \
search, status, diffs and local history. This version only reads: nothing it does writes to a project.

It is three programs: `devtabd`, the supervisor, which runs the pinned openidea-server in its restricted mode and \
decides what the browser may do; `devtab-host`, the relay Chrome starts for the extension; and `devtab`, this \
command line. Everything they keep is in ~/Library/Application Support/DevTab.Dev/.

Commands by group:
  Setting up:    init, install-host
  Projects:      add, remove, list
  Running:       start, stop, status
  Diagnosing:    doctor, journal, about
  Shell:         completions

Documentation: docs/guide/ in the companion's repository; `devtab help <command>` for each command.";

pub const ROOT_AFTER: &str = "\
Examples:
  $ devtab init --extension-id abcdefghijklmnopabcdefghijklmnop
  $ cd ~/code/app && devtab add
  $ devtab status

Exit codes:
  0  done
  1  failed (the message says why and which command fixes it)
  2  wrong usage
  3  refused by the companion's rules
  4  the companion is not running (`devtab start`, or `devtab init` the first time)";

pub const INIT_ABOUT: &str =
    "Set up the companion once: start its background agent and connect it to the browser";

pub const INIT_LONG: &str = "\
One-time setup after installing; running it again changes nothing that is already set up.

Steps:
  1. Registers the launchd agent dev.devtab.companion (it starts devtabd now and at every login) and waits for it.
  2. With --extension-id: registers the Native Messaging host for the extension in every browser found
     (the same as `devtab install-host --dev --extension-id <id>`).
  3. Prints the companion's state, like `devtab doctor`, and what to do in the browser.

What changes on this machine:
  ~/Library/LaunchAgents/dev.devtab.companion.plist   the agent (loaded into launchd with `launchctl bootstrap`)
  <browser profile>/NativeMessagingHosts/dev.devtab.companion.json   with --extension-id, one per browser
  ~/Library/Application Support/DevTab.Dev/           the companion's state (created by devtabd)

No window asks you anything: the command itself is your consent. Projects are not added by init.

To undo: `devtab install-host --remove`, then
  launchctl bootout gui/$(id -u)/dev.devtab.companion
  rm ~/Library/LaunchAgents/dev.devtab.companion.plist
(packaging/uninstall-dev.sh does all of it for a development install).";

pub const INIT_AFTER: &str = "\
Examples:
  Set up with the development build of the extension (its id is on chrome://extensions):
  $ devtab init --extension-id abcdefghijklmnopabcdefghijklmnop

  See what would be written, without writing anything:
  $ devtab init --extension-id abcdefghijklmnopabcdefghijklmnop --dry-run

  Set up the agent only; register the browser later:
  $ devtab init

Exit codes: 0 set up; 1 a step failed (the others are reported); 2 wrong usage.";

pub const ADD_ABOUT: &str = "Add a project for reading: the current folder, or a folder inside it";

pub const ADD_LONG: &str = "\
Adds a git repository to the companion as a view project. The extension's Projects page can then read it: the \
file tree (ignored files dimmed, .git never shown), files — secrets such as .env included, marked and read-only — \
search, git status, diffs and local history. Nothing is written to the project and nothing in it is run: no hooks, \
no language servers, no project settings.

The path must be the current folder or inside it (run the command from the project). It must be a git repository \
(a .git folder, or a worktree whose main repository is added), not your home folder or a folder above it, not \
inside ~/Library, ~/.ssh, ~/.gnupg, ~/.config, ~/.aws or ~/.kube or a system folder, and on a local volume.

What changes on this machine: one entry in ~/Library/Application Support/DevTab.Dev/config.toml; the server \
starts keeping a local history of the project's files (in the companion's state folder).

What the browser page can do now: read every file of this project, secrets included (it cannot write).

To undo: `devtab remove` in the same folder.";

pub const ADD_AFTER: &str = "\
Examples:
  Add the project you are in:
  $ cd ~/code/app && devtab add

  Add a repository inside the current folder:
  $ cd ~/code && devtab add app

Exit codes: 0 added (or already added); 3 refused (the message says which rule); 4 the companion is not running.";

pub const REMOVE_ABOUT: &str =
    "Remove a project from the companion (nothing in the project is touched)";

pub const REMOVE_LONG: &str = "\
Removes a project: the browser page no longer sees it. The project's folder is not touched. Its local history \
stays in the companion's state folder, and adding the same folder again gives the project its old id back.

What changes on this machine: the entry leaves config.toml (its id is remembered for that folder).

To undo: `devtab add` in the project's folder.";

pub const REMOVE_AFTER: &str = "\
Examples:
  Remove the project you are in:
  $ cd ~/code/app && devtab remove

  Remove a project by its id (from `devtab list`):
  $ devtab remove p_abcdefgh23

Exit codes: 0 removed; 1 no such project; 4 the companion is not running.";

pub const LIST_ABOUT: &str = "List the projects with their class, state and folder";

pub const LIST_LONG: &str = "\
Prints each added project: its id, its class (view: read-only), how it got that class (terminal), its state (open, \
missing when the folder moved or is gone, error) and its folder.

Changes nothing.";

pub const LIST_AFTER: &str = "\
Examples:
  $ devtab list

Exit codes: 0 listed; 4 the companion is not running.";

pub const STATUS_ABOUT: &str =
    "Show whether the companion and its server run, and how many projects it has";

pub const STATUS_LONG: &str = "\
Prints the companion's version, who started it (launchd or a terminal), the state of the pinned openidea-server \
(running, restarting, refused), the number of projects and of open browser connections, and any problem.

Changes nothing. For a full check use `devtab doctor`.";

pub const STATUS_AFTER: &str = "\
Examples:
  $ devtab status

Exit codes: 0 running; 4 not running.";

pub const DOCTOR_ABOUT: &str =
    "Check the installation and the running companion, and say what to fix";

pub const DOCTOR_LONG: &str = "\
Checks, and prints one line per check (ok, warn or fail):
  - the launchd agent's file and whether launchd has it loaded;
  - the Native Messaging host manifests in each browser and the extension ids they allow (a development id is a \
warning);
  - the relay and the supervisor binaries;
  - from the running supervisor: the permissions of its folders and sockets (0700 and 0600), the server's state, \
version and pin, that the server trusts nothing, whether sandboxed processes can be recognised, each project's state \
and its volume.

Project folders are not printed unless --verbose. Changes nothing.";

pub const DOCTOR_AFTER: &str = "\
Examples:
  $ devtab doctor
  $ devtab doctor --verbose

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

pub const INSTALL_HOST_ABOUT: &str =
    "Register the companion with the browsers (Native Messaging host manifests)";

pub const INSTALL_HOST_LONG: &str = "\
Writes the Native Messaging host manifest dev.devtab.companion.json into each browser found (Google Chrome, Chrome \
Beta, Chrome Canary, Chromium, Brave, Microsoft Edge), so that the extension can reach the relay devtab-host. The \
manifest names the relay's path and the extension ids allowed to connect; nothing else can connect.

An unpacked (development) extension has no fixed id unless its manifest has a key: give the id shown on \
chrome://extensions with --dev --extension-id. The id is checked: 32 letters a to p.

What changes on this machine:
  <browser profile>/NativeMessagingHosts/dev.devtab.companion.json   one per browser found
  ~/Library/Application Support/DevTab.Dev/host.toml                 the allowed origins and the manifests written

What the browser can do now: the extension with that id can connect to the companion and read the projects you \
added. Running it again replaces the manifests.

To undo: `devtab install-host --remove`.";

pub const INSTALL_HOST_AFTER: &str = "\
Examples:
  Register the development extension in every browser found:
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop

  Register it for a browser profile folder of your own (a test profile):
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop --browser-dir ~/test-profile

  See what would be written:
  $ devtab install-host --dev --extension-id abcdefghijklmnopabcdefghijklmnop --dry-run

  Remove every manifest written:
  $ devtab install-host --remove

Exit codes: 0 done; 1 nothing could be written; 2 wrong usage (a bad id).";

pub const START_ABOUT: &str = "Start the companion through launchd";

pub const START_LONG: &str = "\
Asks launchd to start the agent dev.devtab.companion (`launchctl kickstart`) and waits until it answers. The agent \
must be registered first (`devtab init`). The extension starts the companion the same way when it is not running.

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
extension connects.

Changes nothing on disk except the removed sockets.

To undo: `devtab start`.";

pub const STOP_AFTER: &str = "\
Examples:
  $ devtab stop

Exit codes: 0 stopped; 4 it was not running.";

pub const ABOUT_ABOUT: &str = "Print versions, the pinned server, and its licence and notices";

pub const ABOUT_LONG: &str = "\
Prints the companion's version, the pinned openidea-server's version and SHA-256, and where its licence (Apache \
License 2.0) and notices are; with --licence, prints them in full.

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
