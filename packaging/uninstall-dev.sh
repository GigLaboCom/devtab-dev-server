#!/usr/bin/env bash
#
# Removes a development install: takes DevTab.Dev out of Finder's Open With and stops links devtab://
# (`devtab integrate off all`), takes the icon out of the menu bar (`devtab menubar off`), stops the companion,
# removes the browser host manifests, unloads and removes the launchd agents (Linux: the systemd user units, and the
# tray's autostart entry ~/.config/autostart/dev.devtab.menubar.desktop), the binaries and the devtab link. The state — projects, the server's local history, the journal and logs — stays unless
# --purge.
#
#   packaging/uninstall-dev.sh [--purge] [--dry-run]

set -euo pipefail

purge=0
dry=0
for arg in "$@"; do
  case "$arg" in
    --purge) purge=1 ;;
    --dry-run) dry=1 ;;
    -h | --help) sed -n '3,8p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "uninstall-dev: unknown argument $arg" >&2; exit 2 ;;
  esac
done
[[ -n "${HOME:-}" && "$HOME" == /* ]] || { echo "uninstall-dev: HOME must be an absolute path" >&2; exit 2; }

case "$(uname -s)" in
  Linux)
    system=linux
    state="$HOME/.local/share/devtab"
    unit="$HOME/.config/systemd/user/dev.devtab.companion.service"
    menubar_unit="$HOME/.config/systemd/user/dev.devtab.menubar.service"
    menubar_desktop="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/dev.devtab.menubar.desktop"
    [[ "${XDG_CONFIG_HOME:-}" == /* ]] || menubar_desktop="$HOME/.config/autostart/dev.devtab.menubar.desktop"
    ;;
  *) system=macos; state="$HOME/Library/Application Support/DevTab.Dev" ;;
esac
bin="$state/bin"
plist="$HOME/Library/LaunchAgents/dev.devtab.companion.plist"
menubar_plist="$HOME/Library/LaunchAgents/dev.devtab.menubar.plist"
link="$HOME/.local/bin/devtab"
label="gui/$(id -u)/dev.devtab.companion"
menubar_label="gui/$(id -u)/dev.devtab.menubar"
run() { if [[ $dry -eq 1 ]]; then echo "would run: $*"; else "$@"; fi; }

if [[ -x "$bin/devtab" ]]; then
  run "$bin/devtab" integrate off all || true
  run "$bin/devtab" menubar off || true
  run "$bin/devtab" stop || true
  run "$bin/devtab" install-host --remove || true
fi
# Also without devtab (an older install, a half-removed one): on Linux the menu bar's autostart entry and running
# program, the unit of an earlier install, then the companion's unit.
if [[ $system == linux ]]; then
  [[ -f "$menubar_desktop" ]] && run rm -f "$menubar_desktop"
  if pgrep -x -u "$(id -u)" devtab-menubar >/dev/null 2>&1; then
    run pkill -x -u "$(id -u)" devtab-menubar || true
  fi
  for name in dev.devtab.menubar dev.devtab.companion; do
    if systemctl --user is-enabled --quiet "$name.service" 2>/dev/null; then
      run systemctl --user disable --now "$name.service" || true
    fi
  done
  if [[ -f "$unit" || -f "$menubar_unit" ]]; then
    run rm -f "$unit" "$menubar_unit"
    run systemctl --user daemon-reload || true
  fi
# On macOS the menu bar's agent, then the companion's.
elif launchctl print "$menubar_label" >/dev/null 2>&1; then
  run launchctl bootout "$menubar_label" || true
fi
if [[ $system == macos ]]; then
  [[ -f "$menubar_plist" ]] && run rm -f "$menubar_plist"
  # Start at login turned off (`launchctl disable`) is kept by launchd past the agent: cleared.
  if launchctl print-disabled "gui/$(id -u)" 2>/dev/null | grep -q '"dev.devtab.menubar" => \(disabled\|true\)'; then
    run launchctl enable "$menubar_label" || true
  fi
  if launchctl print "$label" >/dev/null 2>&1; then
    run launchctl bootout "$label" || true
  fi
  [[ -f "$plist" ]] && run rm -f "$plist"
fi
if [[ -L "$link" && "$(readlink "$link")" == "$bin/devtab" ]]; then
  run rm -f "$link"
fi
[[ -d "$bin" ]] && run rm -rf "$bin"
if [[ $purge -eq 1 ]]; then
  run rm -rf "$state"
  echo "Removed the companion and its state."
else
  echo "Removed the companion. Its state stays in $state (projects, local history, journal);"
  echo "delete that folder, or run this script with --purge, to remove it too."
fi
