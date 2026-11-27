# Install and set up

The companion runs on macOS. This version is installed from the repository (a signed installer comes later).

## 1. Install

You need the pinned `openidea-server` 0.1.44 binary (its SHA-256 is in `pins/openidea-server.toml`; the install
refuses any other).

```sh
packaging/install-dev.sh --server <path to openidea-server>
```

This builds the companion and copies `devtabd`, `devtab-host`, `devtab` and the server into
`~/Library/Application Support/DevTab.Dev/bin/`, and links `~/.local/bin/devtab` to it. It registers nothing yet.
Add `--dry-run` to see what it would do.

## 2. Set up once: `devtab init`

The extension you develop with is unpacked, so Chrome gives it an id of its own (32 letters a–p, shown on
`chrome://extensions` with Developer mode on). The browser host must name that id; it is not built in.

```sh
devtab init --extension-id <id>
```

`devtab init`:

1. writes `~/Library/LaunchAgents/dev.devtab.companion.plist` and loads it with
   `launchctl bootstrap gui/<your uid>`: the companion starts now and at every login;
2. writes the Native Messaging host manifest `dev.devtab.companion.json` into each browser it finds (Chrome, Chrome
   Beta and Canary, Chromium, Brave, Edge), allowing that extension id;
3. prints the companion's state.

`devtab init --dry-run` prints all of it without writing anything. Running `init` again changes nothing that is set
up. Without `--extension-id` it skips the browser; `devtab install-host --dev --extension-id <id>` does that part
later.

## 3. Check

```sh
devtab status
devtab doctor
```

`doctor` checks the agent, the manifests, the binaries, the companion's folders and sockets, the server and that it
trusts nothing, and each project; every line that is not `ok` says what to do.

## Stop and start

`devtab stop` stops the companion until the next login, `devtab start` starts it again. When the extension
connects and the companion is not running, the relay asks launchd to start it.

## Remove

```sh
packaging/uninstall-dev.sh            # keeps your projects list and local history
packaging/uninstall-dev.sh --purge    # removes the state folder too
```

By hand: `devtab install-host --remove`, `launchctl bootout gui/$(id -u)/dev.devtab.companion`, delete
`~/Library/LaunchAgents/dev.devtab.companion.plist`, `~/.local/bin/devtab` and
`~/Library/Application Support/DevTab.Dev/`.
