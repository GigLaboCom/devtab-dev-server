#!/usr/bin/env bash
#
# Development install of the companion for the current user: builds the release binaries (the server is inside
# devtabd, built from its pinned source) and copies them into the companion's state folder. It does not register
# anything with launchd, the browsers or Finder — `devtab init` (with the menu bar program: `devtab menubar on`) and
# `devtab integrate on open-with|url` do that, when you run them.
#
#   packaging/install-dev.sh [--no-build] [--no-menubar] [--dry-run]
#
# A companion that runs is started again after the copy (`devtab stop`, `devtab start`), so the new build runs; one
# that was stopped before stays stopped. On Linux a tray program that runs is started again too (`devtab menubar on`).
#
# --no-menubar leaves the menu bar program out (on Linux its build needs the desktop's development packages:
# docs/linux.md; without them the script says what to install and stops before it builds anything) and takes away
# the one an earlier install put in bin/ (`devtab menubar off`, then the program).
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
# autostart entry ~/.config/autostart/dev.devtab.menubar.desktop after `devtab menubar on`). `devtab init` writes
# the companion's systemd user unit.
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
    -h | --help) sed -n '3,35p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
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
  # Linux: the menu bar program's development packages, before the minutes of the companion's own build (a dry run
  # asks too: it only reads).
  if [[ $menubar -eq 1 ]]; then menubar_build_deps install-dev "packaging/install-dev.sh --no-menubar" || exit 2; fi
  [[ $dry -eq 1 ]] && echo "would use cargo: $cargo ($("$cargo" --version))"
  run cargo build --locked --release --manifest-path "$root/Cargo.toml" -p devtabd -p devtab-host -p devtab-cli \
    -p devtab-open
  if [[ $menubar -eq 1 ]]; then
    # A run of its own: GPUI's features must not reach devtabd (Cargo.toml, `default-members`).
    run cargo build --locked --release --manifest-path "$root/Cargo.toml" -p devtab-menubar
  fi
  # Without the menu bar program its bundle is not assembled either (`devtab-menubar` is not built).
  if [[ $menubar -eq 1 ]]; then
    run cargo run --locked --quiet --manifest-path "$root/Cargo.toml" -p xtask -- assemble-apps --release
  else
    run cargo run --locked --quiet --manifest-path "$root/Cargo.toml" -p xtask -- assemble-apps --release --no-menubar
  fi
