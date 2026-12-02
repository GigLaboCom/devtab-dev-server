# The companion on Linux

The companion builds and runs on Linux (x86_64 and arm64) as it does on macOS: the supervisor `devtabd`, the relay
`devtab-host`, the command line `devtab` and the helper `devtab-open`. Everything that depends on the system is behind
the same boundaries as on macOS — `crates/devtabd/src/sys/linux.rs`, `crates/devtab-companion-api/src/platform/linux.rs`
and `crates/devtab-fds/src/linux.rs` — and the rest of the code is the same on both systems.

Supported in this first version: the distributions' and the vendors' packages of the browsers (deb, rpm) — Google
Chrome, Chromium (Debian's `chromium`), Brave, Microsoft Edge, Vivaldi — on a desktop with `systemd --user` (Ubuntu,
Debian, Fedora and the others that use it), GNOME or KDE, X11 or Wayland. Not supported: browsers from Flatpak or Snap
(their sandbox does not start a Native Messaging host outside it; Ubuntu's own Chromium is a Snap), and systems
without `systemd --user` (the companion still runs started by hand, without autostart).

## Install for development

```sh
packaging/install-dev.sh            # builds the release binaries and copies them to ~/.local/share/devtab/bin
devtab init --extension-id <id>     # the systemd user unit, then the browser host for that extension
devtab integrate on open-with       # optional: the file manager's Open With
devtab integrate on url             # optional: links devtab://file/…
```

What it writes, all derived from `$HOME`:

| Path | What |
|---|---|
| `~/.local/share/devtab/` | the companion's state: `config.toml`, `run/` (the sockets), `logs/`, `journal/`, `snapshots/`, `bin/` |
| `~/.config/systemd/user/dev.devtab.companion.service` | the unit `devtab init` writes and enables (`systemctl --user daemon-reload`, `enable --now`): devtabd starts at login and again if it fails; its stderr goes to `logs/devtabd.stderr.log` |
| `~/.config/<browser>/NativeMessagingHosts/dev.devtab.companion.json` | the browser host manifest (`devtab install-host`), for each browser whose folder is there: `google-chrome`, `google-chrome-beta`, `google-chrome-unstable`, `chromium`, `BraveSoftware/Brave-Browser`, `microsoft-edge`, `vivaldi` |
| `~/.local/share/applications/dev.devtab.open/`, `…/dev.devtab.link/` | `devtab integrate on`: the desktop entry `devtab.desktop`, the helper `devtab-open` and its icon; then `update-desktop-database` |

Undo: `packaging/uninstall-dev.sh` (`--purge` removes the state too). By hand: `systemctl --user disable --now
dev.devtab.companion.service`, remove the unit file and `systemctl --user daemon-reload`; `devtab install-host
--remove`; `devtab integrate off all`.

The paths are fixed relative to the home folder: `XDG_DATA_HOME` and `XDG_CONFIG_HOME` are not read, because the
three programs must agree on them whatever environment each was started in (a terminal, `systemd --user`, a browser),
and a temporary `HOME` must move all of them (the tests, `devtab-probe`).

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
| Browser executables | `/Applications`, `~/Applications` | `/usr/bin`, `/usr/local/bin` (`google-chrome-stable`, `chromium`, `brave-browser`, `microsoft-edge-stable`, `vivaldi-stable`) |
| Notifications | through the menu bar program | kept for a taker as on macOS; there is no menu bar program on Linux yet (`devtab menubar` says so), so nothing shows them |
| Trash | none yet (probe Д8) | none yet: `file.delete` answers `trash-unavailable`, as on macOS |
| Menu bar program | GPUI (`devtab-menubar`): the menu, Open File and New Scratch… (its window to choose the language) with their system-wide shortcuts, the Settings window | none yet: the crate builds on Linux (its GPUI, tray and AppKit dependencies are macOS's only) into a program that says "only macOS has a menu bar program yet" and exits 1. The window of New Scratch… is GPUI's and gpui-component's and its model (`picker.rs`) has no system in it; what it needs of macOS is in `cocoa.rs`: a non-activating panel over a full-screen application on every space, the display under the pointer, the keyboard given back. On Linux these are for the window manager (X11: `_NET_WM_STATE_ABOVE`, the pointer by `XQueryPointer`; Wayland: a client can ask for neither), not built |
| Its shortcuts' defaults | ⌃⌥⌘O, ⌃⌥⌘N; `menubar.toml` spells them `CmdOrCtrl+Ctrl+Alt+O` | Ctrl+Alt+Super+O, Ctrl+Alt+Super+N, spelled `Ctrl+Alt+Super+O` — the same three keys; no default of GNOME, KDE Plasma, Chrome or the page has them. A value with both `CmdOrCtrl` and `Ctrl` (a Mac's ⌃⌥⌘) names Control twice on Linux and is not used, with the reason (`devtab_companion_api::menubar`) |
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
- **The synced folders** (`Desktop`, `Documents`, `Downloads`, never trusted themselves) are known by their English
  names; a desktop in another language names them otherwise (`~/.config/user-dirs.dirs`).
- **Open With and NoDisplay.** Both desktop entries are `NoDisplay=true` (no menu entry). Whether GNOME's and KDE's
  Open With dialogs still list a `NoDisplay` entry, and how they rank it for `text/plain` without a default, is the
  owner's probe Н8 (`research/open-with.md` §2.3 in the developer documents).
- **Focus on Wayland.** A browser brought forward through `xdg-activation` needs the token the file manager passes;
  whether it reaches an already running Chrome is not checked (Н8).
- **The browser needs the session's display**: devtabd started by `systemd --user` has `DISPLAY` or
  `WAYLAND_DISPLAY` only when the desktop gave them to the user manager (GNOME and KDE do at log-in).

## Building

`cargo build --locked` and `script/check` as on macOS. For arm64 on an x86_64 machine: the Rust target
`aarch64-unknown-linux-gnu` and a cross C compiler and linker (Debian/Ubuntu: `gcc-aarch64-linux-gnu`), then

```sh
CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
cargo build --locked --release --target aarch64-unknown-linux-gnu -p devtabd -p devtab-host -p devtab-cli -p devtab-open
```

The tests that are about one system only are marked with `cfg(target_os = …)` and have a counterpart on the other:
the bundles' `Info.plist` (macOS, `plutil`) and the desktop entries (Linux); the menu bar program's agent (macOS) and
`devtab menubar` refusing (Linux); `sandbox-exec` (macOS) and a seccomp filter (Linux) for a sandboxed helper.
