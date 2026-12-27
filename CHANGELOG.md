# Changes

## 0.3.1

The companion knows which browser each profile is in, and two versions with the same major number understand each other.

- New: the companion knows which browser each profile is in, as its page says it: `devtab profile list` shows it, and the
  page that asks what a new browser is to be can tell the profiles there are apart. A profile known before gets its
  browser when it next connects. A profile nobody named is now called as its browser (`Chrome`, `Chrome-3f2a` when there
  is one already) instead of `DevTabDev-3f2a`; names there are stay ([docs/guide/profiles.md](docs/guide/profiles.md)).
- Changed: what a later version wrote into the companion's files, or a later page says when it connects, no longer stops
  this one. It leaves out what it does not know, says so in its log and in `devtab doctor`, and keeps it in the file. What
  such a word stands in is taken as the stricter: a project with one is listed and not opened, a trusted folder with one
  is not trusted. Before, one unknown word in `config.toml` started the companion with no projects.
- Security: `serde_json`, `url`, `curve25519-dalek` and `p521` at the versions that fix their published advisories.
- API (additive, announced in `welcome.methods`): `profile.setBrowser`; `browsers` in `profiles.list`.

## 0.3.0

One companion for all your browser profiles, each with its own projects and scratches; Firefox; and a project added
without a terminal.

- New: each browser profile has its own projects and scratches. One companion serves them all, knows a profile by the
  number its page names, and answers what another profile holds as if it were not there; a folder's class, its
  permissions to push, its trusted folder and its local history stay the same in every profile that has it. After this
  update every known profile keeps everything it showed, and nothing is asked; a new profile, with an extension that can
  ask, is new or continues as one of the others. `devtab profile list`, `rename`, `use` and `clear`; `--profile` for
  `devtab add` (more than once), `remove`, `scratch new` and `scratch list`; `devtab list` names the profiles. An open
  page shows at once what was added to its profile from the terminal or the menu bar
  ([docs/guide/profiles.md](docs/guide/profiles.md)).
- New: a project without a terminal. The page can ask for the system's window to choose a folder, which the menu bar
  program shows; the menu bar has Add Project…, with several browser profiles the submenu Add Project To. The folder is
  added as `devtab add` adds it, to the profile of the page that asked or the one chosen, and is on its open pages at
  once. The page neither names nor sees a path. When the menu bar program is not running, the page shows the command as
  before; that command, and the one of `project.requestAdd`, now name the profile when a terminal would choose another
  ([docs/guide/projects.md](docs/guide/projects.md)).
- New: Firefox. `devtab init` registers the companion there when Firefox is on the machine, and projects, the terminal,
  scratches and `devtab open` work as in the other browsers. The page has to connect once before `devtab open` can start
  Firefox. After this update run `devtab init` again; `devtab doctor` says so too. On Ubuntu the Firefox from the Snap is
  registered too: the system asks once whether it may start the companion, and `devtab doctor` says when the answer kept
  is a no and how to be asked again. On Linux a Firefox from a Flatpak is not registered. On Windows a Firefox from the
  Microsoft Store is not registered either ([docs/guide/browser.md](docs/guide/browser.md)).
