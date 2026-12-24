#!/usr/bin/env bash
#
# Tries a release's install script with its real archive on this machine, as the release workflow's job `install-smoke`
# and a macOS build made elsewhere (scripts/release/macos/build.sh) both do:
#
#   scripts/release/install/smoke.sh <folder> --version <version> [--system macos-x86_64]
#
#   <folder>   holds install.sh, as render.sh wrote it, and the archives it names
#   --system   the system to install as, when it is not this machine's own: a Mac with Apple silicon also tries the
#              x86_64 archive, whose programs Rosetta runs
#
# It installs into an empty home folder of its own, twice (the second time over the first, which must stay as
# bin.previous), runs `devtab --version`, looks that the PATH line is there once, then `devtab uninstall`, which must
# leave neither the programs, the link nor the line.
#
# A companion already installed here is not touched. Another home folder alone would not do: `devtab uninstall` asks
# launchd or systemd about its agents by their names, which are the same in every home, and would stop the running
# ones. So stand-ins of launchctl, systemctl, pgrep and pkill come first on PATH: they answer that nothing is loaded
# or running, and write down what they were asked. Anything asked beyond a question, and Linux's end of a menu bar
# program that is not there, fails the trial.
#
# Prints one line: `native`, or `rosetta` when the programs ran under Rosetta.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
[[ $# -ge 1 && -d $1 ]] || { echo "usage: smoke.sh <folder> --version <version> [--system <system>]" >&2; exit 2; }
from="$(cd "$1" && pwd -P)"
shift
version='' as=''
while [[ $# -ge 2 ]]; do
  case "$1" in
    --version) version="$2" ;;
    --system) as="$2" ;;
    *) die "unknown argument $1" ;;
  esac
  shift 2
done
[[ $# -eq 0 ]] || die "unknown argument $1"
is_release_version "$version" || die "--version is a release's version"
[[ -f $from/install.sh ]] || die "no install.sh in $from"

case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) die "the install script is for macOS and Linux" ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) here="$os-arm64" ;;
  *) here="$os-x86_64" ;;
esac
# A shell under Rosetta says x86_64 on Apple silicon.
if [[ $here == macos-x86_64 && "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null || true)" == 1 ]]; then
  here=macos-arm64
fi
as="${as:-$here}"
how=native
if [[ $as != "$here" ]]; then
  [[ $here == macos-arm64 && $as == macos-x86_64 ]] || die "$here cannot run the programs of $as"
  /usr/bin/arch -x86_64 /usr/bin/true 2>/dev/null || die "Rosetta is not installed (softwareupdate --install-rosetta)"
  how=rosetta
fi

make_scratch
scratch="$(cd "$scratch" && pwd -P)"
home="$scratch/home" stubs="$scratch/stand-ins" asked="$scratch/asked"
mkdir -p "$home" "$stubs" "$scratch/tmp"
: >"$asked"
for tool in launchctl systemctl pgrep pkill; do
  # Every question gets a no: nothing is loaded, nothing runs.
  printf '#!/bin/sh\nprintf "%%s\\n" "%s $*" >>"%s"\nexit 1\n' "$tool" "$asked" >"$stubs/$tool"
done
if [[ $how == rosetta ]]; then
  # What a Mac with an Intel processor answers.
  # shellcheck disable=SC2016 # the stand-in's own words
  printf '#!/bin/sh\ncase "$1" in -s) echo Darwin ;; -m) echo x86_64 ;; *) exit 1 ;; esac\n' >"$stubs/uname"
  printf '#!/bin/sh\nexit 1\n' >"$stubs/sysctl"
fi
chmod 755 "$stubs"/*
base="$stubs:/usr/bin:/bin:/usr/sbin:/sbin"
case "$os" in
  macos) state="$home/Library/Application Support/DevTab.Dev" rc="$home/.bash_profile" ;;
  linux) state="$home/.local/share/devtab" rc="$home/.bashrc" ;;
esac
link="$home/.local/bin/devtab"

clean() { env -i HOME="$home" PATH="$base" TMPDIR="$scratch/tmp" SHELL=/bin/bash "$@"; }
install() { clean DEVTAB_INSTALL_FROM="$from" sh "$from/install.sh" --no-init >&2; }
lines() { grep -c '# DevTab.Dev$' "$rc" 2>/dev/null || true; }
says_version() {
  local said
  said="$(clean "$link" --version)" || die "$1 devtab --version failed"
  [[ $said == "devtab $version" ]] || die "$1 devtab --version says '$said', not 'devtab $version'"
}

install || die "the install script failed"
[[ -L $link ]] || die "no ~/.local/bin/devtab after the install"
says_version "after the install"
[[ $(lines) -eq 1 ]] || die "the startup file does not have the PATH line once"
install || die "the install script failed over an installed companion"
says_version "after a second install"
[[ -d $state/bin.previous ]] || die "a second install kept no bin.previous"
[[ $(lines) -eq 1 ]] || die "a second install added the PATH line again"
clean "$link" uninstall >&2 || die "devtab uninstall failed"
[[ ! -e $link && ! -L $link ]] || die "devtab uninstall left ~/.local/bin/devtab"
[[ ! -e $state/bin ]] || die "devtab uninstall left the programs"
[[ $(lines) -eq 0 ]] || die "devtab uninstall left the PATH line"
if other="$(grep -Ev '^(launchctl (print|print-disabled) |systemctl --user is-enabled |pgrep |pkill -x )' "$asked")"; then
  die "devtab uninstall asked the system for more than what is there: $(head -n 1 <<<"$other")"
fi
echo "smoke: $as: installed, installed again, removed ($how)" >&2
echo "$how"
