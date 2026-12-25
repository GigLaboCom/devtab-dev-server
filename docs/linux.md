# The companion on Linux

The companion builds and runs on Linux (x86_64 and arm64) as it does on macOS: the supervisor `devtabd`, the relay
`devtab-host`, the command line `devtab`, the helper `devtab-open` and the menu bar program `devtab-menubar`, whose
icon is in the desktop's tray. Everything that depends on the system is behind the same boundaries as on macOS —
`crates/devtabd/src/sys/linux.rs`, `crates/devtab-companion-api/src/platform/linux.rs`,
`crates/devtab-fds/src/linux.rs` and `crates/devtab-menubar/src/app/system/linux.rs` — and the rest of the code is the
same on both systems.

Supported in this first version: the distributions' and the vendors' packages of the browsers (deb, rpm) — Google
Chrome, Chromium (Debian's `chromium`), Brave, Microsoft Edge, Vivaldi, and Firefox (tried with Mozilla's deb package
on Ubuntu 24.04 and 26.04) — on a desktop with `systemd --user` (Ubuntu, Debian, Fedora and the others that
use it), GNOME or KDE, X11 or Wayland; and Ubuntu's own Firefox, a Snap ("Firefox from the Snap" below). Not supported:
the other browsers from a Snap (Ubuntu's own Chromium) and every one from Flatpak (their sandbox does not start a
Native Messaging host outside it), and systems without `systemd --user` (the companion still runs started by hand,
without autostart).

## Install a release

As on macOS, one command installs the latest release for your account and runs `devtab init`:
`curl -fsSL https://devtab.dev/install.sh | sh`. It needs glibc 2.39 or newer (the release is built on Ubuntu 24.04)
and stops with a message on an older system. It puts the programs in `~/.local/share/devtab/bin`, links
`~/.local/bin/devtab` and, when `~/.local/bin` is not on `PATH`, adds one line marked `# DevTab.Dev` to `~/.bashrc`
(or the startup file of your shell). Its options and the same steps by hand: [Install and set up](guide/install.md).

## Install for development

```sh
packaging/install-dev.sh            # builds the release binaries and copies them to ~/.local/share/devtab/bin
devtab init --extension-id <id>     # the systemd user units (the companion, its tray icon), then the browser host
devtab integrate on open-with       # optional: the file manager's Open With
devtab integrate on url             # optional: links devtab://file/…
```