- Fixed, on Windows: an open Firefox stayed behind the other windows when `devtab open`, "Open with" or the menu bar
  opened a file or a scratch in it, and after `devtab open` in a terminal any browser did. With a page that can ask for
  it, the companion now brings the browser's window forward, unless Bring this window to the front is off
  ([docs/guide/browser.md](docs/guide/browser.md#the-browsers-window-comes-to-the-front)).
- Changed: removing a project on the page, and deleting a scratch there, takes it out of the page's profile; it leaves
  the companion when no other profile holds it. `devtab remove` without `--profile` still removes it everywhere.
  `devtab profile clear` empties a profile no longer used of what the others have.
- Changed: the opening of a project's file or of a scratch goes to a page of a profile that holds it, also when another
  page has the focus.
- Fixed, on Linux: a program that a click in the terminal had opened a file, a folder or an address in closed when the
  companion stopped, failed or restarted, after an update too. A companion that systemd started ran it in its own unit,
  and systemd ends a unit's programs with it. Such a program, and a browser the companion starts, now runs in a scope of
  its own. The update to this version still closes the ones 0.2.0 started: save your work in them first
  ([docs/linux.md](docs/linux.md)).
- Fixed, on Linux: after a log-in, a click in the terminal that opens a file, a folder or an address outside the page
  did nothing until the companion was restarted. systemd starts the companion before the desktop tells it the display.
  The companion now asks systemd for the environment each time it starts such a program, or a browser.
- Fixed, on Linux: for the same reason a program with a window, started in the terminal, found no display after a
  log-in. A new session has it now; one that is open keeps the environment it started with.
- New file `profiles.json` in the state folder. Nothing was added to `config.toml` or to the scratches' records: a
  previous version reads them as before, shows everything everywhere, and leaves `profiles.json` alone.
- New file `firefox.json` in the state folder, which a previous version leaves alone too.
- API (additive, announced in `welcome.methods`, `welcome.events` and `welcome.limits`): `profile` in `hello` and in
  `welcome`; `profiles.list`, `profile.choose`, `profile.setName` and `profile.addProject`; the event
  `profiles.changed`; the errors `profile-not-chosen` and `profile-chosen`; `limits.maxProfileNameChars`.
  `projects.changed`, `scratch.changed` and the count of `terminal.changed` go only to the pages they concern. A page that
  sends no `profile` in `hello` works as before. `project.chooseFolder`, the event `project.folderChosen` that says how its
  window ended, and `companion.state.folderWindow` with the event `companion.folderWindow`: whether there is a window.
  `address` in `hello`, which only the extension in Firefox sends. `page.bringForward`, only on Windows.
- The menu bar program stands on GPUI 0.3.0 and gpui-component 1.1.0 (before: `gpui-pre` 0.3.12 and 0.10.0). Its menu
  and windows are the same.

## 0.2.0

The companion updates itself, and keeps a fuller local history: labels, files followed through renames, groups
and git marks, and its own watching of the projects' files.

- New: the companion updates itself. Once a day it asks the release service, or GitHub when the service does not
  answer, for a newer version signed by its own key, downloads and checks it, and in the mode `auto` restarts into it
  when nothing is busy; a version that does not start with its server running is taken back. `devtab update` checks,
  installs and shows the state; `devtab update mode|channel|source` chooses how; the menu bar has Check for Updates…
  and an Updates submenu; `devtab init` says which mode is in effect. Versions 0.1.0, 0.1.1 and 0.1.2 do not
  update themselves: the first version with the updater is installed as the first time, with the one command below on
  macOS and Linux or by hand ([docs/guide/updates.md](docs/guide/updates.md)).
- New (macOS, Linux): an update puts the new `bin` folder in the old one's place in one step and keeps the old one as
  `bin.previous`; on macOS every new program must be signed by the same Apple developer team as the running one. On a
  Linux file system that cannot exchange two folders, `bin` becomes a link at the first update.
- New (Windows): the companion installs its updates too, program by program (each is missing for a moment, and one
  still running is renamed aside and removed later). The programs are not code-signed yet: an update is held to its
  signed statement and its version.
- API (additive, announced in `welcome.methods` and `welcome.events`): `update.status`, `update.check` (at most once
  per `limits.minUpdateCheckIntervalMs` from the pages) and `update.restart` (into the version already ready, once per
  version, `endBusySessions` after the person's yes); the events `companion.restarting` and `update.changed`; the
  error `update-unavailable`. The page never changes the mode, the channel or the source.
- Changed: the documents say that besides a push and a fetch the companion uses the network for its own update
  (`docs/security.md`, "Updates"; the README; the guide's pages on pushing and on what it reads).
- Changed: a release's archives carry a build provenance attestation (`gh attestation verify <archive> --repo
  <owner>/<name>`), and, once the update's keys are set up, a signed `<archive>.update` beside each: the statement the
  companion's own update will check.
- New: labels in a project's local history — a name for a moment, "before refactoring". The page puts, renames and
  deletes them in a writable project (`history.putMark`, `history.renameMark`, `history.deleteMark`), and shows them in
  the project's and a file's history, with the file as it was at each; `devtab history label`, `labels`, `relabel`
  and `unlabel` do the same in any added project. Only the companion keeps them (`snapshots/<id>/marks.jsonl`); they
  go with the versions of their day and with a purge, and the pages hear `history.changed`. A previous version leaves
  the labels alone.
- New: a file renamed or moved on the Projects page keeps its local history: the companion keeps where it went
  (`snapshots/<id>/renames.jsonl`), and `history.file` with `renames: true` goes on with the versions of the old name,
  which `diff.sides` and `history.restore` take for the file as it is named now; `history.project` with
  `renames: true` names where such a file went and no longer lists it as deleted. Up to 32 renames back
  (`welcome.limits.maxRenameHops`); a rename made outside the page is not followed. Asked without `renames`, the
  answers are as before, with a hint `renamedFrom`. A previous version leaves the links alone.
- New: the copies of one action of the page that writes several files are one group of the local history: deleting a
  folder ("Before deleting the folder …"), discarding changes ("Before discarding changes"), and Smart and Force
  Checkout as before, each group with a time of its own; `file.delete` and `git.rollback` name it (`group`,
  `groupTimeMs`). `history.project` with `groups: true` gives a group as one entry, and `history.group` lists its
  points page by page. Retention keeps or removes a group whole.
- New: after a commit, an undone commit, a push, a pull that brought commits and a switch of branch made from the page,
  the companion puts a mark of its own in the project's history ("Commit 3f9a1c2 to main", "Push of 2 commits to
  origin/main"); `devtab history labels` lists them. What is done in a terminal is not marked.
- New: `devtab history report` counts how complete the local history is — working sessions (a project's day with a
  change), gaps by their cause, file events the system lost, changes kept without their version for lack of room or
  a failed write; `--json` without paths, `--reset`; one line in `devtab doctor`. The counts stay on this machine in
  `history-report.json`, which a previous version does not read.
- New: the local history's term and size are a setting. `devtab history keep` sets how many working days (1–365,
  5 by default) and how much room (64–2048 MiB, 512 by default) each project's history keeps, for every project or
  one; `devtab history status` shows them, and so does the extension's Settings. They are `[history]` in
  `config.toml`, which versions 0.1.x do not read: before installing one of those by hand, see "Undo" in
  [docs/guide/updates.md](docs/guide/updates.md).
- New: the extension from Microsoft Edge Add-ons connects without its id being given, as the one from the Chrome Web
  Store does. A browser is registered for it by `devtab init`.
- Fixed, in the new update itself: `devtab update` of a version that was taken back before waits for how this
  installation ends, instead of answering at once with the end of the one before; a version installed after all is no
  longer listed as taken back (`devtab update status`, `update.status`), and the journal does not give an earlier
  refusal as the reason when an installation stopped before it replaced anything.
- Fixed, in the new update itself: a new version that takes the helper's question and never answers is taken back after
  the two minutes as one that does not start; one question of the helper now takes 5 seconds at most.
- Fixed, in the new update itself: a command of the service manager or of the menu bar program that never ends no
  longer holds an update for good. It is ended after two minutes: a new version that could not be started is taken back,
  one that runs stays installed. Why a version was taken back is written before the one before is started again.
- Fixed: a project the server did not open once — a busy machine right after the start, say — stayed in `error`
  until the companion started again or the next day's reopening; the companion now tries it again every minute. And a
  project added at the very moment the server became ready could stay in `error` although the server had it open.
- Fixed: `git.hunks` of a folder that `git.status` lists (a repository inside the project) answers
  `reason: submodule` instead of failing, so the page's Commit view shows the chunks of the other files again.
- Changed: the companion watches every added project's files itself and records the changes made outside the page in
  its own history (`External change`, `Deleted`), from its start, whether or not its server has the project open, and
  keeps `Saved` after each write from the page. Nothing is dropped: a batch of any size is recorded whole, as one
  group; when the system loses file events, or a queue is full, the companion checks the whole project against what
  it last saw (`snapshots/<id>/tree.json`) and the gap says so (`cause: "lost-events"` in `history.gap` and the gaps of
  the feeds). A check without cause runs every hour and after a large batch. The server's history is shown only for its
  versions from before that watching began (`snapshots/<id>/watch.json`); its later ones are not served. Left out as
  before, and now also the names the server's history left out (`node_modules`, `target`, `.DS_Store`, …), never
  opened; `.ignore` files are not read. Automatic copies stop 256 MiB below the hard budget, so that the page's writes
  go on. `devtab history status` and `devtab doctor` say how each project is watched; `devtab history watch server`
  goes back to the server's history for one release. A previous version does not read the two new files and shows
  the server's points as before.
- New: a release's programs name the product's links: the website on the last line of `devtab --help` and
  `devtab status`; the website, the source on GitHub, what is new in this version (its GitHub release, these notes)
  and where to report a problem in `devtab about`; Website, Source on GitHub and Report a Problem in the menu bar.
- New (macOS, Linux): one command installs the companion and sets it up —
  `curl -fsSL https://devtab.dev/install.sh | sh` (`sh -s -- --extension-id <id>` for an unpacked extension). Each
  release carries its `install.sh`, with the SHA-256 of its archives written in: it checks the download, puts the
  programs in the state folder's `bin/` (the one before stays in `bin.previous/`), links `~/.local/bin/devtab`, adds
  one marked line to the shell's startup file when `~/.local/bin` is not on `PATH`, and runs `devtab init --yes`;
  `--no-init`, `--no-menubar`, `--no-modify-path` and `--dry-run` change that. No password is asked. A release is
  published only after its script installed it on macOS and Linux.
- New: `devtab uninstall` removes the companion — Open With and links, the menu bar's icon, the companion itself, the
  browsers' host, the background agent, `~/.local/bin/devtab` and the marked line, the programs; `--purge` also its
  state folder, after asking (`--yes` for scripts). macOS and Linux.
- The companion's own watching (`crates/devtab-watch`) is derived from OpenIDEA's `crates/ide-vfs/src/watch.rs` and
  `rules.rs` at commit `bf36cc08`, with changes: no IDE events, a batch type of its own, lost events and a full queue
  reported as a rescan, the pauses as parameters, `.ignore` files not read, no paths in the log.
- Changed (Linux, building): `packaging/install-dev.sh`, `script/package` and `script/check` ask pkg-config for the
  menu bar program's development packages (`fontconfig`, `xcb`, `xkbcommon`, `xkbcommon-x11`) before they build
  anything; when one is missing they say what to install on Debian and Ubuntu, Fedora and Arch, and the option
  `--no-menubar`, and stop, instead of failing in `yeslogic-fontconfig-sys`'s build script minutes into the build.
  `docs/linux.md` gives the list proven on a bare Ubuntu 24.04 (`libxcb1-dev` named, `libwayland-dev` and
  `libfreetype-dev` no longer: Wayland is loaded when the program runs, FreeType comes with fontconfig's package) and
  the compiler and `git` the whole build needs.

## 0.1.2

The extension from the Chrome Web Store connects without its id being given.

- New: `devtab init` and `devtab install-host` register the browsers for the extension from their stores without
  `--extension-id`, and `devtab open`, the file manager's Open With and the menu bar find it. Run `devtab init` once
  after updating. A development id given before stays allowed beside it, and `devtab install-host --dev --extension-id`
  adds one beside it.
- New: `devtab doctor` says when the browsers are registered only for a development extension and the extension from
  the store could not connect.

## 0.1.1

Installing on Linux and Windows, the tray icon, and the terminal's links. Windows is a preview.

- New: `devtab menubar autostart on|off|status`, and a Start at login setting: the tray program starts at login by the
  system's own list — the desktop's autostart folder on Linux, the Run key on Windows, launchd on macOS — and follows
  what the person switches off there. `devtab menubar on` moves an earlier install's unit or task to it.
- New: a Tray icon setting: Automatic (by the taskbar's or the desktop's theme), White, Black or Colour.
- Changed: the tray program's Settings window scrolls and can be resized.
- Changed: a path in a terminal's output is looked up only on this computer: no network share, device path, `/net`
  folder or link that leads there is ever asked (D88), and a `file:` address of another computer is not opened.
- Changed: a click on a path waits up to two seconds for a slow disk; a path or an image a disk does not answer in time
  is `rate-limited`, not `not-found`.
- Fixed: on a git without `check-attr --source` (Apple's 2.39), a switch to a branch whose `.gitattributes` adds a
  filter is refused, as on a newer git.
- Fixed: a closed terminal session no longer leaves its program waiting or a child of its group behind.
- Changed (Windows): the help and messages of `init`, `env` and `doctor` describe Windows.
- Fixed (Windows): `devtab init` and `devtab menubar on` end when their output is piped, and closing the terminal that
  ran them no longer ends the tray program.
- Windows: a release also has the Windows preview, `devtab-<version>-windows-x86_64.zip` (not signed yet); the
  release notes and the README in the archives say so.
- Changed: `devtab init --extension-id STORE_EXTENSION_ID_PENDING` (the documentation's text until the store gives
  the extension its id) says what it stands for and to run `devtab init` without `--extension-id`.
- Changed (Linux): `devtab menubar on` (and `init`) refuses to register the tray program when the system lacks a
  library it needs (`ldd`), naming the package (`libxkbcommon-x11-0` on Ubuntu); `devtab menubar status` and
  `devtab doctor` name it too; the tray program's unit stops after five failed starts a minute.
- Changed (Linux): when no browser is found, `devtab init` names a Snap or Flatpak browser it sees (Ubuntu's own
  Chromium and Firefox), which cannot start the companion, and says to install a deb or rpm browser and run
  `devtab init` again.
- Changed (Windows): `devtab env capture` and `init` take the environment for git hooks from the one Windows gave the
  companion at login (the person's and the system's variables) instead of failing for want of a login shell.
- Fixed (Windows): a mapped network drive whose server is gone no longer stops the terminal's links to this computer's
  files, nor its images. A click on a path of such a drive says that the disk did not answer, not that the file is not
  there.
- Changed (Windows): `devtab menubar on` and `status` say that Windows may put the icon among the hidden icons, and
  when a policy (`NoTrayItemsDisplay`) hides the whole notification area.

## 0.1.0

The first release: macOS (Apple silicon and Intel) and Linux (x86_64 and arm64).

- API (additive, announced in `welcome.methods`): `terminal.findPath` finds where a path with spaces under the
  pointer ends by reading the names in folders (read-only, never told); limits `maxTerminalPathStarts`,
  `maxTerminalPathBases`, `terminalPathReaddirs`, `terminalPathDirEntries`, `terminalPathStats`, `terminalPathMs`;
  `terminal.openPath.base`, and a name with another kind of space (U+202F) opens from a plain space.
- The read-only companion: the supervisor `devtabd`, the Native Messaging relay `devtab-host`, the command line
  `devtab` (`init`, `add`, `remove`, `list`, `status`, `doctor`, `journal`, `install-host`, `start`, `stop`, `about`,
  `completions`), API version 1 with the read methods, pinned `openidea-server` 0.1.44.
- Classes: a project is read-only ("view") or writable ("mine"). New commands: `devtab add --write`,
  `devtab read-only`, `devtab trust [--name] [--read-only | --writable] [--list]`, `devtab untrust`,
  `devtab env capture`, `devtab env show`, `devtab resume-requests`.
- Changed: `devtab add` takes any folder, not only the current one; making a project writable for a folder other than
  the current one asks you to type the folder's name on the terminal and is refused without a terminal.
- Changed: `devtab init` also captures the environment for git hooks from the login shell, offers to trust a folder
  and to add the current repository; `devtab init --yes` asks nothing.
- Changed: `devtab list` shows the class's origin (`terminal`, `dialog`, `location`, `person`) and the trusted folder.
- Changed: `devtab about` names the companion's licence (`FCL-1.0-ALv2`); `--licence` prints it with the server's.
- API (additive, announced in `welcome.methods`): `locations.list`, `project.requestAdd`, `project.requestMine`,
  `project.setView`, `project.remove`, `env.requestCapture`; `project.state.locationName`; `via: person`; event
  `projects.changed`; `project.changed.via`; `confirmation-unavailable.data` (`reason`, `command`). This version has
  no confirmation window: requests that need one answer `confirmation-unavailable` with the command to run instead.
- Changed: `git.status.diskHash` is now the same hash as `file.read.hash` and `git.hunks.diskHash` (SHA-256 of the
  text as `file.read` returns it), not a hash of the file's bytes.
- Writing files in writable projects. New API methods (additive, announced in `welcome.methods`): `file.save`
  (compared with `baseHash` on the decoded text; `conflict` when the file changed, also when it changes just before
  the write), `file.create`, `folder.create`, `file.rename`. A save keeps the file's encoding, byte order mark and line
  ends; a character the encoding cannot hold is refused (new error `not-encodable`). New files are UTF-8, no byte order
  mark, LF.
- The write policy (`crates/devtabd/src/policy/write.rs`): `.git` at any depth, symlinks (and a check after every
  write), secrets and names ending with a space or a dot are refused; files that run code (`policy/protected.toml`,
  the folder of `core.hooksPath`) are written and marked — the answer's `protected` names the rule, the journal
  records it.
- A copy before every write, in `snapshots/<project id>/` (compressed, by SHA-256, 0700/0600): one per editing session
  of a file (the companion's session: ten minutes without a write), and one whenever the file changed outside. A hard
  budget of 2 GiB and a floor of 2 GiB free space refuse writes with `disk-low`.
- `file.delete` and the deletion policy (`delete = "trash"`): to the Trash or nothing. This version has no Trash: the
  method answers `trash-unavailable` and is not announced. The server's `fs_delete` is not in the command enum.
- New limits: `writesPerSecond` (10), `minSaveIntervalMs` (500), `editSessionMs` (10 minutes), `maxFolderFiles` (2000),
  `snapshotBudgetBytes` and `diskFloorBytes` (2 GiB each). Error codes now sent: `secret-file`, `conflict`, `exists`,
  `too-many-files`, `trash-unavailable`, `disk-low` (`data` adds `usedBytes`, `budgetBytes`), `not-encodable`;
  `protected-path` has the rules `symlink` and `read-only-file` besides `git-dir`.
- Changed: the companion writes the server's settings file before every start, with EditorConfig off — the pinned
  server otherwise applies `.editorconfig` files from the project and every folder above it to the line ends of a save.
- Changed: a project whose `.openidea/settings.toml` changes the server's local history, exclusions, content roots,
  EditorConfig, line ends or encodings of new files (or that has `.openidea/workspace.json`) is not opened or reopened
  until the keys are removed; the reason is in `companion.state.problems` and `devtab doctor`.
- Fixed: `file.read.lineEnding` is counted in the file's bytes; it said the majority (never `mixed`) and could follow
  an `.editorconfig`.
- Changed: `devtab doctor` shows the server's settings, the deletion policy, the space the copies take and the free
  space.
- Changed: what depends on the operating system is behind one boundary (`crates/devtabd/src/sys/`,
  `crates/devtab-companion-api/src/platform/`), and the server pin is a table by system and architecture.
- Committing in writable projects, with the person's own git (the server stays restricted). New API methods
  (additive, announced in `welcome.methods`): `git.commit` (the checked files and hunks, counted from HEAD, in a
  temporary index of the companion's own; the person's index keeps what was staged in a terminal — `indexKept`;
  `runHooks: false` is `--no-verify`; the output of git and the hooks is streamed; cancellable; a time limit),
  `git.rollback` (whole files back to HEAD through the write policy, with a copy first), `git.undoCommit` (the last
  commit of the branch when not pushed), `git.messages` (the last 20 commit messages of a project).
- Error codes now sent: `stale-selection`, `hunks-unsupported` (`data.path` added), `nothing-selected`,
  `identity-missing`, `hook-failed`, `hook-tool-missing`, `hook-timeout`, `index-locked`, `signing-failed`,
  `undo-unavailable` (reason `detached` added); new `operation-in-progress`; `protected-path` has the rules
  `git-filter` and `submodule`. `confirmation-required` stays reserved.
- `git.status.files[].diskBytesHash`: SHA-256 of the bytes of a file without a text hash (binary, above the text
  limit), so that a commit or rollback can tell it changed. `git.hunks.reason` adds `submodule` and `line-ends`.
- The environment of git and its hooks is composed from exactly the captured variables, what the person added and
  the supervisor's own (`HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `SSH_AUTH_SOCK`, `GIT_TERMINAL_PROMPT=0`,
  `GIT_EDITOR=:`, `GIT_PAGER=cat`, `SSH_ASKPASS_REQUIRE=never`). New commands: `devtab env path-add [--project]
  [--inside-project] [--remove]`, `devtab env keep [--project] [--remove] NAME[=VALUE]` (forbidden names refused),
  `devtab doctor --commit <PATH|ID>` (runs the project's `pre-commit` hook as a commit would and names a missing
  program). `devtab env show` shows what was added.
- Every git the companion runs outside `add`, the commit itself and `git hook run` is guarded: fsmonitor, hooks,
  filters, config-defined hooks, signature verifiers and the external diff of a repository never run.
- New limits: `commitTimeoutMs` (5 minutes), `maxHookOutputBytes` (64 KiB), `maxHookStreamBytes` (1 MiB),
  `maxGitPaths` (5000). New folders in the state: `messages/`, `run/git/`.
- Changed: `project.state.hooks` looks in the folder `core.hooksPath` names in the repository's config.
- Changed: the confirmation for making a project writable says that the page can commit there and that a commit runs
  the repository's hooks.
- Local history. The feed merges the server's local history, the companion's own copies (`source: companion`) and the
  commits: `history.file` also serves files that are gone (their copies and commits; the server's points only when
  the companion saw a regular file there, never after a symlink) and returns the gaps; `history.project` fills
  `deleted`, its `next` is a cursor that stays valid while new points arrive. `history.content` serves the companion's
  copies (`\n` line ends; a copy that is not UTF-8 reads as `windows-1252`); `diff.sides {point}` too.
- The companion's own copies, besides those before each write: a baseline of the uncommitted files when a project is
  added or made writable (`Uncommitted when added`, `Uncommitted when made writable`); after it was not running (at
  start, also after the server failed, when a removed project is added again) the files changed or gone meanwhile
  (`Changed while away`, `Deleted while away`) and a gap (new event `history.gap {from, to, paths}`,
  `project.state.historyGaps`, `history.file.gaps`); the top-up of what the server's history leaves out (a batch of
  more than 400 paths from the 401st on, files above 2 MiB, files that are not UTF-8: `External change`). They leave
  out `.git`, ignored files, secrets, binary files, files above 5 MiB and the person's patterns; files are read
  without following a symlink. Retention: five working days and 512 MiB per project, copies before a write at least a
  day; the hard budget of 2 GiB holds (an automatic copy is skipped, the problems list says so).
- New API methods (additive, announced in `welcome.methods`): `history.restore {project, path, point, currentHash}` →
  `{restored, before, hash, protected}` — writable projects only, through the write policy, after a copy `Before
  restore`; `history.requestPurge {project}` — asks the person (this version answers `confirmation-unavailable` with
  `devtab history purge <folder>`).
- New commands: `devtab history purge [PATH|ID] [--yes]` (deletes the server's history folder of a project and the
  companion's copies, then opens the project again; also for a removed project, whose id is then forgotten),
  `devtab history exclude [--project] <PATTERN>`, `devtab history include [--project] <PATTERN>`.
- Changed: `not-encodable` is also sent by `history.restore` (a copy that is not UTF-8 into a file that is not
  `windows-1252`); `secret-file` names restoring. New state in `snapshots/<project id>/known.json`.
- API (additive, API version 1 unchanged): `git.status.headUndoable` and `git.status.headUndoReason` (`not-mine`,
  `detached`, `root`, `merge`, `pushed`, `unknown`; null when undoable) — the check `git.undoCommit` makes, from the
  same function, so that the page offers Undo only when it would work. In a writable project `git.status` now runs
  the companion's own git for it, guarded (nothing a repository's configuration names runs); a view project runs
  none.
- API: `git.hunks` answers `chunkable: false`, `reason: new-file` for a file that is not in HEAD (untracked or only
  added to the index), as `git.commit` answers `hunks-unsupported` with `new-file` for a choice of its hunks; it
  used to give the server's hunks of such a file.
- API: `companion.state.deletePolicy` is `unavailable` while the companion has no Trash (it said `trash`), `trash`
  when deletions go to the Trash — the same condition that lists `file.delete` in `welcome.methods`; its schema is
  now these two values instead of any string.
- Fixed: `file.read.protected` and `tree.list`'s `protected` use the write policy's own classification, so a file
  in the folder of the repository's `core.hooksPath` is marked before its first write, not only in a write's answer.
- Fixed: the summaries of `git.commit`, `git.rollback` and `git.undoCommit` in the contract and `docs/api.md` held
  runs of spaces; a test now refuses a run of spaces or an indented line in every summary and description.
- API (additive, API version 1 unchanged): every point of `history.file` and `history.project` has `content`
  (boolean): true when `history.content`, `diff.sides` and `history.restore` give its text, false when they answer
  `not-found` (`Before create`, `Deleted while away`, a write's `Before …` of a binary file or one above the text
  limit, the commit that deleted the file). One rule decides both, so a page no longer needs to recognise such points
  by their label; older companions do not send the field.
- To tell whether a commit holds a file, the companion asks the server for the entries of the file's folder in that
  commit: one more read-only server command, `vcs_revision_children` (allowed in the server's restricted mode), sent
  by `history.file` once per listed commit and by `history.content`, `history.restore` and `diff.sides` for a commit
  point; golden answers added.
- Fixed: `history.project.deleted` left out a gone file whose only points had no content (for example a file from
  HEAD deleted while the companion was stopped: only `Deleted while away`, while its commits could still restore it).
  It now lists every gone file with a point in the feed, whatever `since`, `cursor` and `limit`.
- API (additive): `welcome.limits` announces every limit `docs/api.md` documents, with the values the companion
  enforces (`maxHistoryPage` among them); it had only `maxRequestBytes` and `maxTextBytes`. A test checks that every
  limit the documentation names is announced.
- Open files: one file outside the added projects, opened by a person. New commands: `devtab open <FILE> [--line
  N[:M]] [--read-only]` (no window; never starts a browser — without a page the file waits two minutes),
  `devtab files list`, `devtab files forget <FILE|ID> | --all`, `devtab files policy [--executes edit|read]`.
- New API methods (additive, announced in `welcome.methods`; scopes `file` and `file-edit`): `page.activity`,
  `openFile.pending`, `openFile.claim` (a file of its own, `kind: file`, or a file inside an added project,
  `kind: project`), `openFile.list`, `openFile.read`, `openFile.save`, `openFile.history`, `openFile.historyContent`,
  `openFile.restore`, `openFile.forget`; event `open.requested {token}` (to the page with the latest focus); error
  `not-editable {reason}`; `companion.state.openFiles.executes`. New limits: `maxOpenFiles` (20), `openFileIdleMs`
  (30 days), `openTokenMs` (2 minutes), `maxPendingOpens` (8), `opensPerTenSeconds` (5).
- The policy of places (`crates/devtabd/src/policy/places.rs`, lists in `sys::folders`): secret places read-only,
  files that run by themselves writable with the mark `executes` (or read-only with `[files] executes = "read"` in
  config.toml), not UTF-8, another volume, a file the person cannot write and `--read-only` read-only; a file replaced,
  moved or turned into a symlink falls to read-only until opened again. The supervisor writes an open file itself (a
  temporary file beside it renamed over it, the permissions, byte order mark and line ends kept, a copy in
  `snapshots/<file id>/` first); the server is never asked. New state: `open-files.json`.
- The relay names the extension's origin to the supervisor as its own first frame on `browser.sock`; tokens of
  openings are bound to it. The journal's lines may name an open file by id (`file`); channel `companion` for what
  the companion does by itself (an open file dropped after 30 days, one that was replaced).
- Fixed: commits made in the same second (commit times have whole seconds) came in the order of their ids in
  `history.file`; a child now always comes before its parents, and the server's order decides between unrelated
  commits (`vcs_log`'s `parents` are read).
- Starting the browser: an opening with no connected page starts the browser (Chrome, Edge, Brave, Vivaldi or
  Chromium; not Arc) in the profile that holds the extension, on
  `chrome-extension://<id>/src/app/index.html#/projects/open/<token>`; not claimed in five seconds, once more; then the
  person is told (`devtab open` prints it, a journal line, a notification recorded only in this version). Changed:
  `devtab open` now starts the browser when no page is open (it waits up to ten seconds for the page). New commands:
  `devtab browser detect`, `devtab browser set --browser … [--path …] [--profile …] [--extension store|dev] |
  --reset` (`dev` only in a development build), `devtab browser show`, `devtab integrate [--when-closed
  start|notify]`; new settings `[browser] kind, path, profile, extension` and `[integration] when_closed` (default
  `start`); new state `browser.json`; `devtab doctor` says whether the browser, the profile and the extension in it are
  found.
- API (additive): `hello.install`, the page's install number (optional; 16 to 64 characters `A–Z a–z 0–9 - _`), which
  tells the companion which browser profile holds the extension. When the settings name the extension, only its pages
  get `open.requested`.
- Finder's "Open With": the new helper `devtab-open` (`crates/devtab-open`) and its application bundle
  `DevTab.Dev Open.app` (`packaging/app/open/`, assembled by `cargo run -p xtask -- assemble-open-app`): document types
  for text and source files with the role Editor and the rank Alternate (the system's defaults never change),
  `LSUIElement`. It hands each file to the supervisor's new socket `open.sock` (one request, `{entry: "file", raw}`;
  only the helper, never a sandboxed process) and yields its activation to the browser the supervisor names. The
  opening is the one `devtab open` makes, with `via: open-with`, the same places, limits and journal line (channel
  `open-with`); a file whose extension `[integration.open_with] types` does not list is refused; a name without an
  extension (`.zshrc`, `LICENSE`) is accepted and judged by the policy of places (`no_extension`). `devtab-open --file --
  <path>` does the same from a command line.
- New commands: `devtab integrate status`, `devtab integrate on open-with [--types …] [--no-extension
  accept|refuse]` (copies the helper to
  `~/Applications/DevTab.Dev/` and registers it with the system), `devtab integrate off open-with` (unregisters and
  removes exactly that); `url` comes in a later version, `all` is `open-with`. New setting `[integration.open_with]
  on` (default off), `types` (default: text and source files, by extension) and `no_extension` (default true); new
  state `integration.json`. `devtab doctor` says
  whether Open With is on, the helper there and known to the system. A debug build registers nothing unless
  `DEVTAB_REGISTRAR` names a stand-in. `packaging/install-dev.sh` installs the helper (unregistered);
  `packaging/uninstall-dev.sh` turns Open With off first.
- Links of the companion's scheme, only requests: `devtab://file/<absolute path, percent-encoded>[?line=N[&column=M]]`
  (one form, read as untrusted data; anything else, a fragment, another parameter, characters a URL does not hold,
  invisible characters, `.`/`..` segments are refused). The second bundle `DevTab.Dev Link.app` (`packaging/app/link/`,
  the same `devtab-open`, only the URL scheme `devtab`, `LSUIElement`), assembled with the first by
  `cargo run -p xtask -- assemble-apps` (the former `assemble-open-app` still works). `devtab-open --url -- <link>`
  hands one link over from a command line; `open.sock` takes `{entry: "url", raw: <link>}`. A link opens a file of an
  added project as that project's file and a file already open as it is, without a window; a secret place or a file
  that runs by itself is `not-found` (the same answer as no file, no window); any other file is refused
  (`[integration.url] outside = "refuse"`, the default while the companion has no window), or with
  `outside = "confirm"` asked in the companion's window and opened read-only (`via: link`). At most 5 links in ten
  seconds, counted apart from a person's openings; one window at a time; three cancels within ten minutes turn links
  off until `devtab integrate on url`. Journal channel `link`, saying what decided, without paths.
- New commands: `devtab integrate on url [--outside refuse|confirm]`, `devtab integrate off url`; `all` is now both
  entries. New setting `[integration.url] on` (default off) and `outside` (default `refuse`). `devtab integrate status`
  and `devtab doctor` show the links: on, stopped, the helper there and known to the system, whether another
  application claims the scheme. A debug build can name a stand-in for the confirmation window of links
  (`DEVTAB_CONFIRMER`). `packaging/install-dev.sh` installs the helper of links too (unregistered).
- Pausing writes: `devtab pause` switches every write of the page off at once — saves, new files and folders,
  renames, deletions, restores from history, commits, rollbacks, undone commits, writes to open files — each answers
  `paused` (now sent); reads go on. Kept across restarts (`pause.json` in the state folder) until `devtab resume`, which
  only a terminal can do. `devtab status` and `devtab doctor` show it; the journal records who paused and each resume.
- API (additive, announced in `welcome.methods`): `companion.pause` (the page may pause, never resume); events
  `companion.paused` and `companion.resumed` to every connection; `companion.state.paused` reflects the pause. The
  supervisor checks the pause for every write method in one place (`PAUSED_WRITES` in the allowlist), after the project
  or open file is found and before the parameters.
- Push from the Projects page (§6.9). New API methods (additive, announced in `welcome.methods`): `git.outgoing`
  (what a push of the current branch would send and where; the guarded git, no network) and `git.push` (the current
  branch to its upstream, or to the branch of the same name with `--set-upstream`; never forced, never `--no-verify`,
  never tags; streamed output with credentials in addresses written `***`; cancellable; `limits.pushTimeoutMs`,
  `limits.minPushIntervalMs`). The `push-*` errors are now sent, with `data` (`push-auth-failed`, `push-needs-input`
  and `push-network` also carry `output`; `push-remote-ambiguous` carries `command`); `hook-failed` and
  `hook-tool-missing` also name `pre-push`. No question ever reaches the page: `GIT_TERMINAL_PROMPT=0`, no askpass, no
  input, no terminal — a push that would ask is `push-needs-input` with the command for the terminal. Pushing is the
  only time the companion uses the network.
- The first push of a project to a remote's address needs the person: the companion's window (none yet) or the new
  command `devtab push-allow [remote]` in the project's folder; `devtab push-forget [remote]` forgets it. The
  permission names the remote and a hash of its push address after `insteadOf`/`pushInsteadOf` (a new address asks
  again) and is forgotten when the project is made read-only, its trusted folder removed, or the project removed.
- Changed: the server runs inside `devtabd` (D51). It is built from OpenIDEA's source at one commit (the `rev` of its
  crates in `Cargo.toml`, version 0.1.44) and started by the companion's own code over an in-memory channel; there is
  no separate `openidea-server` file, no `pins/openidea-server.toml` and no state "no server is pinned for this
  system", and `packaging/install-dev.sh` takes no `--server`. Programs the server starts (git, language servers) see
  the same environment as before: `devtabd` makes its own environment the server's once, at start. A server that
  fails — its thread panics, its loop ends, or it stops answering — ends `devtabd` with exit code 70 and the reason in
  the journal; launchd or the relay starts it again. The page then sees its connection end (`not-running`) and
  connects again: `server.restarted` is no longer sent (it stays in the contract), and the state `refused` now means
  only a server that broke an invariant of the handshake. `[server] binary` in `config.toml` is no longer used.
- New: `devtab status --verbose` names the repository and commit the server is built from; `devtab about` names them
  instead of the SHA-256 of a binary.
- A server that fails again and again is started after a growing pause, as before it moved inside: a `devtabd`
  started within 1, 2, 4 … 60 seconds of the server's first, second, third … failure in a row waits out the rest
  before it starts the server (the page is told `server-restarting` meanwhile); the count, kept in
  `server-failures.json` of the state folder, starts again once the server ran longer than a minute or failed more
  than ten minutes after its previous failure.
- New: how the server runs git is a setting, `[server] git` in `config.toml`, read when `devtabd` starts (D52).
  `devtab-git`, the default: the server runs `devtab-git`, a second name of `devtab` next to `devtabd` (a link
  `packaging/install-dev.sh` makes), which marks every descriptor above 2 close-on-exec and execs `/usr/bin/git` —
  a pipe or socket the companion is making at that moment no longer reaches the server's git. `direct`: the server
  runs git itself, as before (the known limitation stays for this way only). Without `devtab-git` the server is not
  started (`refused`, the reason in `devtab status`, the repair and the switch in `devtab doctor`). New command
  `devtab server git [--use devtab-git|direct]` (a change takes effect after `devtab stop` and `devtab start`, and it
  says so); `devtab status --verbose` and `devtab doctor` show the way in use. The sweep of descriptors moved into the
  crate `devtab-fds`, shared by `devtabd` and `devtab-git`.
- Changed: templates are no longer secrets — `.env.example`, `.env.sample`, `.env.template`, `.env.dist` and
  `.env.*.example` matched `.env.*`, so the page could not edit them and the companion's copies left them out; they
  are built-in exceptions now, next to the built-in list (`crates/devtabd/src/policy/secrets.rs`).
- New: secret names of your own. `devtab secrets list` prints the list in effect and where each pattern comes from;
  `devtab secrets add PATTERN [--remove]` adds a name pattern (`*.vault`) to `[secrets] names` in `config.toml`,
  `devtab secrets except PATTERN [--remove]` a name that is not a secret even where a pattern matches to
  `[secrets] except`. The syntax and checks of the built-in list (a file name, one `*` at most, no path, no control
  characters). Your exceptions win over every pattern, your patterns over the built-in exceptions. One effective
  list serves every rule — the read and tree marks, the write policy, the companion's copies, the places of open
  files, links — and a change applies at once, without a restart; exceptions apply to names only, never to the
  secret places of open files. The page has no method for it. `devtab doctor` shows your additions and warns about
  an exception that takes names from a built-in pattern. Guide: `docs/guide/secrets.md`.
- The debug log. `logs/server.log` and `logs/devtabd.stderr.log` no longer grow without a limit: the debug log
  rotates and its folder keeps to a budget, and `devtabd.stderr.log` is created 0600 by `devtab init`, made 0600 when
  `devtabd` starts and emptied then once it holds more than 1 MiB.
- Changed: one debug log for `devtabd` and the server inside it, `logs/devtabd.log`, through one `tracing` subscriber
  (the new crate `devtab-log`): JSON Lines by default (`ts`, `level`, `target`, `msg`, `pid`, then fields such as
  `conn` and `call`, named as in the OpenTelemetry log model), or text. The companion's own records from `info`,
  everything else from `warn`; at `debug`, a line `call finished` for every call of the page. `logs/server.log` is no
  longer written. Every record is cleaned: no tokens, no values of fields named like secrets, no credentials in
  addresses, paths only inside added projects (`p_<id>:<relative>`), the home folder `~`.
- New: `logging.toml` next to `config.toml` sets the debug log — levels as `RUST_LOG` directives, the format, the
  time, the sizes, which paths a record may hold, and the records from the extension (`[browser]`, off; see
  `log.write` below). Read again within seconds of an edit, at once after a `devtab log` command; a mistake in it
  never stops the companion and is named by `devtab doctor`. `DEVTAB_LOG` overrides its directives for a `devtabd`
  run in a terminal.
- New commands: `devtab log status`, `devtab log level <directive>… | --reset`, `devtab log tail [-f] [--lines N]
  [--level L] [--conn N] [--json]`, `devtab log path`, `devtab log init [--force]`, `devtab log clear [--yes]`.
  `devtab doctor` says where the logs are, their size against the budget, every log file that is not 0600, the
  levels in effect and what overrides them, the problems of `logging.toml`, and whether records from the browser
  are accepted.
- New: the extension's diagnostics. API (additive): `log.write` — a batch of the page's records (1 to 50, at most
  32 KiB), written to `logs/browser.log` only, never to `devtabd.log` or the journal; listed in `welcome.methods`
  only while the person accepts them (`[browser] accept`, off by default), otherwise `unknown-method`;
  `companion.state.log.browser` (`off` or the level taken). Each record is checked on its own (one of the wrong shape
  is dropped and counted), cleaned like the companion's own (a path in the message is always `<path>`), cut above 200
  characters or `[browser] max_record` (`cut: true`), written with the companion's time, the connection's `conn`
  (never the page's) and `src: "browser"`. The answer names the level in effect (the strictest of `[browser] level`,
  `[browser] categories` and a directive `browser=…`). One rate for all pages together (`[browser]
  records_per_minute`, 600): a batch without room answers `rate-limited`, one with room for part of it is cut and
  says `retryAfterMs`; nothing is written below `limits.diskFloorBytes` free (`disk-low`); `browser.log` rotates
  within its own budget (`[browser] max_bytes`, 8 MiB) and never removes another log's files; what was dropped is said
  in `devtabd.log` once a minute.
- New command: `devtab log browser on|off [--level L]`. `devtab log tail --source companion|browser|all` (all by
  default: both logs by time, so `--conn` shows the page's calls and its own records together); a record of the
  browser reads `browser: …` as text, its fields `fields.<name>`. `devtab log status`, `devtab doctor` and `devtab
  status` say whether the extension's records are accepted, from which level, and how many were written and
  dropped.
- New: the application icon. `DevTab.Dev Open.app`, `DevTab.Dev Link.app` and `DevTab.Dev Companion.app` carry
  `AppIcon.icns`
  (`CFBundleIconFile`), drawn from the product's mark — copies of its SVGs in `packaging/icons/` (`mark-128.svg`,
  `mark-48.svg`, `mark-16.svg`) — by `xtask assemble-apps` with resvg, at 16 to 1024 pixels on Apple's grid for macOS
  icons, and packed by `iconutil`. Nothing rendered is kept in the repository.
- New: the companion's icon in the menu bar (D56). `devtab-menubar`, the menu bar program, in its own bundle
  `DevTab.Dev Companion.app` (`LSUIElement`: no window, no Dock icon), started at login by the launchd agent
  `dev.devtab.menubar`. The icon is the template image of `packaging/icons/companion-macos-template.svg`, lit while the
  companion answers and dimmed when not; its menu shows the state in counts (the companion and its version, the
  server, pages connected, writing paused, problems — never a project's name or a path) and offers Open DevTab.Dev,
  Pause Writing or Resume Writing, Open Logs Folder, About DevTab.Dev Companion and Quit DevTab.Dev Companion (stops
  the companion and the menu bar until the next login or `devtab start`). It talks to the supervisor only through
  `admin.sock` with requests `devtab` has, and answers no confirmation. New commands `devtab menubar on|off|status`
  (`--dry-run` for `on` and `off`); `devtab init` turns it on as its second step (`--no-menubar` skips it; the later
  steps are renumbered 3–7); `devtab start` also starts it again after its Quit. `packaging/install-dev.sh` builds and
  installs the bundle, `packaging/uninstall-dev.sh` takes the agent away. Guide: `docs/guide/menu-bar.md`. Its stderr,
  `logs/devtab-menubar.stderr.log`, is created 0600 by `devtab menubar on` (so `devtab doctor` does not name it) and
  emptied, not deleted, by `devtab log clear`; Open Logs Folder opens the folder `devtab log path` prints.
- New: notifications. `sys::notify` no longer only records: on macOS the supervisor keeps each message (two minutes
  at most, the last 20) for the menu bar program, which takes them with the new request `menu-bar` every three
  seconds and posts them with `UNUserNotificationCenter` as "DevTab.Dev" (macOS asks once whether it may). Without
  the menu bar program they stay unshown, as before, and the journal's `browser.notify` lines keep them.
- New: `devtab browser open` (request `browser-open`): the DevTab.Dev page itself in the browser and profile an opening
  would start, by the same command line with the page's own address; the menu bar's "Open DevTab.Dev". New admin
  request `menu-bar` (read-only, not journaled): the state for the menu bar and the messages to post.
- The menu bar program is a GPUI application (D57; `gpui-pre` 0.3.12, `gpui-component` 0.10.0, `global-hotkey`
  0.10.0, from crates.io): the same menu and requests, plus **Open File in DevTab.Dev…** — the system's window to
  choose a file (also over a full-screen browser), then the file on the page as `devtab open <file>` opens it, the
  browser brought in front; Cancel gives the keyboard back — and **Settings…**, a window with the system-wide shortcut
  of Open File: ⌃⌥⌘O by default, recorded by pressing it (⌘ or ⌃ required; a shortcut of Chrome, macOS or the page is
  named; whether the system registered it is said). The setting is the program's own
  `~/Library/Application Support/DevTab.Dev/menubar.toml`; `devtab menubar status` shows it. The first implementation
  stays as an alternative chosen when building (`--no-default-features --features appkit`).
- New: scratches on disk (D58). The page may keep its scratches — files of no project — in the companion's own folder
  `scratches/` (0700, one file 0600 per scratch, `<id>.<extension>`, name and language in `.meta/`), by ids the
  companion gives (`s_` and 10 base32 characters), never by a path. New API methods (additive, announced in
  `welcome.methods`): `scratch.list`, `scratch.read`, `scratch.write` (without `id` makes a scratch; with `id` needs
  `baseVersion`, else `conflict` with `data.currentVersion`), `scratch.rename`, `scratch.delete` (to
  `scratches/.deleted/` for 30 days, at most 200). The three writes stop while writing is paused. New limits
  `maxScratches` (200), `maxScratchBytes` (1 MiB), `maxScratchNameChars` (100); new error `too-many-scratches`;
  `conflict.data` may carry `currentVersion`, `too-large` also `limits.maxScratchBytes`.
- New: `devtab scratch new [--no-open]|list|open <id>|path` (admin requests `scratch-new`, `scratch-list`,
  `scratch-open`): an empty scratch in plain text and the page started on it at `#/projects/scratches/<id>`, by the
  command line of `devtab browser open`. `devtab doctor` checks the folder (0700) and counts the scratches. Guide:
  `docs/guide/scratches.md`.
- New: the menu bar's **New Scratch** (GPUI implementation), from the menu and a second system-wide shortcut,
  ⌃⌥⌘N by default (`new-scratch` in `menubar.toml`), recorded in the Settings window like Open File's; the same
  chord for both works for Open File only, and the window and `devtab menubar status` say so.
- New: the scratches' folder can be changed (`[scratches] dir` in `config.toml`; the default stays `scratches/` in
  the state folder): `devtab scratch dir <folder>` and `devtab scratch dir --default` (admin request `scratch-dir`),
  and **Scratches folder** in the menu bar's Settings window (Choose…, Use the default). Only the person changes it;
  the page never chooses or sees it. Refused (exit code 3, error `invalid-folder`): a relative path or one with `..`,
  a missing parent, a symlink, a file, another user's folder, the root, the home folder or a folder holding it, a
  folder inside the state folder or an added project. Made 0700 when missing; an existing folder keeps its mode. The
  scratches, their records and the deleted ones move one file at a time (a rename, or across volumes a flushed copy
  renamed into place before the original goes); what cannot move stays and is named. A folder macOS guards from a
  program in the background (Desktop, Documents, Downloads, iCloud Drive, cloud storage, `/Volumes`) is accepted with
  a warning. `devtab scratch path` reads the setting (where it comes from on stderr); `devtab doctor` shows the folder,
  where it comes from and its warnings.
- Fixed: the relay no longer ends before the supervisor's last frame reached the page when the supervisor closes the
  connection while the relay still writes to it (a request above `maxRequestBytes`): the page gets `invalid-params`,
  then the port closes.
- Changed: open files keep the order of their openings: of files opened in the same millisecond, the earlier one is
  forgotten first when the list is full, and listed after the later one.
- Tests: none depends on the machine's speed any more. The time limits of git, hooks and the login shell are on the
  supervisor's clock; a debug build takes a test clock from a file (`DEVTAB_TEST_CLOCK`), which the probe's isolated
  companion and the end-to-end tests move instead of waiting; `devtab-probe`'s `limits` meets the rates at one
  instant of that clock.
- Changed: the menu bar's shortcuts are the keys a person holds — Control, Alt, Shift and the system key (⌘, Super,
  Win) — the same on every system; only `menubar.toml`'s words differ. On Linux and Windows the file says `Ctrl`,
  `Alt`, `Shift`, `Super`, and the defaults are Ctrl+Alt+Super+O and Ctrl+Alt+Super+N (the same three keys as macOS's
  ⌃⌥⌘O and ⌃⌥⌘N, which do not change); before, ⌃ and the command key were folded into Control there, so the defaults
  read back as other keys (Ctrl+Alt+O) and two tests failed on Linux. A value that names one key twice
  (`CmdOrCtrl` with `Ctrl` on Linux and Windows, with `Super` on macOS) is kept but not used, and the Settings window
  and `devtab menubar status` say why. Which shortcuts Chrome, GNOME, KDE Plasma, Windows and the page already use is
  named per system.
- The line ends of new files are a setting on every system (D60): `[server] line_separator` in `config.toml` —
  `lf` (the default, as the page sends text), `crlf`, `system` (CRLF on Windows only); new command
  `devtab server line-separator [--use lf|crlf|system]`, a line in `devtab doctor`; written into the server's settings
  when the companion starts it, so a change takes effect at the next start. Only new files (and an empty file the page
  writes into): a file that exists keeps its own line ends. The project is stronger, in this order: `.editorconfig`
  (`end_of_line`), `.gitattributes` (`eol`, `text=auto`, by path; git's `check-attr`), the project's
  `.openidea/settings.toml` (`editor.codeStyle.lineSeparator`), then the setting. `core.autocrlf` is not read.
- Changed: a project's `.openidea/settings.toml` may name `editor.codeStyle.lineSeparator` = `lf`, `crlf` or `system`
  (before, only the default was accepted); another value still keeps the project from being opened.
- Server commands: `doc_set_line_ending`, the line ends a save of a new or empty document writes.
- Changed: the workspace declares `rust-version` 1.100, the toolchain `rust-toolchain.toml` pins (D61; it was 1.96):
  the companion is a program and declares what it is built with.
- Fixed: `packaging/install-dev.sh`, `script/check` and `script/golden` no longer stop at "cargo: command not found" in
  a shell without rustup's folder on `PATH` (one started without the profile): they take cargo from `PATH`, else from
  `$CARGO_HOME/bin`, else from `~/.cargo/bin` (`script/lib.sh`), and without cargo say how to get it.
- Fixed: `packaging/install-dev.sh` and `packaging/install-dev.ps1` build with the toolchain `rust-toolchain.toml`
  pins wherever they are started from: rustup takes the toolchain from the current folder, not from
  `--manifest-path`, so they now run cargo from the repository's root (before, a run from elsewhere took the default
  toolchain, and an older one refused to build). `--dry-run` / `-DryRun` names cargo's version.
- Fixed: `packaging/install-dev.ps1` finds cargo outside `PATH` as `script/lib.sh` does: on `PATH`, else in
  `$env:CARGO_HOME\bin`, else in `%USERPROFILE%\.cargo\bin`, and without cargo says how to get it (exit code 2).
- Fixed: `packaging/install-dev.ps1` with `USERPROFILE` not set exits with code 2 as it says: `Write-Error` under
  `$ErrorActionPreference = 'Stop'` ended the script with code 1 before `exit 2`; the message goes to stderr directly.
- Fixed: the companion's log line when the server fails names the system's service manager (launchd,
  `systemd --user`, Task Scheduler), not launchd on every system.
- Changed: the menu bar's **New Scratch…** (D62; the item and the shortcut, ⌃⌥⌘N by default) opens a window to choose
  the scratch's language instead of making a plain-text scratch at once: a search field with the keyboard at once
  (by name, id, word of the name or file extension, without case; the Russian layout's same keys too), the languages
  of the page's editor with the five chosen last first (`[new-scratch] recent` in `menubar.toml`), ↑ ↓ and Enter, the
  mouse; Escape, losing the keyboard or the shortcut pressed again closes it and gives the keyboard back. On macOS a
  non-activating panel (GPUI, gpui-component) over the application in front, a full-screen one too, on the display
  under the pointer. Enter makes the scratch with `scratch-new` and its language and opens the page on it; the window
  closes on the answer, or says in itself what went wrong (the companion not running; made but the page not opened),
  as notifications may be off. The menu bar program writes every message it notifies, with its local time, to its
  log (`logs/devtab-menubar.stderr.log`).
- New: `devtab scratch new --language <id>` (admin request `scratch-new` takes `language`; without it, plain text as
  before; a string that is not a language id is refused with `invalid-params`, exit code 1) and
  `devtab scratch languages` (admin request `scratch-languages`, read-only): the languages a scratch can be made in.
- API (additive, D34, D62): `hello.languages`, optional — the languages of the page's editor (`id`, `label`,
  `extensions`), which the companion keeps (`scratch-languages.json` in the state folder, 0600) as the list of New
  Scratch… and `devtab scratch languages`; without it, the last list kept, or the companion's built-in one
  (`scratch::EXTENSIONS` with the page's names, now only the fallback). A list that breaks a rule is not kept and the
  connection goes on. New limits `maxScratchLanguages` (200), `maxScratchLanguageLabelChars` (64),
  `maxScratchLanguageExtensions` (16). A scratch's file extension on disk still comes from the built-in table.
- API (additive, D63): event `scratch.changed` (`project` null, to every connection) — `{id, deleted, version, name,
  language}`, the last three null when deleted — after every change of a scratch on disk: `scratch.write`,
  `scratch.rename`, `scratch.delete` (after the call's answer, to the page that made it too), `devtab scratch new` and
  the menu bar's New Scratch…, a change of folder, and a change made outside the page, which a thread of `devtabd` sees
  by watching the folder and its `.meta/` with the system's file events (`notify`; never a poll) and comparing a new
  listing with what it told last. The same state is never told twice. `welcome.events` (new) lists the events the
  companion sends: with `scratch.changed` there, the page need not ask `scratch.list` on a timer.
- API (additive, D63): `page.activity.opens`, optional — the kinds of openings beyond files the page claims; `scratch`
  makes it the target of a scratch made or opened from the terminal or the menu bar: `open.requested`, then
  `openFile.claim` answers the new variant `{kind: "scratch", scratch}` (the scratch as `scratch.list` gives it). A page
  that did not name `scratch` is never given one, not by `openFile.pending` either.
- Changed: `devtab scratch new`, `devtab scratch open` and the menu bar's New Scratch… show the scratch in the
  connected page that claims scratches (the latest focus) instead of starting the browser; the browser starts only
  without such a page, or when the page does not claim the opening in five seconds (it is taken back). The answer's
  new `claimed` says a page took it; `opened` is true when a page claimed it or the browser was started.
- **The menu bar program on Linux and Windows**: the same GPUI program `devtab-menubar`, its icon in the desktop's tray
  on Linux (a StatusNotifierItem over D-Bus — KDE Plasma, GNOME with the AppIndicator extension; plain GNOME shows
  none, which `devtab menubar status` says) and in the notification area on Windows, with the same menu, Settings
  window and shortcuts (Ctrl+Alt+Super+O and +N on X11; Ctrl+Alt+Win+O and +N on Windows; on Wayland the Settings
  window says they are not registered, and why). Lit and grey colour icons drawn from `companion-tray.svg` and
  `companion-tray-offline.svg`; the desktop's notifications and Windows toasts (as "DevTab.Dev"); the desktop's window
  to choose a file (xdg-desktop-portal, `IFileOpenDialog`); its own About window; the logs folder in the file manager
  or Explorer; the window of New Scratch… (a tool window above the others on Windows, a normal window the window
  manager places on Linux). `devtab menubar on|off|status` and `devtab init`'s second step work there: a `systemd --user` unit
  `dev.devtab.menubar.service` with the graphical session on Linux (`packaging/systemd/`), a task
  `\DevTab.Dev\dev.devtab.menubar` of the Task Scheduler at sign-in on Windows (`packaging/taskscheduler/`); on
  Windows `off` also removes `HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar`, the name of its toasts.
  `packaging/install-dev.sh` builds and installs it on Linux (`--no-menubar` leaves it out); its build needs the
  desktop's development packages there (`docs/linux.md`).
- **Checking for new commits and pulling** (the page's commit flow, steps 2 and 3). API (additive, announced in
  `welcome.methods`): `git.fetch` — "Check for new commits" only when the page asks, only to a remote the person
  allowed pushes to (the same `devtab push-allow`, the fetch address on the push address's host), with the person's
  credentials and no hook of the project; answers `ahead`, `behind`, how many commits came (`received`) and
  `lastFetchMs` — and `git.pull` — only a fast-forward to the upstream as of the last fetch, without the network,
  guarded (no hook, no filter), a "before" copy of each file it writes, refused with the reason and the pull for a
  terminal when the branch diverged or a file on disk would be overwritten. New error codes `fetch-unavailable`,
  `fetch-failed`, `pull-unavailable`; new limits `minFetchIntervalMs` (10 s), `fetchTimeoutMs` (2 minutes);
  `project.changed` with no data after either. New fields: `project.state.lastFetchMs` (when `FETCH_HEAD` was last
  written), `git.status.head` (the last commit, with `mine`, in a writable project), `git.status.files[].secret`
  (by the policy of `tree.list`), `git.outgoing.commits[].mine`. A push and a fetch are now the only times the
  companion uses the network ([docs/guide/fetch-pull.md](docs/guide/fetch-pull.md)).
- Changed (macOS, D68): **the browsers' profile folders are not listed or read any more.** Since macOS 27 another
  program may neither list nor read a protected browser's data folder (Chrome, Edge, Brave and others, by Apple's
  list), so `devtab browser detect` and `devtab doctor` said "no profile folders" and no browser was started. Now the
  companion looks up `Default` and `Profile 1` to `Profile 100` by name only (`lstat`), with the two folders that say
  whether the extension is there, in every browser alike; it no longer reads `Local State` (no labels) nor the
  extension's settings folder (no install number) on macOS. Linux and Windows are unchanged.
- New: the profile a page claimed an opening in after the companion started the browser there is remembered
  (`browser.json`, `started`) and started first next time while it holds the extension (`how` `started`); the order
  is the setting, that profile, the one profile with the extension, else — on macOS — the browser started without
  `--profile-directory`, which opens the profile it used last (`how` `last-used`; the address is then the only
  argument; with no profile found in two browsers, none is started and the person is told to set one).
- Changed: `devtab doctor` and `devtab browser detect` tell a data folder macOS keeps closed (a new `browser data`
  line; `closed` and `byName` in `browser-detect`) from one with no profile, and say in one line how to choose one
  (`devtab browser set --profile`, the folder from Profile Path on `chrome://version`). `browser-detect`'s
  `chosen.folder` may be null (`last-used`), with the reason in the new `note`.
- Changed (macOS, D68): a browser that is not running is started through Launch Services (`open -a <bundle> --args
  …`) instead of directly, so that macOS charges the privacy questions of its session (camera, microphone, Downloads)
  to the browser and not to `devtabd`; a running browser still gets the command line directly. A debug build starts
  the executable directly unless `DEVTAB_OPENER` names a stand-in for `open`.
- **Windows: `devtabd` shows no console window.** It is a program of the Windows subsystem now: the Task Scheduler's
  task no longer leaves an empty console window on the desktop, whose closing stopped the companion. From a terminal
  `devtabd --foreground` writes to the terminal (the shell does not wait for it: `start /wait`, `Start-Process -Wait
  -NoNewWindow`); started by the task, its stderr goes to `logs\devtabd.stderr.log`. Every program it starts gets no
  console window either (git, the hooks, `devtab-git` through the server), nor does `schtasks` started by the relay or
  by the helper of "Open With".
- **Windows: the companion comes back when it ends unasked.** The Task Scheduler's `RestartOnFailure` only retries a
  start that failed, so the task `\DevTab.Dev\dev.devtab.companion` also starts every minute (dropped while
  `devtabd` runs): killed, crashed or ended by a failed server, it is back within a minute, as launchd's `KeepAlive`
  and systemd's `Restart=on-failure` bring it back. `devtab stop` and the tray's Quit still hold until `devtab start`,
  the relay or the next sign-in (the supervisor writes `run\stopped`).
- Fixed (Windows): `devtab integrate status` and `devtab doctor` called the companion's own `devtab://` registration
  "another application": Windows names a scheme's handlers by command lines, which are now compared by the helper they
  start (case and separators aside), not with the identifier macOS uses.
- Fixed (Linux): `devtab integrate status` and `devtab doctor` called the companion's own `devtab://` registration
  "another application" too: `xdg-mime` names the scheme's default by its desktop file id
  (`dev.devtab.link-devtab.desktop`, the entry inside the folder `on url` placed), which is now what is compared.
- Fixed (Windows): removing leaves no empty keys or folder behind: `devtab integrate off` removes
  `HKCU\Software\Classes\Applications` when its registration created it and it is left empty, `devtab install-host
  --remove` a browser's `NativeMessagingHosts` likewise (recorded in `host.toml` as `registry_created`), and
  `packaging\uninstall-dev.ps1` takes the tray off (`devtab menubar off`) and deletes the Task Scheduler's folder
  `\DevTab.Dev` once no task is left in it. Nothing that holds anything, or that was there before, is deleted.
- Fixed (Windows): `devtab menubar off` deleted the task but left the program running, its icon in the notification
  area (and `devtab-menubar.exe` in use, so the uninstall could not delete it): the task's program is ended first.
  It also removes `HKCU\Software\Classes\AppUserModelId` when the program made it for its notifications' name (no
  program had one there when `devtab menubar on` ran) and it is left empty.
- **Windows: `devtab init` brings an older install's tasks up to date.** It registers the companion's task again
  when the Task Scheduler's copy is another build's (`devtab menubar on`, a step of `init`, does the same for the
  tray's), and leaves it alone when it is this build's; the two are compared by what they set, not by their text. A
  running `devtabd` keeps running through it, and one stopped before the update (`devtab stop`) is started at once, as
  the help of `init` says, not at the task's next minute. It also copies again each helper of `devtab integrate` that
  is on and is not the build next to `devtabd` (compared file by file), and registers it again; it never places one
  that is off (admin request `integrate-refresh`).
- **Windows: the tray icon comes back when its program ends unasked**, as the companion does: its task
  `\DevTab.Dev\dev.devtab.menubar` also starts every minute (dropped while the program runs). Its Quit still holds
  until the next sign-in, `devtab menubar on` or `devtab start`: the program writes `run\menubar-stopped`, and a start
  by the task (`devtab-menubar --from-task`) in that sign-in ends at once, before it draws anything. A program started
  by hand holds `run\menubar.lock`, and the task's start beside it ends at once too.
- Fixed (Windows): `devtab menubar off` (and `devtab menubar on`, which starts the program again) ended the tray's
  task, which left its icon in the notification area until the pointer passed over it. The program is now asked to
  quit first (`devtab-menubar --quit`, through a window of its own, without the companion) and takes its icon away;
  the task is ended only when it has not quit within 5 seconds.
- Windows: `packaging\install-dev.ps1` builds and installs the tray program `devtab-menubar.exe` (`-NoMenubar` leaves
  it out, as `install-dev.sh --no-menubar` does); a tray program that runs is asked to quit before its file is
  replaced. `packaging\uninstall-dev.ps1` also asks a tray program started by hand to quit, and ends each task before
  it deletes it.
- Fixed (Windows): `devtab integrate on` run again (and the copy `init` makes) forgot the keys the first
  registration created, so `off` left them behind: the note `devtab-registry.txt` is carried into the new copy, and a
  registration adds to it.
- Fixed (Linux): `devtab init` left a companion that was stopped (`devtab stop`, the tray's Quit) stopped when its
  `systemd --user` unit was enabled already, said that it did not answer, and the companion ran again only at the
  next login. It is started now (`systemctl --user start`), as the help of `init` says and as on Windows and macOS.
- Linux: `devtab init` copies again each helper of `devtab integrate` that is on and is not the build next to
  `devtabd`, and registers it again (`update-desktop-database`), as on Windows and macOS; it never places one that is
  off. The placed desktop entry names the helper's place, so the build's entry is compared as placing writes it.
- Fixed (Linux): after an install over a running companion (`packaging/install-dev.sh` replaces `devtabd` under the
  running program), the companion found no assembled helpers next to itself until it was started again: `devtab
  integrate status` said "none next to devtabd", `devtab integrate on` had nothing to copy and `devtab init` copied no
  helper again. The system names such a program `<path> (deleted)`; the companion now looks in that path's folder.
- Windows: `devtab-open.exe` is linked reproducibly (`/Brepro`): the linker wrote the time of the link into the
  program, so every build of it was another file, and `devtab init` copied the placed helpers again after any build,
  even when their code had not changed.
- Windows: `devtab menubar on` registers no task for a tray program of an older build, which knows neither
  `--from-task` (how its task starts it) nor `--quit`: such a program ended at each of the task's starts, its usage in
  its log once a minute, and no icon came. The command asks the program first (`--from-task --quit --help`), says what
  to do and fails.
- Windows: `packaging\install-dev.ps1` stops a companion that runs before it replaces its programs and starts it
  again after, as an installer does with its service: `devtab stop` was needed first, else the copy failed. It stops
  it with the new build's `devtab`, so an install without `devtab.exe` is stopped too; a companion stopped before
  (`run\stopped`) stays stopped.
- Windows: `packaging\install-dev.ps1 -NoMenubar` over an install with the tray program takes that program away:
  `devtab menubar off` (its task, its icon, its notifications' name in the registry), then `devtab-menubar.exe`. It
  stayed in `bin\` with its task, and `devtab init` went on to start it.
- `devtab init` without the menu bar program (an install with `--no-menubar`) says at step 2, after why the menu bar
  is not on, how to leave the step out: `devtab init --no-menubar`.
- Fixed (Linux, X11): pressing the shortcut of New Scratch… again closed its window and opened it at once again: the
  program's own grab of the key told the window it lost the keyboard. The window now asks the X server where the
  keyboard is and stays open through a key grab; the press closes it, as on macOS and Windows.
- **macOS: `devtab init` starts a stopped companion and brings the placed helpers up to date.** With the launchd
  agent loaded and the companion stopped (`devtab stop`, before an update), `init` said it did not answer yet; it now
  starts it (`launchctl kickstart`), as its help says ("starts devtabd now"), and says "already loaded in launchd:
  started". Once it answers, each helper of `devtab integrate` that is on and is not the build next to `devtabd`
  (`DevTab.Dev Open.app`, `DevTab.Dev Link.app`, compared file by file) is copied again and registered again with
  Launch Services, as on Windows; one that is this build's is left alone, one that is off is never placed.
- **macOS: an update needs no `devtab stop`.** `devtab init` starts again a companion that runs another build than
  the installed `devtabd` (it went on running the old one until `devtab stop`): the build is the program's Mach-O
  UUID, which the linker derives from its content (every build's version is 0.1.0); the supervisor tells its own in
  `status` (`build`; `devtab status --verbose` shows it). That companion is stopped as `devtab stop` stops it and
  started by launchd; the same build is left alone, and so is a companion started from a terminal.
  `packaging/install-dev.sh` starts a companion that runs again once it replaced the programs (`devtab stop`, `devtab
  start`), as `install-dev.ps1` does on Windows; one stopped before stays stopped.
- Linux: `packaging/install-dev.sh` starts a companion that runs again once it replaced the programs (`devtab stop`,
  `devtab start`), as on macOS: the companion went on running the old build (its replaced file) until it was started
  again. One stopped before (`devtab stop`, the tray's Quit) stays stopped; the companion is found by its process, so
  an install without `devtab` is started again too. A tray program that runs is started again as well (`devtab
  menubar on`): `devtab start` starts only one that does not run.
- Fixed (Linux): `devtab init` and `devtab menubar on` wrote an enabled unit again without `systemctl --user
  daemon-reload`: systemd went on with the definition it had read (a new build's unit took effect only at the next
  login) and said at every later `systemctl` of that unit that its file changed on disk (`NeedDaemonReload=yes`).
  systemd now reads a unit again once they wrote it while it is enabled.
- **Linux: an update needs no `devtab stop` either.** `devtab init` starts again a companion that runs a program an
  install replaced (its process's `/proc/<pid>/exe` names the old file, ` (deleted)`): stopped as `devtab stop` stops
  it and its unit started (`restart` when it does not stop). A companion whose program is in place is left alone, and
  so is one started from a terminal; one that was stopped is started, as before. `packaging/install-dev.sh` now says
  `devtab init starts it again` on Linux too when the companion did not stop.
- Linux: `packaging/install-dev.sh --no-menubar` over an install with the tray program takes that program away, as
  `install-dev.ps1 -NoMenubar` does on Windows: `devtab menubar off` of the new `devtab` (the unit: the program ends
  and does not start at login), the process of `bin/devtab-menubar` ended when it was started by hand, then the file.
  The old tray went on running, and started at every login, from a program the install no longer updated.
- macOS: `packaging/install-dev.sh --no-menubar` over an install with the menu bar program takes it away too:
  `devtab menubar off` of the new `devtab` (the launchd agent `dev.devtab.menubar`: the program ends and does not
  start at login), its process ended when it was started by hand, then `DevTab.Dev Companion.app`. The install made
  `bin/helpers.noindex` again without the bundle and left the agent, which went on starting a program that was gone;
  an install over such a leftover agent takes it away as well.
- macOS: `packaging/install-dev.sh --no-menubar` works in a tree where the menu bar program was never built:
  `xtask assemble-apps --no-menubar` leaves its bundle out (it stopped with "devtab-menubar is not built").
- Fixed (Linux): a companion started from a terminal that was closed afterwards (`nohup`) counted as started by
  `systemd --user` — the person's user manager takes in a terminal's orphans, and its name was the sign — so `devtab
  status` said so and `devtab init` would stop it and start the unit after an install. The supervisor now says the
  service manager started it only when it runs in the cgroup of the companion's unit (`/proc/self/cgroup`).
- macOS: the helpers' bundles `DevTab.Dev Open.app` and `DevTab.Dev Link.app` are signed whole (ad hoc), as
  `DevTab.Dev Companion.app` was: only the executable was signed, by the linker, and `codesign --verify --strict`
  refused the bundles ("code has no resources but signature indicates they must be present").
- **Completion by the project's names and paths** (the editor's level 2). API (additive, announced in
  `welcome.methods`), in any project, read-only ones too: `completion.names` — names that continue the word being
  typed, from the server's index of the project (`find_symbols`, parsed out of the files; nothing of the project
  runs), one item per name with its kind, container and file, the edited file's own declarations and secret files
  left out, `complete` false while the index is still built or when the answer was cut — and `completion.paths` —
  the files and folders that continue a path typed in a file, from the folder of that file (and the root), only inside
  the project: never `.git`, a secret, a symlink out, a dot name unless the typed part starts with a dot. The
  server's own `path_completions` is not used: it looks outside the project and lists secrets. New server commands in
  the enum: `find_symbols`, `index_status`. New limits: `completionsPerSecond` (20, apart from `readsPerSecond`),
  `maxCompletionItems` (100), `maxCompletionPrefixChars` (64). A successful completion leaves no line in the journal
  (a refusal does): the editor asks while the person types.
- **Navigation by name** (D64: "go to the declaration" from the server's index; nothing of the project runs). API
  (additive, announced in `welcome.methods` and `welcome.events`), in any project, read-only ones too, from the budget
  of the reads: `symbols.find` — every declaration of a name (exact by default, `exact: false` for the fuzzy search,
  `kinds` to keep some kinds) with its kind, container, file and the range of its name, and whether the index is
  still being built; `symbols.outline` — the declarations of one file as a tree from its syntax (no language server:
  the server stays restricted), the file read and refused as `file.read` reads it, nothing for a secret file;
  `symbols.status` — whether the index is being built, its files and declarations; the event `symbols.changed` with
  the same data, from the server's `indexState`, so the page does not ask again on a timer. Never a declaration
  outside the root, under `.git` or in a file with a secret's name. New server command in the enum: `doc_outline`.
  New limits: `maxSymbolItems` (200), `maxSymbolNameChars` (256), `maxOutlineItems` (5000). The contract vectors run
  with `readsPerSecond` out of the way, as the writes already did.
- **The server's index goes with the project.** `devtab remove` and `project.remove` delete the server's index of the
  project (`server-home/data/index/<key>/index.redb`, 0.06–4 MB a project) once the server closed it; until now it
  stayed on disk for good. `devtab history purge` deletes it too (the server builds it anew when it opens the project
  again), also a removed project's left over from an earlier version. Only that folder is removed: its name is
  computed from the project's root as the pinned server computes it, and it and `data/index/` must be folders, not
  symlinks. The project is removed even when its index cannot be deleted (a warning in the debug log). The answer of
  `history-purge` adds `serverIndex` (whether there was one to delete), and its journal line too.
- **The git history on the page** (D71). API (additive, announced in `welcome.methods`), in any project, read-only
  ones too, from the budget of the reads, also while writing is paused: `git.refs` — the branches and tags with their
  commits, the current branch and the branch to compare a branch with (`main`); `git.log` — the commits of the
  project, a folder or a file (following a file's renames), from one commit or from HEAD and every branch, by text and
  by author, page by page (`next`); `git.show` — one commit with its whole message and the files it changed against its
  first parent, with lines added and removed; `git.changes` — the files that differ between two revisions, a revision
  and the disk (`now`), or what a branch did since it parted from another (`mergeBase`); `git.diff` — both texts of one
  file between two revisions and their hunks, as `diff.sides`; `git.fileAt` — a file in a commit; `git.blame` — who
  wrote each line, now (the page's unsaved text too) or in a commit; `git.blockHistory` — the commits that changed a
  block of lines (`cancel` stops it, as it stops `git.log`). Every read goes through the server's restricted git; the
  companion runs no git of its own. A revision from the page is `HEAD` or a commit's id, never a name or an option;
  `mine` marks the person's commits. Files outside the project (a project inside a larger repository) are counted,
  never named; secrets are read and marked. New server commands in the enum, all reads: `vcs_roots`,
  `vcs_commit_files`, `vcs_diff_revisions`, `vcs_diff_with_worktree`, `vcs_diff_numstat`, `vcs_merge_base`,
  `vcs_branches`, `vcs_log_refs`, `vcs_blame`, `vcs_block_history`; `vcs_log` takes the whole query. New limits:
  `maxLogPage` (200), `maxGitFiles` (3000), `maxGitRefs` (2000), `maxBlameLines` (100 000), `maxBlockRevisions`
  (200). The test of a hostile repository configuration reads through every new method.
- **The git graph** (API, additive, announced in `welcome.methods`; in any project, from the budget of the reads, also
  while writing is paused): `git.graph.open` — a snapshot of the history's structure (HEAD, every branch and tag, by
  date or grouped by merge, maybe filtered by text, author or path) kept in memory, or the same one again while its
  refs are the same (`cancel` stops it); `git.graph.rows` — a window of rows with 30 rows around it, or a list of rows,
  each with its lane, colour key, edges, long edges' children and refs; `git.graph.find` — a commit's row;
  `git.graph.containing` — the branches that hold a row; `git.graph.compare` — two rows against each other and their
  best common ancestor. New error `stale-snapshot` (`reason`: `unknown`, `changed`, `changing`). New limits:
  `graphLongEdgeRows` (30), `maxGraphRows` (250 000), `maxGraphWindow` (200), `maxGraphSnapshots` (3),
  `maxGraphRowRefs` (50), `maxGraphCompareRows` (1000), `maxGraphContaining` (100), `maxGraphListRuns` (16). No new
  server command.
- **Branches** (D73, the page's menu of branches). API (additive, announced in `welcome.methods`): `git.checkout` —
  switches to a local branch, or to a remote's branch through a local branch that tracks it (made when there is none);
  `git.createBranch` — a branch at HEAD or at a commit, tracking nothing, checked out at once when asked;
  `git.renameBranch`; `git.deleteBranch` — only a branch not checked out, one with commits the current branch lacks
  only with `unmerged`, answering its commit so that it can be made again. All with the guarded git: no hook
  (`post-checkout`, `reference-transaction`), no filter, no submodule, nothing to a remote; a switch changes nothing
  when a file it would write is changed, new, ignored or deleted on disk (never a stash), and keeps a "before" copy
  ("Before checkout") of every file it writes. Every name from the page follows git's rules for a branch's name. New
  error code `branch-unavailable` (with `reason` and the same for a terminal); new limit `maxBranchCounts` (50).
  `git.refs` now gives each local branch its upstream (the server in its restricted mode never saw it, so it was
  always null), `ahead` and `behind`, each branch its commit time (`timeMs`), and `recent` — the branches switched to
  lately, from HEAD's reflog ([docs/guide/branches.md](docs/guide/branches.md)).
- Fixed: `git.pull` in a project inside a larger repository (the project a folder of the repository) took the
  repository's paths as the project's: the check of local changes looked at other files (and named a file outside the
  project, or let an ignored file of the project be overwritten), and the "before" copies were "nothing was there"
  under the repository's paths instead of the files' contents. git now runs at the top of the working tree, the
  paths are turned into the project's as the git history turns them, and `pull-unavailable` with `local-changes` adds
  `outside`: how many such files are outside the project, never named. Only the project's files get a copy.
- Fixed: `git.fetch` and `project.state` in a project inside a larger repository (the project a folder of the
  repository) opened the repository at the project's root and did not look above it: the fetch went, but answered
  no upstream, nothing behind or ahead and no time of the last fetch, and `project.state` said the same and listed
  no hooks — the page did not see that the branch was behind and offered no Pull. The supervisor now finds the
  repository as git does, from the project's root up to the first folder holding `.git`, for the upstream, the
  counts, `lastFetchMs`, `hooks`, `hooksPath`, the folder of `core.hooksPath` the write rules mark, and the facts a
  confirmation shows. A relative `core.hooksPath` is taken from the top of the working tree, as git takes it, also
  for the hooks the commit's answer names and for a failed push's `pre-push`. The hooks and `core.hooksPath` of a
  project that is a linked worktree are now read from its main repository's git folder.
- Changed: `git.checkout`, `git.createBranch` with `checkout` and `git.pull` keep no "before" copies ("Before
  checkout", "Before pull"). They go only when every file they write or delete is HEAD's version on disk and in the
  index, which git keeps in the commit they leave; copying each of them added nothing and made a switch of 2456 files
  take 41 s. Their checks also run git fewer times: the filter attributes in one run each (paths on standard input),
  the paths of `status` in batches of up to 16 000 bytes instead of 200 paths. The switch of 2456 files now takes
  about 1.3 s.
- Changed: `tree.list` marks a folder that holds nothing but ignored files (two levels down) as `ignored`, as `git
  status --ignored` shows it: after a switch to a branch without a package, its folder stays on disk with only its
  `node_modules` and looked like part of the branch. The listing itself was already the new branch's at once: the
  server reads the disk for every `tree.list`, it keeps no tree of its own to bring up to date.
- **Smart and Force Checkout** (D78). API (additive): `git.checkout` takes `mode` — `smart` or `force` — after a
  refusal with `local-changes`: the files in the way get a "before" copy each (`Before checkout`), then a stash of
  exactly those files by the guarded git, the switch, and the stash put back (`smart`) or dropped (`force`). What
  `smart` cannot put back (a conflict, a new file the branch has too) stays in the stash, and the answer names the
  files and gives `git status` for a terminal; `force` keeps the stash when a copy could not hold a file's content.
  A secret, a filter or too many files are refused as without a mode. The answer's new `changes` says what happened.
  Points of the local history get `group` (D77): the copies of one switch are one group, "Before switching init →
  main", with one time.
- **The terminal's position** (D79): one setting, `off` (the default), `watch` or `allow`, kept in `terminal.json`.
  New command `devtab terminal [status|allow|watch|off|end <id>|end --page]`; the menu bar's items "Allow the
  Terminal", "Terminal: Watch Only", "Turn the Terminal Off", "End Page Sessions" and its line "Terminal: …", which
  `devtab status` prints too. Allowing it needs a caller the system says is not sandboxed (`terminal-unsafe-peer`);
  turning it down always works. Each change is a journal line `terminal-set` with the position before and after and
  who asked.
- **The terminal in the page** (D79, D81). API (additive, announced in `welcome`): methods `terminal.state`,
  `terminal.setPosition`, `terminal.open`, `terminal.attach` (streams), `terminal.ack`, `terminal.input`,
  `terminal.resize`, `terminal.end`; event `terminal.changed`; limits `maxTerminalSessions`, `terminalRingBytes`,
  `terminalFrameBytes`, `terminalCreditBytes`, `maxTerminalInputBytes`, `maxTerminalColumns`, `maxTerminalRows`,
  `maxTerminalViewers`, `terminalCallsPerSecond`; errors `terminal-not-allowed`, `terminal-unsafe-peer`,
  `session-gone`, `session-read-only`, `too-many-sessions`, `pty-failed`. The sessions are the companion's own (the
  person's shell in a pseudo-terminal of `devtabd`); what a call may do is the position and a caller the system says
  is not sandboxed, checked before any handler. `devtab terminal status`, `devtab status` and the menu bar count the
  sessions; `devtab terminal end` ends them; turning the terminal off ends the page's sessions.
- **`devtab run`** (D79, watch only): `devtab run [--title <title>] -- <program> [args…]` runs the program in the
  person's own terminal, in a pseudo terminal of `devtab`'s, and while the terminal is set to `watch` or `allow` sends
  the companion a copy of its output, which the page shows as the person's session (`person`) and never types into.
  New `admin.sock` request `terminal-mirror` (its connection stays open for the copy; journal lines `terminal-mirror`
  and `terminal-exit`). The copy waits in a queue of 1 MiB and is left out, never waited for, when it cannot keep up;
  with the terminal off or no companion the program runs all the same, with one line on stderr.
- Fixed (Windows): the terminal's sessions. A session's pseudo console (ConPTY) closes when the session is ended and
  once its shell exited, which ends every program in it — before, an ended session's pseudo console stayed open with
  its reading thread, and an end terminated the shell alone, not what it had started. Windows closes them too when the
  companion's process ends without stopping. A session is busy when its shell runs another program (a child process
  that still runs); its title stays the shell's name. The guide says what differs on Linux and Windows
  ([guide/terminal.md](docs/guide/terminal.md#on-linux-and-windows)).
- The terminal's sessions answer a program's request for the cursor's position (`CSI 6 n`) themselves while no page
  that can type shows them, as tmux does, and take it out of the output, so that a page that comes later does not
  answer it again: Windows's pseudo console asks first and showed nothing of a session no page had attached to yet.
  An exit code comes whole: on Windows a code above 2147483647 (`0xC000013A` is 3221225786) was no code at all
  (`terminal.state`, the end of `terminal.attach`, `devtab terminal status`, the journal).
- `devtab run`: input that is not a terminal (a pipe, a file) ends for the program too, with no byte it did not have: on
  macOS and Linux its terminal does not echo that input, and the terminal's end-of-input character follows the last byte
  (twice after a line not ended); on Windows each line ends with Enter, whether the pipe's lines end in `\n` or `\r\n`,
  and Ctrl+Z and Enter on a line of their own follow. `printf 'x' | devtab run -- cat` prints `x` and ends. Without a
  terminal on both its input and its output, `devtab run` answers a program's request for the cursor's position itself
  and takes it out of the output: on Windows a `devtab run` without a console started nothing. The exit code is whole
  on Windows, above 2147483647 too: the page gets it, and `devtab run` itself ends with it, as `%ERRORLEVEL%` and
  `$LASTEXITCODE` show a program's code (on macOS and Linux a code is a byte, and a signal 128 and its number).
- **Links in the terminal's output.** API (additive, announced in `welcome`): methods `terminal.resolvePath` (whether a
  path the page read in a session's output is there, a file or a folder, the line and column, the added project and
  the path inside it; never an absolute path), `terminal.openPath` (`editor`: a project's file, or another file
  read-only with `via: terminal-page`, as a token for the page that asked; `reveal`: the system's file manager;
  `system`: the system's default program for the file's type) and `terminal.openAddress` (an `http` or `https`
  address in the system's default browser; at `watch` too, as a click on a link in other terminals, scope
  `terminal-watch`), the others at `allow` only; limits `maxTerminalPathChars` (1024),
  `terminalResolvesPerSecond` (20), `maxTerminalAddressChars` (2048); errors `reveal-unavailable`,
  `browser-unavailable`, `open-unavailable`; `openFile.list.via` adds `terminal-page`. A secret place or a file that
  runs by itself is not opened (`not-found`); openings count against `opensPerTenSeconds` apart from the person's and
  the links'. The programs started: `open` (macOS), `xdg-open` (Linux), `explorer.exe` and `ShellExecuteW` (Windows) —
  one argument, never a shell; `open` and `xdg-open` are waited for (`xdg-open` up to ten seconds), and `xdg-open`'s
  exit 3 is `no-association`, as `SE_ERR_NOASSOC` is on Windows.
- **Images in the terminal's output.** API (additive, announced in `welcome`): `terminal.resolvePath` marks a file whose
  first bytes are a PNG, JPEG, GIF, WebP, AVIF, BMP or ICO image `image: true`; `editor` in `terminal.openPath` opens
  it as `{opened: image, image: "i_…"}` for the extension that clicked (the companion keeps the last 64 until it
  restarts; the same file keeps its id); method `terminal.readImage` (at `allow`) gives its last name, type, size, time,
  project and bytes in base64, read again at every call, split into `chunk` frames; limit `maxTerminalImageBytes`
  (5 MiB, `too-large` above it); error `unsupported-image` (`format`: `heic`, `tiff`, or `other` for a file no longer
  an image). The type is told by the first bytes only, never the name; an SVG opens as text. Outside the projects the
  rules of an editor opening hold (a secret place or a file that runs by itself is `not-found`), judged again at every
  read.
- **Sessions without a view**: a shell the page opened is kept while no page shows it and ends by itself after a time
  counted from its last view — 24 hours by default; `devtab terminal lost-after <15m|1h|8h|24h|1w|never>`, the menu
  bar's submenu "End Sessions Without a View After" and the page's `terminal.setLostAfter` set it (kept in
  `terminal-lost.json`). It ends whether or not a program runs in it, only once the companion was also awake five
  minutes since the last view left; the person's sessions never end so. `devtab terminal end --without-view` and the
  menu bar's "End Sessions Without a View" end them at once; `devtab terminal status` shows the setting and, per
  session, since when it has no view and when it ends; `devtab status` and the menu bar count them. API (additive):
  `terminal.lease` (the background part names the attachments its pages hold; one left out is detached),
  `terminal.setLostAfter`; `terminal.state.lostAfterMs`, `withoutViewSinceMs` and `endsAtMs` of each session;
  `terminal.changed` also when a session's views go to none or from none and when the setting changes;
  `too-many-sessions.data.withoutView`. `admin.sock`: `terminal-lost-after`, `terminal-end` with `without_view`.
  Journal lines `terminal-lost-after`, `terminal-lost-ended`.
- **A program waits for you, a command finished.** API (additive, announced in `welcome`): method `terminal.notify`
  (scope `terminal-watch`; the program's own words, `text`, only in `allow`) and event `terminal.reveal`; limits
  `maxTerminalNoticeTitleChars` (64), `maxTerminalNoticeBodyChars` (240), `terminalNoticesPerMinute` (6);
  `terminal.open` takes `shellMarks` and answers `marks` (`on`, `off`, `unsupported`). The menu bar program shows the
  notification and a click on it lets the browser come to the front and tells the page that asked (admin request
  `terminal-reveal`, also `devtab terminal reveal <id>`). The companion's own scripts in `shell/` of the state folder
  mark the prompts and commands of zsh, bash, fish and PowerShell (OSC 133) without changing the person's files; new
  command `devtab shell-integration <bash|zsh|fish|pwsh>` prints the marks for the person's own start file.
- Changed: the git commands the page and `devtab` give for a terminal (pull, fetch, push, branches, `git status`
  after Smart Checkout) are `git -C <folder> …` instead of `cd <folder> && git …`, the same in bash, zsh, cmd and
  PowerShell. Fixed (Windows): they quoted the folder with single quotes and changed the folder with `cd … &&`, which
  cmd and Windows PowerShell 5.1 do not take; on Windows every command names the whole path, in double quotes, and
  `devtab` commands go to the folder with `pushd` instead of `cd`. A name the shells of Windows cannot take in double
  quotes (one with `"`) gives no command (`command` is null).
- Fixed (macOS): the marks of the shell's prompts and commands in macOS's own bash (`/bin/bash`, Apple's 3.2), which
  reads no `ENV` in an interactive shell, not even in POSIX mode: it read the person's profile, left POSIX mode on and
  marked nothing. It is now started with `--rcfile` naming the companion's script, which reads the login files
  itself; that bash is then not a login shell (`logout`, `~/.bash_logout`). Other bash is started as before.
