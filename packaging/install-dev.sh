#!/usr/bin/env bash
#
# Development install of the companion for the current user: builds the release binaries (the server is inside
# devtabd, built from its pinned source) and copies them into the companion's state folder. It does not register
# anything with launchd, the browsers or Finder — `devtab init` (with the menu bar program: `devtab menubar on`) and
# `devtab integrate on open-with|url` do that, when you run them.
#
#   packaging/install-dev.sh [--no-build] [--no-menubar] [--dry-run]
#
# --no-menubar leaves the menu bar program out (on Linux its build needs the desktop's development packages:
# docs/linux.md).
#
# cargo is taken from PATH, else from $CARGO_HOME/bin, else from ~/.cargo/bin.
#
# Writes (all derived from $HOME):
#   ~/Library/Application Support/DevTab.Dev/bin/{devtabd,devtab-host,devtab,devtab-open}
#   ~/Library/Application Support/DevTab.Dev/bin/devtab-git -> devtab (the second name of devtab: the git of the
#     server inside devtabd, `[server] git`, `devtab server git`)
#   ~/Library/Application Support/DevTab.Dev/bin/helpers.noindex/DevTab.Dev Open.app and DevTab.Dev Link.app (the
#     helpers of "Open With" and of links, not registered; Spotlight does not index a .noindex folder) and
#     DevTab.Dev Companion.app (the menu bar program, started by its launchd agent after `devtab menubar on`)
#   ~/Library/Application Support/DevTab.Dev/bin/licenses/openidea-server/{LICENSE,NOTICE,THIRD_PARTY_LICENSES.md}
#     (the licence and notices of the server inside devtabd)
#   ~/.local/bin/devtab -> the devtab above
#
# On Linux the state folder is ~/.local/share/devtab, the helpers are bin/helpers/dev.devtab.open and
# bin/helpers/dev.devtab.link (each a folder with its desktop entry, the helper and its icon; nothing reads them
# there before `devtab integrate on`), and the menu bar program is bin/devtab-menubar (its tray icon, started by its
# systemd user unit after `devtab menubar on`). `devtab init` writes the systemd user units.
# Undo: packaging/uninstall-dev.sh

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
build=1
menubar=1
dry=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) build=0; shift ;;
    --no-menubar) menubar=0; shift ;;
    --dry-run) dry=1; shift ;;
    -h | --help) sed -n '3,30p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "install-dev: unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ -n "${HOME:-}" && "$HOME" == /* ]] || { echo "install-dev: HOME must be an absolute path" >&2; exit 2; }
# rustup takes the toolchain from the current folder (rust-toolchain.toml), not from --manifest-path: run from the
# repository's root, so cargo is the pinned version wherever the script is started from.
cd "$root"

case "$(uname -s)" in
  Darwin) system=macos; state="$HOME/Library/Application Support/DevTab.Dev" ;;
  Linux) system=linux; state="$HOME/.local/share/devtab" ;;
  *) echo "install-dev: the companion is built for macOS and Linux" >&2; exit 2 ;;
esac
bin="$state/bin"
link="$HOME/.local/bin/devtab"
run() { if [[ $dry -eq 1 ]]; then echo "would run: $*"; else "$@"; fi; }

if [[ $build -eq 1 ]]; then
  # cargo from PATH, $CARGO_HOME/bin or ~/.cargo/bin: a shell without the profile has no rustup folder on PATH.
  # shellcheck source=../script/lib.sh
  source "$root/script/lib.sh"
  find_cargo install-dev || exit 2
  [[ $dry -eq 1 ]] && echo "would use cargo: $cargo ($("$cargo" --version))"
  run cargo build --locked --release --manifest-path "$root/Cargo.toml" -p devtabd -p devtab-host -p devtab-cli \
    -p devtab-open
  if [[ $menubar -eq 1 ]]; then
    # A run of its own: GPUI's features must not reach devtabd (Cargo.toml, `default-members`).
    run cargo build --locked --release --manifest-path "$root/Cargo.toml" -p devtab-menubar
  fi
  run cargo run --locked --quiet --manifest-path "$root/Cargo.toml" -p xtask -- assemble-apps --release
fi
run mkdir -p "$bin" "$(dirname "$link")"
run chmod 700 "$state"
for name in devtabd devtab-host devtab devtab-open; do
  run install -m 0755 "$root/target/release/$name" "$bin/$name"
done
# On Linux the menu bar program is a bare program (on macOS it is in its bundle, below).
if [[ $system == linux && $menubar -eq 1 ]]; then
  run install -m 0755 "$root/target/release/devtab-menubar" "$bin/devtab-menubar"
fi
# The server's git goes through devtab, started by this name (relative: it stays right if the folder moves).
run ln -sfn devtab "$bin/devtab-git"
if [[ $system == macos ]]; then
  run rm -rf "$bin/helpers.noindex"
  run mkdir -p "$bin/helpers.noindex"
  run cp -R "$root/target/release/helpers.noindex/DevTab.Dev Open.app" "$bin/helpers.noindex/"
  run cp -R "$root/target/release/helpers.noindex/DevTab.Dev Link.app" "$bin/helpers.noindex/"
  [[ $menubar -eq 1 ]] && run cp -R "$root/target/release/helpers.noindex/DevTab.Dev Companion.app" "$bin/helpers.noindex/"
else
  run rm -rf "$bin/helpers"
  run mkdir -p "$bin/helpers"
  run cp -R "$root/target/release/helpers/dev.devtab.open" "$bin/helpers/"
  run cp -R "$root/target/release/helpers/dev.devtab.link" "$bin/helpers/"
fi
run mkdir -p "$bin/licenses/openidea-server"
for name in LICENSE NOTICE THIRD_PARTY_LICENSES.md; do
  run install -m 0644 "$root/licenses/openidea-server/$name" "$bin/licenses/openidea-server/$name"
done
# A server binary that an earlier install put here is no longer used.
run rm -f "$bin/openidea-server"
run ln -sfn "$bin/devtab" "$link"

echo
echo "Installed into $bin (and $link)."
echo "Next, once: devtab init --extension-id <id of the development extension, from chrome://extensions>"
echo "(If ~/.local/bin is not on your PATH, run $link instead of devtab.)"
if [[ $system == macos ]]; then
  echo "Finder's Open With, when you want it: devtab integrate on open-with"
else
  echo "The file manager's Open With, when you want it: devtab integrate on open-with"
fi
echo "Links devtab://file/…, when you want them: devtab integrate on url"
if [[ $menubar -eq 1 ]]; then
  echo "The menu bar's icon (on Linux: the tray's) is a step of devtab init; after an update, devtab menubar on starts"
  echo "the new one."
fi
