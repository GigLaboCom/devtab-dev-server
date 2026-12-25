# Install and set up

The companion runs on macOS and Linux; Windows has a preview. On macOS and Linux one command installs a release and
sets it up; below it, the same by hand, and a build from this repository for development.

## 1. Install

### One command (macOS, Linux)

```sh
curl -fsSL https://devtab.dev/install.sh | sh
```

`https://devtab.dev/install.sh` leads to the `install.sh` of the latest release, beside its archives. The script:

1. finds your system and processor (a terminal running under Rosetta on Apple silicon still gets the arm64 archive)
   and, on Linux, checks that glibc is 2.39 or newer, as the release's programs need;
2. downloads this release's archive for them from the release's page, over https only, and checks its SHA-256
   against the one written into the script when the release was made: a download that differs installs nothing;
3. puts its programs in the state folder's `bin/` (`~/Library/Application Support/DevTab.Dev/bin/` on macOS,
   `~/.local/share/devtab/bin/` on Linux), the folder the companion's own updates replace; the programs it replaces
   stay in `bin.previous/`;
4. links `~/.local/bin/devtab` to `bin/devtab`;
5. when `~/.local/bin` is not on your `PATH`, adds one line, marked `# DevTab.Dev`, to your shell's startup file:
   `~/.zshrc` for zsh, `~/.bashrc` for bash on Linux, `~/.bash_profile` on macOS (or the `~/.bash_login` or
   `~/.profile` bash reads there already), fish's `conf.d/devtab.fish`, `~/.profile` for other shells. It is written
   once: running the script again finds it;
6. runs `devtab init --yes` ([step 2](#2-set-up-once-devtab-init), asking nothing) and says what to do next.

It asks for no password and installs nothing outside your home folder. Run it again to install the latest version
over the one you have: your projects, settings and history stay.

The extension you develop with is unpacked, so Chrome gives it an id of its own (32 letters a–p, shown on
`chrome://extensions` with Developer mode on); name it after `sh -s --`:

```sh
curl -fsSL https://devtab.dev/install.sh | sh -s -- --extension-id <id>
```

To read the script before it runs, download it first:

```sh
curl -fsSL https://devtab.dev/install.sh -o install.sh
less install.sh
sh install.sh
```

| Option | What it does |
| --- | --- |
| `--extension-id <id>` | passed to `devtab init`: the browsers' host allows this extension too |
| `--no-init` | installs only; run `devtab init` yourself later |
| `--no-menubar` | passed to `devtab init`: no icon in the menu bar |
| `--no-modify-path` | leaves your startup files alone (also `DEVTAB_NO_MODIFY_PATH=1`) |
| `--dry-run` | prints what it would do, and does nothing |
| `-h`, `--help` | what the script does and its options |

To install a version of your choice, use that release's own script: the release's page lists `install.sh` beside the
archives, and its address installs exactly that version (`…/releases/download/v<version>/install.sh`). On a machine
that cannot reach the release's page, download the archive and `install.sh` of the same release elsewhere and run
`DEVTAB_INSTALL_FROM=<the folder with both> sh install.sh`: the archive is checked the same way.

Exit codes: 0 installed; 1 not installed (the message says why: a system it has no build for, an older glibc, a
download that failed or differs), or installed and `devtab init` did not finish (`devtab doctor` says why); 2 a wrong
option.

### By hand, from a release

A release has one archive per system: `devtab-<version>-macos-arm64.tar.gz`, `-macos-x86_64.tar.gz`,
`-linux-x86_64.tar.gz`, `-linux-arm64.tar.gz` and the Windows preview `-windows-x86_64.zip`, with `SHA256SUMS`.

1. Download your archive and `SHA256SUMS` from the release's page and check it: `shasum -a 256 -c SHA256SUMS
   --ignore-missing` on macOS, `sha256sum --check --ignore-missing SHA256SUMS` on Linux.
2. Unpack it and put its `bin/` folder in the state folder: `~/Library/Application Support/DevTab.Dev/bin/` on macOS,
   `~/.local/share/devtab/bin/` on Linux, `%LOCALAPPDATA%\DevTab.Dev\bin\` on Windows.
3. Link the command onto your `PATH` (`ln -s "<state folder>/bin/devtab" ~/.local/bin/devtab`), and add
   `~/.local/bin` to your `PATH` if `devtab` is not found.
4. Run `devtab init` ([step 2](#2-set-up-once-devtab-init)).

On Linux use a browser from a deb or rpm package: a Snap or Flatpak browser (Ubuntu's own Chromium and Firefox) runs in
a sandbox and cannot start the companion. For Firefox, Mozilla has a deb and an rpm package. (A Firefox in a sandbox can
ask the desktop's portal to start a program like the companion; the companion was not tried that way, and is not
registered there.)

### From the repository (development)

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

The install script runs it for you. With the extension from a browser's store nothing needs naming: its ids there are
built in.

```sh
devtab init
```

The browser host must name the id of an unpacked extension; a version of the companion that does not know the store's
id yet needs it too.

```sh
devtab init --extension-id <id>
```

`devtab init`:

1. writes `~/Library/LaunchAgents/dev.devtab.companion.plist` and loads it with
   `launchctl bootstrap gui/<your uid>`: the companion starts now and at every login;
2. puts the companion's icon in the menu bar: `~/Library/LaunchAgents/dev.devtab.menubar.plist`, loaded the same
   way (`devtab menubar on`; `--no-menubar` skips it; [the menu bar](menu-bar.md));
3. writes the Native Messaging host manifest `dev.devtab.companion.json` into each browser it finds (Chrome, Chrome
   Beta and Canary, Chromium, Brave, Edge), allowing the extension from the stores and the id you gave; and for
   Firefox, when it was opened once on this machine, into the folder it reads them from,
   `~/Library/Application Support/Mozilla/NativeMessagingHosts/` (Linux: `~/.mozilla/native-messaging-hosts/`;
   Windows: a key of your registry), allowing the extension's id there. A browser installed later is registered by
   running `devtab init` again, and `devtab doctor` says when Firefox is not;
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

A companion installed from a release checks once a day for a newer version and installs it when nothing is busy;
`devtab update mode off` stops that ([Updates](updates.md)). Running the install script again installs the latest
version at once. A development install never updates itself: run `packaging/install-dev.sh` again, as above.

## Stop and start

`devtab stop` stops the companion until the next login, `devtab start` starts it again. The menu bar's Quit does the
same and takes its icon away until then; `devtab start` brings both back. When the extension
connects and the companion is not running, the relay asks launchd to start it.

## Remove

```sh
devtab uninstall              # keeps your projects list and local history
devtab uninstall --purge      # removes the state folder too (asks first; --yes for scripts)
devtab uninstall --dry-run    # prints what it would remove
```

It undoes `devtab init` and the install, however it was installed: it takes off Open With and links and the menu
bar's icon, stops the companion, removes the browsers' host manifests and the launchd agent (Linux: the systemd user
unit), the link `~/.local/bin/devtab` and the startup file's line marked `# DevTab.Dev`, then the programs.
`packaging/uninstall-dev.sh` does the same from the repository (and `packaging\uninstall-dev.ps1` on Windows, where
`devtab uninstall` is not there yet).

By hand: `devtab menubar off`, `devtab install-host --remove`, `launchctl bootout gui/$(id -u)/dev.devtab.companion`,
delete `~/Library/LaunchAgents/dev.devtab.companion.plist`, `~/.local/bin/devtab`, the line marked `# DevTab.Dev` in
your shell's startup file and `~/Library/Application Support/DevTab.Dev/`.
