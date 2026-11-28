#!/usr/bin/env bash
#
# Development install of the companion for the current user: builds the release binaries, checks the server
# binary against its pin, and copies everything into the companion's state folder. It does not register
# anything with launchd, the browsers or Finder — `devtab init` and `devtab integrate on open-with|url` do that, when
# you run them.
#
#   packaging/install-dev.sh --server <path to openidea-server> [--no-build] [--dry-run]
#
# Writes (all derived from $HOME):
#   ~/Library/Application Support/DevTab.Dev/bin/{devtabd,devtab-host,devtab,devtab-open,openidea-server}
#   ~/Library/Application Support/DevTab.Dev/bin/helpers.noindex/DevTab.Dev Open.app and DevTab.Dev Link.app (the
#     helpers of "Open With" and of links, not registered; Spotlight does not index a .noindex folder)
#   ~/.local/bin/devtab -> the devtab above
# Undo: packaging/uninstall-dev.sh

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
server=""
build=1
dry=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --server) server="${2:?--server needs a path}"; shift 2 ;;
    --no-build) build=0; shift ;;
    --dry-run) dry=1; shift ;;
    -h | --help) sed -n '3,15p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "install-dev: unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ -n "$server" ]] || { echo "install-dev: --server <path to the pinned openidea-server> is required" >&2; exit 2; }
[[ -n "${HOME:-}" && "$HOME" == /* ]] || { echo "install-dev: HOME must be an absolute path" >&2; exit 2; }

state="$HOME/Library/Application Support/DevTab.Dev"
bin="$state/bin"
link="$HOME/.local/bin/devtab"
# This machine's entry of the pin: [targets.<os>-<arch>] as Rust names them (macos-aarch64).
target="$(uname -s | tr '[:upper:]' '[:lower:]' | sed 's/^darwin$/macos/')-$(uname -m | sed 's/^arm64$/aarch64/')"
want="$(awk -v t="[targets.$target]" '$0 == t { in_t = 1; next } /^\[/ { in_t = 0 } in_t && /^binary_sha256 = / { gsub(/"/, "", $3); print $3 }' "$root/pins/openidea-server.toml")"
[[ -n "$want" ]] || { echo "install-dev: pins/openidea-server.toml pins no server for $target" >&2; exit 1; }
have="$(shasum -a 256 "$server" | cut -d' ' -f1)"
if [[ "$have" != "$want" ]]; then
  echo "install-dev: $server has SHA-256 $have; pins/openidea-server.toml says $want" >&2
  exit 1
fi
run() { if [[ $dry -eq 1 ]]; then echo "would run: $*"; else "$@"; fi; }

if [[ $build -eq 1 ]]; then
  run cargo build --locked --release --manifest-path "$root/Cargo.toml" -p devtabd -p devtab-host -p devtab-cli \
    -p devtab-open
  run cargo run --locked --quiet --manifest-path "$root/Cargo.toml" -p xtask -- assemble-apps --release
fi
run mkdir -p "$bin" "$(dirname "$link")"
run chmod 700 "$state"
for name in devtabd devtab-host devtab devtab-open; do
  run install -m 0755 "$root/target/release/$name" "$bin/$name"
done
run rm -rf "$bin/helpers.noindex"
run mkdir -p "$bin/helpers.noindex"
run cp -R "$root/target/release/helpers.noindex/DevTab.Dev Open.app" "$bin/helpers.noindex/"
run cp -R "$root/target/release/helpers.noindex/DevTab.Dev Link.app" "$bin/helpers.noindex/"
run install -m 0755 "$server" "$bin/openidea-server"
run ln -sfn "$bin/devtab" "$link"

echo
echo "Installed into $bin (and $link)."
echo "Next, once: devtab init --extension-id <id of the development extension, from chrome://extensions>"
echo "(If ~/.local/bin is not on your PATH, run $link instead of devtab.)"
echo "Finder's Open With, when you want it: devtab integrate on open-with"
echo "Links devtab://file/…, when you want them: devtab integrate on url"
