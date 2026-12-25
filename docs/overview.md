# The companion in detail

What the companion is made of, what the browser can and cannot ask of it, how it is installed and built, the server
it runs and its licence in full. The short version: [README.md](../README.md); for people, the site's
[companion pages](https://devtab.dev/docs/companion/).

## Status

The companion of [DevTab.Dev](https://devtab.dev): a program on the developer's Mac that lets the extension's
**Projects** page look at local git repositories — the file tree, files, search, status, diffs and local history —
and edit files in the ones you made writable.

**Status:** reading, classes and trusted folders, writing files, committing, and local history. Projects are
read-only ("view") or writable ("mine"); in a writable project the page can save, create and rename files, through
the companion's write policy and with a copy of each file kept before it is written, put earlier versions back, and
commit what you checked, roll files back and undo the last commit — with your own git, whose commit runs the
repository's hooks as in your terminal. The companion watches each project's files itself and keeps its own local
history (every change it sees, what changed while it was stopped, what a restore overwrites). Nothing is run from a read-only project. From a
writable project the page can push the current branch to its remote with your git and credentials — the first push to
each remote only after you allowed it (`devtab push-allow`), check for new commits there and fast-forward to them,
and switch, make, rename and delete local branches; pushing and that check are the only times the companion uses the
network for a project. Besides them, a companion installed from a release checks once a day for a newer version of
itself, signed by its own key, and installs it when nothing is busy ([docs/guide/updates.md](guide/updates.md)).

## What it is

Five programs, all installed for one user:

- **`devtabd`, the supervisor.** The only process that decides what is allowed. It keeps the list of projects you
  added with their classes, the folders you trust and the environment captured from your login shell, runs the
  pinned OpenIDEA server inside itself — always in its restricted mode, trusting nothing — and answers the browser
  through a small API of its own, never by passing commands or paths through. Before every write it keeps a copy of
  the file and one after it; it watches every added project's files itself and keeps each change it sees, the
  uncommitted files when a project is added, what changed while the companion was not running — the server's local
  history is shown only for what it kept before (`crates/devtab-watch`, `snapshots/`).
- **`devtab-host`, the relay.** The browser starts it for the extension (Native Messaging). It checks the extension's
  origin, or its id in Firefox, and forwards frames to the supervisor; it has no policy of its own. If the supervisor is
  not running, it asks launchd to start it — it never starts it itself.
- **`devtab`, the command line.** One-time setup (`devtab init`), adding projects read-only or writable
  (`devtab add [--write]`, `devtab read-only`, `devtab remove`), which browser profile shows what (`devtab profile
  list|rename|use|clear`, `--profile`), trusted folders (`devtab trust`, `devtab untrust`),
  the environment for git hooks (`devtab env capture|show|path-add|keep`), local history
  (`devtab history purge|exclude|include`), opening one file outside the projects on the page (`devtab open`,
  `devtab files list|forget|policy`), the browser it starts when no page is open (`devtab browser
  detect|set|show|open`, `devtab integrate --when-closed`), the menu bar's icon (`devtab menubar on|off|status`), the
  companion's own updates (`devtab update`, `devtab update --check|status|mode|channel|source`), Finder's Open With
  and links `devtab://` (`devtab integrate on|off|status open-with|url`), status, diagnosis (`devtab doctor`, `devtab doctor --commit` for a project's hooks).
- **`devtab-open`, the helper of "Open With" and of links.** A small application without a window or a Dock icon, in
  two bundles: `DevTab.Dev Open.app`, in Finder's Open With menu for text and source files only after
  `devtab integrate on open-with` — never the default application; and `DevTab.Dev Link.app`, which takes links
  `devtab://file/<path>[?line=N[&column=M]]` only after `devtab integrate on url`. It hands the file or the link to
  the supervisor and lets the browser come forward; it reads nothing itself.
- **`devtab-menubar`, the menu bar program.** `DevTab.Dev Companion.app`, a GPUI application without a Dock icon,
  started at login by its launchd agent (`devtab init`, `devtab menubar on|off|status`): the companion's icon in the
  menu bar — lit while the companion answers, dimmed when not — and its menu: the state in counts (never a project's
  name or a path), Open DevTab.Dev (`devtab browser open`), Open File in DevTab.Dev… (the system's window to choose a
  file, then `devtab open`; also the system-wide shortcut ⌃⌥⌘O), Add Project… (the system's window to choose a folder,
  then `devtab add`; a page may ask for the same window), Pause or Resume Writing, Open Logs Folder,
  Settings… (the shortcut, kept in its own `menubar.toml`), About, Quit. It posts the companion's notifications,
  which on macOS only an application may. It talks to the supervisor through `admin.sock` with the requests `devtab`
  sends, so it can do nothing `devtab` cannot ([docs/guide/menu-bar.md](guide/menu-bar.md)). Its first
  implementation, on Cocoa's own loop, stays as a build-time alternative (feature `appkit`). On Linux and Windows the
  same program is the companion's tray icon (the desktop's tray, the notification area), started by its systemd user
  unit or its task of the Task Scheduler.

Several browser profiles may use one companion; each has its own set of projects and scratches
([docs/guide/profiles.md](guide/profiles.md)).

Everything the companion keeps is in `~/Library/Application Support/DevTab.Dev/`: its configuration, which browser
profile has what (`profiles.json`), the server's
state (local history), its own copies of files (`snapshots/`, by default five working days and 512 MiB a project,
`devtab history keep`; up to 2 GiB in all, never secrets), the last commit
messages of each project (`messages/`), its journal and its debug log (`logs/`, set in `logging.toml`:
[docs/guide/logs.md](guide/logs.md)),
and the three sockets (`run/browser.sock`, `run/admin.sock`, `run/open.sock`, mode 0600 in
a 0700 folder). It opens no network port. Its only network requests of its own are its update's, in a release build:
once a day it asks the release service, or GitHub when the service does not answer, whether a newer version exists,
and downloads it ([docs/guide/updates.md](guide/updates.md); `devtab update mode off` stops it). The rest is your
git's, when the page pushes or checks for new commits ([docs/guide/push.md](guide/push.md),
[docs/guide/fetch-pull.md](guide/fetch-pull.md)).

## What the browser can and cannot do

- It sees only the projects that were added, by id; paths are relative to the project.
- It reads files — secrets such as `.env` included, marked read-only — the tree (`.git` is never shown or read),
  search, git status, diffs and local history.
- It can ask for the system's window to choose a folder: you choose, the companion adds the folder read-only, and the page
  never names or sees a path. The menu bar program shows that window; without it the page shows the command for your
  terminal.
- It can **ask** to add a project by its path or make one writable: inside a folder you trusted (`devtab trust ~/work`)
  that is done at once; anywhere else only a confirmation in the companion's own window could allow it, and this version
  has none — the page shows the command to run in your terminal instead. It can make a project read-only or remove it at
  once.
- It can read the list of trusted folders, never change it.
- In a writable project it can save files (compared first with the version it read: a file changed meanwhile is a
  `conflict`, never overwritten), create files and folders, and rename them. A save keeps the file's encoding, byte
  order mark and line ends. Never written: secrets, anything under `.git` at any depth, anything through a symlink.
  Files that run code (hooks, `package.json`, `.envrc`, tool settings) may be written and are marked and journaled.
  Deleting goes to the Trash or nowhere — and this version has no Trash, so it deletes nothing.
- In a writable project it can commit the files and hunks you checked (your index keeps what you staged in a
  terminal), roll files back to the last commit and undo the last commit that was not pushed. The commit is made by
  your git with your configuration: its hooks run, with only the environment captured from your login shell (and what
  you added); "Run Git hooks" unticked skips `pre-commit` and `commit-msg`. Every other git the companion runs runs
  nothing a repository's configuration names. There is no confirmation before a commit — it can be undone.
- In a writable project it can restore an earlier version of a file — through the same write policy, after a copy
  "Before restore" of what is there, so a restore can be undone. A version reached through a symlink is never shown
  or restored. It can **ask** to delete a project's history; only you decide that (`devtab history purge`).
- It can read and save one file outside your projects that you opened yourself (`devtab open <file>`, or Open With →
  DevTab.Dev in Finder once `devtab integrate on open-with` put it there), never by a path of its own: secrets stay
  read-only, files that run by themselves (`~/.zshrc`, launch agents) are marked and copied before each write (`devtab
  files policy --executes read` makes them read-only), and the companion writes the file itself — no git, no hooks, no
  other file of the folder. `devtab files forget` takes it back. When no page is open, the companion starts your browser
  in the profile that holds the extension, on its page (`devtab browser detect` shows which; `devtab integrate
  --when-closed notify` only tells you instead); the page cannot choose the browser, the profile or anything in its
  command line but, in Firefox, the number its own address there has.
- A link `devtab://file/…` — which any web page, message or program can make — is only a request: once you turned
  links on (`devtab integrate on url`), it shows a file of an added project, or a file you already opened, on the page;
  a secret answers as if there were no such file, a file that runs by itself is refused, and any other file is
  refused (later, the companion's own window will ask you, and such a file opens read-only). A link never makes a file
  writable and runs nothing; three cancels within ten minutes turn links off.
- In a writable project it can push the current branch to its upstream (or set one) with your git and your
  credentials — never forced, never skipping `pre-push`, never tags. The first push of a project to a remote's address
  waits for you (this version: `devtab push-allow` in the project's folder; later the companion's window); the
  permission is forgotten when the project is made read-only or removed, or by `devtab push-forget`. Nothing ever asks
  for a password on the page: a push that needs an answer is refused with the command for your terminal, and
  credentials in addresses are shown as `***`.
- It can check for new commits (a fetch) only on a remote it may push to, and pull only by fast-forwarding to what
  was fetched, when nothing on disk would be overwritten; a fetch and a pull run no hook of the project. It switches
  branches only when nothing on disk would be overwritten, never stashes, and runs no `post-checkout` hook. It cannot
  force a push, merge, rebase, or reach the server's commands. In a read-only project it runs nothing at all.
- Every path is resolved and checked on the canonical file system path, with names compared after Unicode
  normalisation and case folding: no `..`, no symlink out of the project, no `.git` in any spelling.
- It can read the state of the companion's update, ask for a check, and ask for the restart into a version the
  companion already downloaded and checked; it can never change how the companion updates, nor name a version, an
  address or a file.
- Only the relay may use the browser socket and only the helper the open socket; sandboxed processes are
  refused on every socket.

The details: [docs/security.md](security.md); the API: [docs/api.md](api.md); writing files, committing,
pushing and local history, for people: [docs/guide/writes.md](guide/writes.md),
[docs/guide/committing.md](guide/committing.md), [docs/guide/push.md](guide/push.md),
[docs/guide/history.md](guide/history.md); opening one file, the browser it starts, Open With and links:
[docs/guide/open-files.md](guide/open-files.md), [docs/guide/browser.md](guide/browser.md),
[docs/guide/open-with.md](guide/open-with.md); which files are secrets and how to add your own:
[docs/guide/secrets.md](guide/secrets.md).

## Install from a release

A release has one archive per system: `devtab-<version>-macos-arm64.tar.gz`, `-macos-x86_64.tar.gz`,
`-linux-x86_64.tar.gz`, `-linux-arm64.tar.gz`, and the **Windows preview** `-windows-x86_64.zip` (not signed yet),
with `SHA256SUMS`; beside each archive, `<archive>.update` is its signed statement for the companion's own update,
nothing to do by hand. On macOS and Linux the release's `install.sh` installs it with one command
(`curl -fsSL https://devtab.dev/install.sh | sh`, which leads to the latest release's script): it checks the
archive's SHA-256 written into it, puts `bin/` in place, links `~/.local/bin/devtab` and runs `devtab init`; by hand,
unpack the archive, put its `bin/` where the guide says, then run `devtab init`. From then on the companion updates
itself ([docs/guide/updates.md](guide/updates.md)); versions before the updater (0.1.0–0.1.2) do not, so the first
version with it is installed this way. `devtab uninstall` removes it. The steps for each system:
[docs/guide/install.md](guide/install.md) (the site's «Install the companion» page). On Linux use a
browser from a deb or rpm package, or Firefox from the Snap (Ubuntu's own): the companion is not registered in another
Snap browser (Ubuntu's own Chromium) or one from Flatpak.

## Install (development)

Platform: **macOS** (Apple silicon) and **Linux** (x86_64, arm64; `systemd --user`), Chrome or another Chromium browser,
or Firefox; **Windows** (x86_64) as a preview, with `packaging/install-dev.ps1`. What depends on the system is kept
behind one boundary in the code (see [docs/development.md](development.md)). What differs on Linux, and what is not
supported there: [docs/linux.md](linux.md).

```sh
packaging/install-dev.sh
devtab init --extension-id <the development extension's id, from chrome://extensions>
cd ~/code/your-project && devtab add            # read-only; `devtab add --write` for writable
devtab trust ~/work --name Work                 # optional: projects added in ~/work are writable
```

`--extension-id` is for the extension you build yourself; with the one from a browser's store `devtab init` is enough,
once the companion's version knows its id there (`STORE_EXTENSION_IDS` in `crates/devtab-companion-api/src/lib.rs`).

`devtab init` registers the launchd agent (Linux: the systemd user unit) and the browser host, captures the environment for git hooks from your
login shell and offers to trust a folder; `devtab help init` says exactly what it writes.
Remove everything with `devtab uninstall` or `packaging/uninstall-dev.sh` (add `--purge` to remove the state too). The guide:
[docs/guide/](guide/README.md); every command: [docs/commands.md](commands.md).

## Build and test

Rust (the version in `rust-toolchain.toml`) and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny). The first
build fetches the server's source from GitHub and takes minutes; its build output takes several gigabytes.

```sh
script/check                                        # what CI runs, the tests against the server included
```

More in [docs/development.md](development.md). `devtab-probe` is a development tool, not part of a release: it
talks to the companion through the relay as the extension's page does and runs scenarios of probes with a report
([docs/probe.md](probe.md)).

## Based on openidea-server

The companion runs `openidea-server`, the server of [OpenIDEA](https://github.com/l0ng-ai/openidea), inside `devtabd`:
it is built from OpenIDEA's source at one pinned commit (the `rev` of its crates in `Cargo.toml`, version 0.1.44) and
started by the companion's own code, which talks to it through its protocol as a client would
([docs/development.md](development.md) says how the commit is raised). It is licensed under the
[Apache License 2.0](https://github.com/l0ng-ai/openidea/blob/main/LICENSE). Its licence, its notice and its notices
of the third-party parts it builds in (`THIRD_PARTY_LICENSES.md`) are in
[licenses/openidea-server/](../licenses/openidea-server/), copied from OpenIDEA at the pinned commit, and go with every
package of the companion (`devtabd` contains the server); `devtab about --licence` prints the licence and the notice
and names the third-party notices.

## Without the companion

The extension works without it: the New Tab page, the developer tools and comparing code need nothing installed on
the machine. Only the Projects page needs the companion.

## Licence

The source is available under the [Fair Core License, Version 1.0, ALv2 Future License](../LICENSE.md)
(`FCL-1.0-ALv2`), the same licence as the extension. It is not an open source licence. In short, and the licence
itself is what counts:

- You may read, build, use and change the code for any purpose except a competing one: you may not offer it, or a
  product made from it, to others as a commercial product or service that replaces this one or does substantially
  the same.
- You may not remove, change or get around a licence key check that protects paid features.
- Each version becomes available under the Apache License, Version 2.0 two years after it is published.

`devtab about` names this licence and `devtab about --licence` prints it. The name DevTab.Dev is not licensed. `openidea-server` is not part of this source (it is fetched from its own repository when the companion is built) and keeps its own licence
([above](#based-on-openidea-server)).