fi
# The companion that runs is started again on the new build after the copy, as an installer does with its service and
# packaging/install-dev.ps1 does on Windows: else the old build goes on running until `devtab stop`. One that was
# stopped before (`devtab stop`, the menu bar's Quit) stays stopped. What differs by system is in the functions below.
# macOS: a running program is replaced (a new file under the same name), so it is stopped after the copy, not before:
# a connected page's relay starts the agent again as soon as the companion is gone (devtab-host's kickstart), and
# that start must find the new devtabd. Asked through its socket by this build's devtab (also an install without
# devtab in bin/), stopped and started by the installed one (`devtab stop`, `devtab start`, the service manager).
# Linux: the same, for the same reason (the copy gives the program a new file, the running process keeps the old
# one); the companion is found by its process, and the tray program that runs is started again by `devtab menubar
# on`, as step 2 of `devtab init` starts it again on macOS: `devtab start` starts only one that does not run.
# The devtab of this build, else the installed one (a dry run before the build).
this_devtab() { if [[ -x "$root/target/release/devtab" ]]; then echo "$root/target/release/devtab"; else echo "$bin/devtab"; fi; }
# The process of the program bin/$1 (a path under bin/; the process is named by its last part); empty when none.
# Linux: also once the copy replaced its file under it (its program then reads "... (deleted)"; the folder as the
# system names it, without links). macOS: the program as ps names it, the path it was started by.
program_pid() {
  local real pid exe
  real="$(cd "$bin" 2>/dev/null && pwd -P)" || return 0
  for pid in $(pgrep -x -u "$(id -u)" "${1##*/}" || true); do
    case "$system" in
      linux) exe="$(readlink "/proc/$pid/exe" 2>/dev/null)" || continue ;;
      macos) exe="$(ps -o comm= -p "$pid" 2>/dev/null)" || continue ;;
      *) continue ;;
    esac
    if [[ $exe == "$real/$1" || $exe == "$bin/$1" || $exe == "$real/$1 (deleted)" ]]; then echo "$pid"; return 0; fi
  done
}
# The process of the companion that runs; empty when none. macOS: the one that answers, from `devtab status`
# ("companion 0.1.0 (pid 123, …)"). Linux: the process of bin/devtabd.
companion_pid() {
  case "$system" in
    macos) "$1" status 2>/dev/null | sed -n 's/^companion .*(pid \([0-9]*\),.*/\1/p' ;;
    linux) program_pid devtabd ;;
  esac
}
companion_runs() {
  case "$system" in
    macos | linux) companion_was="$(companion_pid "$(this_devtab)")"; [[ -n $companion_was ]] ;;
    *) return 1 ;;
  esac
}
stop_companion() {
  case "$system" in
    # Its relay may have started the new build already: then `devtab stop` says it still answers, and the start finds
    # it running.
    macos) "$bin/devtab" stop >/dev/null 2>&1 || true ;;
    # The same; one that has not ended 5 seconds later (it does not answer) is stopped by systemd.
    linux)
      "$bin/devtab" stop >/dev/null 2>&1 || true
      local i
      for ((i = 0; i < 50; i++)); do
        kill -0 "$companion_was" 2>/dev/null || return 0
        sleep 0.1
      done
      systemctl --user stop dev.devtab.companion.service 2>/dev/null || true
      ;;
  esac
}
start_companion() {
  case "$system" in
    macos | linux)
      if ! "$bin/devtab" start >/dev/null; then
        echo "install-dev: the companion did not start again: devtab doctor says why" >&2
      elif [[ "$(companion_pid "$bin/devtab")" == "$companion_was" ]]; then
        echo "install-dev: the companion did not stop, it runs the old build: devtab init starts it again" >&2
      else
        echo "The companion runs: started again, on the new build."
      fi
      ;;
  esac
}
# Linux: whether the tray program runs and starts at login (`devtab menubar on` wrote its autostart entry, or the
# systemd user unit of an earlier install). One that its Quit ended does not.
# macOS: step 2 of `devtab init` starts the menu bar program again.
menubar_runs() {
  case "$system" in
    linux)
      [[ $menubar -eq 1 && -n "$(program_pid devtab-menubar)" ]] &&
        [[ -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/dev.devtab.menubar.desktop" ||
          -f "$HOME/.config/autostart/dev.devtab.menubar.desktop" ||
          -f "$HOME/.config/systemd/user/dev.devtab.menubar.service" ]]
      ;;
    *) return 1 ;;
  esac
}
# Linux: the tray program takes the new build: `devtab menubar on` ends it and starts the new one (and moves an
# earlier install's unit to the autostart entry).
restart_menubar() {
  case "$system" in
    linux)
      if "$bin/devtab" menubar on >/dev/null; then
        echo "The tray program runs: started again, on the new build."
      else
        echo "install-dev: the tray program was not started again: devtab menubar on says why" >&2
      fi
      ;;
  esac
}
# --no-menubar over an install with the tray program, as -NoMenubar on Windows. The program an earlier install put in
# bin/ goes, after the copy of the new devtab: `devtab menubar off` of that devtab (its agent: the program ends and
# does not start at login), its process ended when it was started by hand, then the program; before the companion is
# started again, which would start the tray's agent (`devtab start`). Linux: the program is bin/devtab-menubar, its
# agent the systemd user unit. macOS: the program is DevTab.Dev Companion.app in bin/helpers.noindex, its agent the
# launchd agent dev.devtab.menubar; the agent's file alone counts too (an earlier --no-menubar recreated the folder
# without the bundle and left the agent starting a program that is gone).
menubar_app="helpers.noindex/DevTab.Dev Companion.app"
menubar_left() {
  case "$system" in
    linux) [[ $menubar -eq 0 && -e "$bin/devtab-menubar" ]] ;;
    macos)
      [[ $menubar -eq 0 ]] &&
        [[ -e "$bin/$menubar_app" || -e "$HOME/Library/LaunchAgents/dev.devtab.menubar.plist" ]]
      ;;
    *) return 1 ;;
  esac
}
# Ends the process of the program bin/$1 when it still runs: TERM, KILL after 5 seconds.
end_program() {
  local pid i
  pid="$(program_pid "$1")"
  [[ -n $pid ]] || return 0
  kill "$pid" 2>/dev/null || true
  for ((i = 0; i < 50; i++)); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null || true; fi
}
remove_menubar() {
  case "$system" in
    linux)
      "$bin/devtab" menubar off >/dev/null ||
        echo "install-dev: devtab menubar off did not turn the tray program's unit off; its file goes all the same" >&2
      end_program devtab-menubar
      rm -f "$bin/devtab-menubar"
      echo "The tray program of the earlier install is gone: its unit is off, its file removed."
      ;;
    macos)
      "$bin/devtab" menubar off >/dev/null ||
        echo "install-dev: devtab menubar off did not turn the menu bar program's agent off; its bundle goes all" \
          "the same" >&2
      end_program "$menubar_app/Contents/MacOS/devtab-menubar"
      rm -rf "${bin:?}/$menubar_app"
      echo "The menu bar program of the earlier install is gone: its launchd agent is off, its bundle removed."
      ;;
  esac
}
companion_ran=0
companion_runs && companion_ran=1
menubar_ran=0
menubar_runs && menubar_ran=1

run mkdir -p "$bin" "$(dirname "$link")"
run chmod 700 "$state"
for name in devtabd devtab-host devtab devtab-open; do
  run install -m 0755 "$root/target/release/$name" "$bin/$name"
done
# On Linux the menu bar program is a bare program (on macOS it is in its bundle, below); with --no-menubar the one an
# earlier install put there goes (on macOS before helpers.noindex is made again without it).
if [[ $system == linux && $menubar -eq 1 ]]; then
  run install -m 0755 "$root/target/release/devtab-menubar" "$bin/devtab-menubar"
elif menubar_left; then
  if [[ $dry -eq 1 && $system == macos ]]; then
    echo "would run: devtab menubar off, end DevTab.Dev Companion.app if it runs, remove it" \
      "(--no-menubar over an install with the menu bar program)"
  elif [[ $dry -eq 1 ]]; then
    echo "would run: devtab menubar off, end bin/devtab-menubar if it runs, remove it" \
      "(--no-menubar over an install with the tray program)"
  else
    remove_menubar
  fi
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
if [[ $companion_ran -eq 1 ]]; then
  if [[ $dry -eq 1 ]]; then
    echo "would run: devtab stop, devtab start (the companion runs: the new build takes over)"
  else
    stop_companion
    start_companion
  fi
fi
if [[ $menubar_ran -eq 1 ]]; then
  if [[ $dry -eq 1 ]]; then
    echo "would run: devtab menubar on (the tray program runs: the new build takes over)"
  else
    restart_menubar
  fi
fi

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
if [[ $menubar -eq 1 && $system == macos ]]; then
  echo "The menu bar's icon is a step of devtab init; after an update, devtab menubar on starts the new one."
elif [[ $menubar -eq 1 ]]; then
  echo "The tray's icon is a step of devtab init."
fi