Over a companion that runs, `install-dev.sh` starts it again once the programs are replaced (`devtab stop`, `devtab
start`), so the new build runs; a companion stopped before (`devtab stop`, the tray's Quit) stays stopped. A tray
program that runs is started again the same way (`devtab menubar on`): `devtab start` starts only one that does not
run. `devtab init` does the same for a companion whose program an install replaced (its process runs a file that is
gone: `/proc/<pid>/exe` says ` (deleted)`); one started from a terminal stays as it is.

What it writes, all derived from `$HOME`:

| Path | What |
|---|---|
| `~/.local/share/devtab/` | the companion's state: `config.toml`, `run/` (the sockets), `logs/`, `journal/`, `snapshots/`, `bin/` |
| `~/.config/systemd/user/dev.devtab.companion.service` | the unit `devtab init` writes and enables (`systemctl --user daemon-reload`, `enable --now`): devtabd starts at login and again if it fails; its stderr goes to `logs/devtabd.stderr.log` |
| `~/.config/systemd/user/dev.devtab.menubar.service` | the tray icon's unit (`devtab menubar on`, step 2 of `devtab init`; `devtab menubar off` removes it): `devtab-menubar` starts with the desktop's graphical session (`graphical-session.target`, which GNOME and KDE Plasma start), stops with it, and starts again if it fails, not after its Quit; its stderr goes to `logs/devtab-menubar.stderr.log` |
| `~/.local/share/devtab/menubar.toml` | the tray program's own settings, its shortcuts (written by its Settings window) |
| `~/.config/<browser>/NativeMessagingHosts/dev.devtab.companion.json` | the browser host manifest (`devtab install-host`), for each browser whose folder is there: `google-chrome`, `google-chrome-beta`, `google-chrome-unstable`, `chromium`, `BraveSoftware/Brave-Browser`, `microsoft-edge`, `vivaldi` |
| `~/.mozilla/native-messaging-hosts/dev.devtab.companion.json` | the same for Firefox, whose profiles are in `~/.mozilla/firefox` or, in a newer one, `~/.config/mozilla/firefox`, and the Snap's in `~/snap/firefox/common/` under the same names; the manifests are read here in every case |
| `~/.local/share/applications/dev.devtab.open/`, `…/dev.devtab.link/` | `devtab integrate on`: the desktop entry `devtab.desktop`, the helper `devtab-open` and its icon; then `update-desktop-database`. `devtab init` copies an item again when it is another build's |

Undo: `devtab uninstall`, or `packaging/uninstall-dev.sh` from the repository (`--purge` removes the state too). By
hand: `devtab menubar off`;
`systemctl --user disable --now dev.devtab.companion.service`, remove the unit file and `systemctl --user
daemon-reload`; `devtab install-host --remove`; `devtab integrate off all`.

The paths are fixed relative to the home folder: `XDG_DATA_HOME` and `XDG_CONFIG_HOME` are not read, because the
three programs must agree on them whatever environment each was started in (a terminal, `systemd --user`, a browser),
and a temporary `HOME` must move all of them (the tests, `devtab-probe`). A browser whose settings `XDG_CONFIG_HOME`
moved is therefore not found by `devtab init`. For Firefox, make an empty folder `~/.config/mozilla/firefox` and run
`devtab install-host`; do not make `~/.mozilla/firefox`, Firefox would start a new profile there.

## What differs from macOS

| | macOS | Linux |
|---|---|---|
| State folder | `~/Library/Application Support/DevTab.Dev` | `~/.local/share/devtab` |
| Autostart | launchd agent (`launchctl bootstrap`, `kickstart`) | `systemd --user` unit (`enable --now`, `start`) |
| Who is on a socket | `LOCAL_PEERCRED`, `LOCAL_PEERPID`, the audit token | `SO_PEERCRED`; the peer's start time from `/proc` stands for the token's pid version |
| Is the peer sandboxed | `sandbox_check_by_audit_token` (private API) | from `/proc`, against the supervisor's own: other user, mount or pid namespaces (bubblewrap, Flatpak, firejail, containers), a seccomp filter, an `AppArmor` profile in enforce mode, Flatpak's `.flatpak-info`, a Snap's cgroup |
| A process's executable, folder, terminal | `proc_pidpath`, `proc_pidinfo` | `/proc/<pid>/exe`, `/proc/<pid>/cwd`, `/proc/<pid>/stat` |
| Close-on-exec sweep before exec | the list of descriptors (`proc_pidinfo`) | one `close_range(CLOSE_RANGE_CLOEXEC)` (kernel 5.11; older kernels: `fcntl` up to the table's size) |
| Local volume | `MNT_LOCAL` | the file system's type: NFS, SMB/CIFS, AFS, Ceph, 9P and every FUSE file system count as not local |
| Case-sensitive names | `pathconf(_PC_CASE_SENSITIVE)` | the file system's type (FAT, exFAT, NTFS, HFS+ are not) and ext4/F2FS's casefold flag |
| Open With, links | an application bundle each, Launch Services | a desktop entry each in `~/.local/share/applications`, the desktop database |
| Browser executables | `/Applications`, `~/Applications` | `/usr/bin`, `/usr/local/bin` (`google-chrome-stable`, `chromium`, `brave-browser`, `microsoft-edge-stable`, `vivaldi-stable`, `firefox`) |
| Notifications | through the menu bar program | through the tray program too: the desktop's notifications (freedesktop `org.freedesktop.Notifications`, through GPUI), as "DevTab.Dev"; GNOME 46 lists the sender as "Unknown", because it names a sender only from an installed desktop entry |
| Trash | none yet (probe Д8) | none yet: `file.delete` answers `trash-unavailable`, as on macOS |
| Menu bar program | GPUI (`devtab-menubar`): the menu, Open File and New Scratch… (its window to choose the language) with their system-wide shortcuts, the Settings window | the same program and menu, its icon in the desktop's tray: a StatusNotifierItem over D-Bus (`tray-icon`'s `ksni`, no GTK), shown by KDE Plasma and by GNOME with the AppIndicator extension (Ubuntu's `ubuntu-appindicators`). Plain GNOME shows no icon: the program still runs, its shortcuts work, and `devtab menubar status` says the icon does not show. The window to choose a file is the desktop's, through xdg-desktop-portal; the about window is the program's own; the logs folder opens in the file manager. The tray's menu shows no shortcut beside its items. The window of New Scratch… is the same GPUI window (its model, `picker.rs`, has no system in it) but a normal one, on the main display: X11's pop-up is a window the window manager never gives the keyboard to, and Wayland lets a client ask neither for a window above the others nor where the pointer is; the window manager places and focuses it (`app/system/`). A key grab tells a window it lost the keyboard while the key is held (the program's own shortcut pressed again to close the window among them), so the window asks the X server (`x11rb`) whether it really did before it closes |
| Its autostart | launchd agent `dev.devtab.menubar` (`devtab menubar on`) | `systemd --user` unit `dev.devtab.menubar.service` with the graphical session (`devtab menubar on`) |
| Its shortcuts' defaults | ⌃⌥⌘O, ⌃⌥⌘N; `menubar.toml` spells them `CmdOrCtrl+Ctrl+Alt+O` | Ctrl+Alt+Super+O, Ctrl+Alt+Super+N, spelled `Ctrl+Alt+Super+O` — the same three keys; no default of GNOME, KDE Plasma, Chrome or the page has them. A value with both `CmdOrCtrl` and `Ctrl` (a Mac's ⌃⌥⌘) names Control twice on Linux and is not used, with the reason (`devtab_companion_api::menubar`) |
| Its shortcuts, registered | Carbon's `RegisterEventHotKey`, no permission | on X11 a grab of the key on the root window (`global-hotkey`); **on Wayland none**: Wayland keeps the system-wide shortcuts to the desktop, and the Settings window says "Not registered: on Wayland the desktop keeps every system-wide shortcut and lends none to a program" (`devtab menubar status` says the session is Wayland) |
| The terminal | a pseudo terminal (`openpty`, through `portable-pty`); the shell is the login shell (`-l`) from the environment launchd started the companion with | the same (`openpty`); the environment is the one `systemd --user` started the companion with, whose `PATH` is short — the login shell (`-l`) completes it from `/etc/profile` and `~/.profile`, never from the supervisor's own environment (the server's); a session's folder and program in front come from `/proc/<pid>/cwd` and `/proc/<pid>/exe`, its end is the read that answers `EIO` ([guide/terminal.md](guide/terminal.md#on-linux-and-windows)) |
| Scratches on disk | `scratches/` in the state folder, or `[scratches] dir`; a warning for a folder TCC guards (Desktop, Documents, Downloads, iCloud Drive, cloud storage, `/Volumes`) | the same, in `~/.local/share/devtab/scratches` by default; no folder is guarded, so no such warning (`platform::SYSTEM_GUARDED*` are empty) |

