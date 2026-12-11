# Install and set up

The companion runs on macOS. This version is installed from the repository (a signed installer comes later).

## 1. Install

The server the companion uses, `openidea-server` 0.1.44 of OpenIDEA, is built into `devtabd` from its source at a
pinned commit: the first build fetches that source and takes several minutes.

```sh
packaging/install-dev.sh
```

This builds the companion and copies `devtabd` (with the server inside), `devtab-host`, `devtab` and `devtab-open`
into `~/Library/Application Support/DevTab.Dev/bin/`, makes `devtab-git` there a link to `devtab` (the server's git,
[details](reads.md#the-servers-git)), and links `~/.local/bin/devtab` to it. It registers nothing yet. Add
`--dry-run` to see what it would do. It takes cargo from `PATH`, else from `$CARGO_HOME/bin`, else from
`~/.cargo/bin` (where rustup puts it), so a shell without your profile is enough.

To update, run it again: a companion that runs is started again after the copy, so the new build runs (one you
stopped stays stopped). `devtab init` does the same for a companion that still runs an older build than
the installed `devtabd`, so an update never needs `devtab stop` first.

## 2. Set up once: `devtab init`

With the extension from a browser's store nothing needs naming: its ids there are built in.

```sh
devtab init
```

The extension you develop with is unpacked, so Chrome gives it an id of its own (32 letters a–p, shown on
`chrome://extensions` with Developer mode on). The browser host must name that id; a version of the companion that does
not know the store's id yet needs it too.

```sh
devtab init --extension-id <id>
```

`devtab init`:

1. writes `~/Library/LaunchAgents/dev.devtab.companion.plist` and loads it with
   `launchctl bootstrap gui/<your uid>`: the companion starts now and at every login;
2. puts the companion's icon in the menu bar: `~/Library/LaunchAgents/dev.devtab.menubar.plist`, loaded the same
   way (`devtab menubar on`; `--no-menubar` skips it; [the menu bar](menu-bar.md));
3. writes the Native Messaging host manifest `dev.devtab.companion.json` into each browser it finds (Chrome, Chrome
   Beta and Canary, Chromium, Brave, Edge), allowing the extension from the stores and the id you gave;
4. captures the environment for git hooks from your login shell and prints the `PATH` folders it took and the `git`
   it found ([details](environment.md));
5. asks whether to trust a folder of projects, such as `~/work`, and its name (Enter skips;
   [trusted folders](trusted-folders.md)) — for a folder other than the one you are in, you then type its name to
   confirm;
6. when run inside a git repository, offers to add it read-only;
7. prints the companion's state.

`devtab init --yes` asks nothing: steps 1–4 and 7 (for scripts; without a terminal init does the same).
`devtab init --dry-run` prints what it would do without writing or running anything. Every step can be run again:
running `init` again loads nothing twice and breaks nothing. An id given once stays allowed when you run it without
`--extension-id`. A companion that knows no id of a store and got none skips the browser;
`devtab install-host --dev --extension-id <id>` does that part later.

## 3. Check

```sh
devtab status
devtab doctor
```

`doctor` checks the agent, the manifests, the binaries, the companion's folders and sockets, the server and that it
trusts nothing, and each project; every line that is not `ok` says what to do.

## Updates

A development install never updates itself: run `packaging/install-dev.sh` again, as above. A companion installed
from a release checks once a day for a newer version and installs it when nothing is busy; `devtab update mode off`
stops that. The first release with the updater is installed by hand; the ones after it come by themselves
([Updates](updates.md)).

## Stop and start

`devtab stop` stops the companion until the next login, `devtab start` starts it again. The menu bar's Quit does the
same and takes its icon away until then; `devtab start` brings both back. When the extension
connects and the companion is not running, the relay asks launchd to start it.

## Remove

```sh
packaging/uninstall-dev.sh            # keeps your projects list and local history
packaging/uninstall-dev.sh --purge    # removes the state folder too
```

By hand: `devtab menubar off`, `devtab install-host --remove`, `launchctl bootout gui/$(id -u)/dev.devtab.companion`,
delete `~/Library/LaunchAgents/dev.devtab.companion.plist`, `~/.local/bin/devtab` and
`~/Library/Application Support/DevTab.Dev/`.