## What is weaker than on macOS (residual risks)

- **Sandbox detection is a heuristic.** A sandbox that leaves no mark in `/proc` — Landlock alone, or an `AppArmor`
  profile in complain mode — is not told apart. When `/proc` hides the peer (another user's `hidepid`, a non-dumpable
  process) the answer is "cannot tell" and the connection is allowed, as on macOS when the private function is missing.
  A peer under a seccomp filter is refused only when the supervisor itself runs without one.
- **A pid can be reused** between `SO_PEERCRED` and the reading of `/proc/<pid>/exe`, as with `proc_pidpath` on macOS;
  the start time narrows it for the sandbox check. `SO_PEERPIDFD` (Linux 6.5) would close it; not used yet.
- **The relay's and the helper's executables are checked by path**, as in a development build on macOS; Linux has no
  code signature to require.
- **An update is held to its signed statement and the programs' version only**: on macOS every new program must also
  be signed by the running one's Apple developer team. On a file system without `renameat2`'s exchange of two folders,
  the first update turns `bin` into a link and there is no `bin` for the moment between two renames
  ([guide/updates.md](guide/updates.md#on-each-system)).
- **The synced folders** (`Desktop`, `Documents`, `Downloads`, never trusted themselves) are known by their English
  names; a desktop in another language names them otherwise (`~/.config/user-dirs.dirs`).
- **Open With and NoDisplay.** Both desktop entries are `NoDisplay=true` (no menu entry). Whether GNOME's and KDE's
  Open With dialogs still list a `NoDisplay` entry, and how they rank it for `text/plain` without a default, is the
  owner's probe Н8 (`research/open-with.md` §2.3 in the developer documents).
- **Focus on Wayland.** A browser brought forward through `xdg-activation` needs the token the file manager passes, and
  the helper of Open With does not hand it on. On GNOME 50 a Firefox that is open stays behind the window in front, with
  Open With in Files and with `devtab open` alike; the file is on its page. Chrome was not tried (Н8).
- **Firefox from the Snap.** It asks `xdg-desktop-portal` to start the relay (the interface
  `org.freedesktop.portal.WebExtensions`, which Ubuntu adds to its portal). The portal reads the person's
  `~/.mozilla/native-messaging-hosts`, asks them once and starts the relay as its own child, outside the Snap's sandbox:
  to the supervisor it is a relay like any other, and the check of the peer is the same. The answer is in the portal's
  permission store (table `webextensions`, entry `dev.devtab.companion`, application `snap.firefox`). The portal of Ubuntu
  24.04 (1.18.4) gives a question 25 seconds, then keeps a no; each new port of the page is a new question, and the
  first one's end writes its no over a yes given to the second. So the page waits with one port. The portal of 26.04
  (1.21.1) has no time limit; Escape in its window is a no as well. `devtab doctor` reads the answer through
  `busctl --user` (two seconds at most) and never changes it.
- **What the companion starts for the person outlives it.** systemd ends every process of a unit with the unit, so a
  companion of the service manager starts a browser, and what `xdg-open` opens, in a scope of its own (`systemd-run
  --user --scope`, looked for where `xdg-open` is). It tries a scope with `true` first; where none can be made the
  program is started directly and ends with the companion, as in 0.2.0 and before (Chrome does not: it makes a scope of
  its own). A companion started from a terminal needs no scope. Shells, git and the language servers stay in the unit
  and end with it.
- **The browser needs the session's display**: the companion's unit starts at log-in before the desktop gives `systemd
  --user` its `DISPLAY` and `WAYLAND_DISPLAY` (GNOME and KDE do), so devtabd itself has neither until the next restart.
  Before each program of the person's it asks the manager what its environment is now (`busctl --user`, two seconds at
  most) and puts it over the one it was started with, as a restart of the unit would; without an answer the kept one
  stands. The values are never logged. A companion started from a terminal has the terminal's. The tray program's unit
  waits for `graphical-session.target` instead; a desktop that does not start that target (some lighter ones) does not
  start the tray program at login — run `devtab-menubar` from its own autostart there.
- **The tray icon needs a StatusNotifierItem host.** GNOME has none of its own: without the AppIndicator extension
  the icon does not show (the program runs, its shortcuts and notifications work). The legacy X11 tray (XEmbed) is
  not used.
- **No system-wide shortcut on Wayland**, by the protocol's design; the xdg-desktop-portal's GlobalShortcuts (GNOME 48
  and later, KDE Plasma) is not used yet. The window to choose a file comes from xdg-desktop-portal: without a portal
  backend with a file chooser (`xdg-desktop-portal-gnome`, `-kde` or `-gtk`) Open File says the window could not be
  shown.

## Building

`cargo build --locked` and `script/check` as on macOS. Besides Rust (rustup takes the version in
`rust-toolchain.toml`), the build needs a C and C++ compiler and `git`, which fetches the server's sources
(`.cargo/config.toml`): on Debian and Ubuntu `build-essential git`. The companion's own programs (`devtabd`,
`devtab-host`, `devtab`, `devtab-open`) need nothing else. The menu bar program (`-p devtab-menubar`, which
`script/check` builds, lints and tests too) is a GPUI program and needs the desktop's development packages:

```sh
# Debian, Ubuntu
sudo apt install pkg-config libfontconfig-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
# Fedora
sudo dnf install pkgconf-pkg-config fontconfig-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel
# Arch
sudo pacman -S --needed pkgconf fontconfig libxcb libxkbcommon libxkbcommon-x11
```

They give the four pkg-config modules the build asks for: `fontconfig`, which `yeslogic-fontconfig-sys`'s build script
looks up, and `xcb`, `xkbcommon`, `xkbcommon-x11`, the libraries `x11rb` and `xkbcommon` link (their link names,
`libxcb.so` and the others, come with the same packages). Not needed to build: Wayland (`wayland-sys` loads
`libwayland-client` when the program runs), FreeType (`libfontconfig-dev` brings it; without it `freetype-sys` builds
its own copy), Vulkan and EGL (loaded when it runs). The Debian line is the one that builds on a bare Ubuntu 24.04
with only `build-essential`, `git`, `curl` and rustup beside it; the Fedora and Arch lines give the same four modules.
`packaging/install-dev.sh`, `script/package` and `script/check` ask pkg-config for them before they build anything:
when one is missing they print these lines, and `install-dev.sh` and `package` their option `--no-menubar`, and
stop, instead of failing minutes into the build.

It links `libxcb`, `libxkbcommon` and `libxkbcommon-x11` (fontconfig is asked for by the build, not linked), and
loads Wayland and Vulkan (or OpenGL) when it runs. GTK and the AppIndicator libraries are not needed: the tray is the pure-Rust StatusNotifierItem.
`packaging/install-dev.sh --no-menubar` installs the companion without it, and takes away the tray program an earlier
install put in `bin/` (`devtab menubar off`: its unit; one started by hand is ended; then the file). For arm64 on an
x86_64 machine: the Rust target `aarch64-unknown-linux-gnu` and a cross C compiler and linker (Debian/Ubuntu:
`gcc-aarch64-linux-gnu`), then

```sh
CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
cargo build --locked --release --target aarch64-unknown-linux-gnu -p devtabd -p devtab-host -p devtab-cli -p devtab-open
```

The tests that are about one system only are marked with `cfg(target_os = …)` and have a counterpart on the other:
the bundles' `Info.plist` (macOS, `plutil`) and the desktop entries (Linux); the menu bar program's launchd agent
(macOS) and its systemd user unit (Linux); `sandbox-exec` (macOS) and a seccomp filter (Linux) for a sandboxed helper.
