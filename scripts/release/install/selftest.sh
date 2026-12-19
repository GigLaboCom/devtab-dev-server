#!/usr/bin/env bash
#
# Runs the install script on this machine against stand-ins and checks what it does, and that each refusal refuses:
#
#   scripts/release/install/selftest.sh
#
#   - shellcheck of packaging/install.sh.in and of these scripts, when shellcheck is here (DEVTAB_SHELLCHECK=required:
#     its absence fails);
#   - render.sh writes the script from small stand-in archives of each system, and refuses a wrong version, a source
#     that is not https and a folder without archives; the template itself refuses to run;
#   - under each shell found — sh, bash --posix and dash — and also read from standard input as `curl | sh` gives it,
#     always with --no-init: a first install (bin/, its version mark, ~/.local/bin/devtab, the PATH line in the
#     startup file of zsh, bash on macOS and on Linux, fish, another shell, ZDOTDIR) and a second one (bin.previous,
#     the line still once); --no-modify-path, DEVTAB_NO_MODIFY_PATH=1 and a PATH that has ~/.local/bin leave the
#     startup files alone; --dry-run changes nothing; Rosetta takes arm64; an archive whose SHA-256 differs, an
#     unknown system or processor, Windows, glibc older than 2.39 and musl are refused with nothing changed; a wrong
#     option or extension id is a wrong use.
#
# Every run of the script has a home folder of its own under a temporary folder, removed at the end, and an
# environment of its own (`env -i`): nothing reaches the real home folder, the network, launchd or systemd. The
# system is told by stand-ins of uname, sysctl and ldd where a check needs another one than this machine's.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
root="$(cd "$here/../../.." && pwd -P)"
template="$root/packaging/install.sh.in"
work="$(mktemp -d "${TMPDIR:-/tmp}/devtab-install-selftest.XXXXXX")"
work="$(cd "$work" && pwd -P)"
trap 'rm -rf "$work"' EXIT

checks=0
ok() {
  checks=$((checks + 1))
}
bad() {
  echo "selftest: FAILED: $*" >&2
  if [[ -f $work/out ]]; then
    echo "--- output:" >&2
    cat "$work/out" >&2
  fi
  exit 1
}

# ---- shellcheck ----
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck -s sh "$template" || bad "shellcheck of packaging/install.sh.in"
  shellcheck "$here/render.sh" "$here/selftest.sh" || bad "shellcheck of scripts/release/install/"
  echo "selftest: shellcheck passed"
elif [[ ${DEVTAB_SHELLCHECK:-} == required ]]; then
  bad "shellcheck is not on PATH, and DEVTAB_SHELLCHECK=required"
else
  echo "selftest: shellcheck SKIPPED, not on this machine"
fi

# ---- the stand-in archives and the rendered script ----
version=9.8.7
source=https://github.com/owner/devtab-dev-server
archives="$work/archives"
mkdir -p "$archives"
for target in macos-arm64 macos-x86_64 linux-x86_64 linux-arm64; do
  name="devtab-$version-$target"
  mkdir -p "$work/pack/$name/bin"
  # shellcheck disable=SC2016 # the stand-in's own words
  printf '#!/bin/sh\ncase "$1" in --version) echo "devtab %s" ;; *) echo "stand-in devtab (%s): $*" ;; esac\n' \
    "$version" "$target" >"$work/pack/$name/bin/devtab"
  for program in devtabd devtab-host devtab-open; do
    printf '#!/bin/sh\nexit 0\n' >"$work/pack/$name/bin/$program"
  done
  chmod 755 "$work/pack/$name/bin/"*
  ln -s devtab "$work/pack/$name/bin/devtab-git"
  echo "licence" >"$work/pack/$name/LICENSE.md"
  tar -C "$work/pack" -czf "$archives/$name.tar.gz" "$name"
done

render="$here/render.sh"
"$render" --version "$version" --source "$source" --site https://devtab.dev --archives "$archives" >"$work/out" 2>&1 ||
  bad "render.sh failed"
script="$archives/install.sh"
[[ -f $script ]] || bad "render.sh wrote no $script"
grep -qF "version='$version'" "$script" || bad "the script does not hold its version"
grep -qF "download='$source/releases/download/v$version'" "$script" || bad "the script does not hold its address"
grep -qF "install_page='https://devtab.dev/docs/companion/install/'" "$script" || bad "the script does not name the page"
sum="$(sha256sum "$archives/devtab-$version-linux-x86_64.tar.gz" 2>/dev/null || shasum -a 256 "$archives/devtab-$version-linux-x86_64.tar.gz")"
grep -qF "linux-x86_64) echo '${sum%% *}'" "$script" || bad "the script does not hold the archive's SHA-256"
if grep -qE '@[A-Z0-9_]+@' "$script"; then bad "the script keeps a placeholder"; fi
ok

refuses_render() {
  local said="$1"
  shift
  if "$render" "$@" >"$work/out" 2>&1; then bad "render.sh should refuse ($said): $*"; fi
  grep -qF -- "$said" "$work/out" || bad "render.sh refused without saying \"$said\": $*"
  ok
}
refuses_render "--version is" --version 1.2 --source "$source" --archives "$archives" --out "$work/x.sh"
refuses_render "--source is" --version "$version" --source http://github.com/o/n --archives "$archives" --out "$work/x.sh"
refuses_render "--source is" --version "$version" --source "https://github.com/o/n?x=1" --archives "$archives" --out "$work/x.sh"
mkdir -p "$work/empty"
refuses_render "no archive" --version "$version" --source "$source" --archives "$work/empty"

# A copy whose linux-x86_64 archive is not the one the script names.
tampered="$work/tampered"
cp -R "$archives" "$tampered"
echo "other bytes" >>"$tampered/devtab-$version-linux-x86_64.tar.gz"

# ---- stand-ins of the system ----
stubs="$work/stubs"
mkdir -p "$stubs"
cat >"$stubs/uname" <<'EOF'
#!/bin/sh
case "$1" in
  -s) echo "${FAKE_SYSTEM:?}" ;;
  -m) echo "${FAKE_MACHINE:?}" ;;
  *) exit 1 ;;
esac
EOF
cat >"$stubs/sysctl" <<'EOF'
#!/bin/sh
[ -n "${FAKE_ARM64:-}" ] || exit 1
echo "$FAKE_ARM64"
EOF
cat >"$stubs/ldd" <<'EOF'
#!/bin/sh
case "${FAKE_LDD:-glibc 2.39}" in
  musl) echo "musl libc (x86_64)" >&2; echo "Version 1.2.4" >&2; exit 1 ;;
  glibc\ *) echo "ldd (GNU libc) ${FAKE_LDD#glibc }" ;;
esac
EOF
chmod 755 "$stubs/"*
base_path="/usr/bin:/bin:/usr/sbin:/sbin"

shells=("sh")
shells+=("bash --posix")
if command -v dash >/dev/null 2>&1; then shells+=("dash"); fi

n=0
# A new, empty home folder: $home.
new_home() {
  n=$((n + 1))
  home="$work/home-$n"
  mkdir -p "$home"
}
# Runs the script under $shell in $home with only the variables given: run <system> <machine> [VAR=value...] -- args.
# <system> "real" runs it with this machine's uname.
run() {
  local system="$1" machine="$2" path="$stubs:$base_path"
  shift 2
  local vars=()
  while [[ $# -gt 0 && $1 != -- ]]; do
    vars+=("$1")
    shift
  done
  shift
  [[ $system == real ]] && path="$base_path"
  env -i HOME="$home" PATH="$path" TMPDIR="$work" FAKE_SYSTEM="$system" FAKE_MACHINE="$machine" \
    DEVTAB_INSTALL_FROM="$archives" ${vars[@]+"${vars[@]}"} "${shell_cmd[@]}" "$script" "$@" >"$work/out" 2>&1
}
# Runs it and expects it to fail with exit code $1 and say $2: refuses <code> <said> <system> <machine> ... -- args.
refuses() {
  local code="$1" said="$2" status=0
  shift 2
  run "$@" || status=$?
  [[ $status -eq $code ]] || bad "$shell: exit $status, not $code: $*"
  grep -qF -- "$said" "$work/out" || bad "$shell: refused without saying \"$said\": $*"
}
untouched() {
  local left
  left="$(find "$home" -mindepth 1 | head -n 5)"
  [[ -z $left ]] || bad "$shell: the home folder is not empty after $1: $left"
}
mac_state() { echo "$home/Library/Application Support/DevTab.Dev"; }
linux_state() { echo "$home/.local/share/devtab"; }
line_count() {
  local count
  count="$(grep -cxF -- "$2" "$1" 2>/dev/null)" || true
  echo "${count:-0}"
}
# shellcheck disable=SC2016 # the lines as the script writes them
sh_line='export PATH="$HOME/.local/bin:$PATH" # DevTab.Dev'
# shellcheck disable=SC2016
fish_line='contains -- $HOME/.local/bin $PATH; or set -gx PATH $HOME/.local/bin $PATH # DevTab.Dev'

for shell in "${shells[@]}"; do
  read -r -a shell_cmd <<<"$shell"
  # A first install on macOS with zsh, then a second.
  new_home
  run Darwin arm64 SHELL=/bin/zsh -- --no-init || bad "$shell: the first install failed"
  state="$(mac_state)"
  [[ -f $state/bin/devtab && -f $state/bin/devtabd && -L $state/bin/devtab-git ]] || bad "$shell: bin/ is not in place"
  [[ "$(cat "$state/bin/.devtab-version")" == "$version" ]] || bad "$shell: bin/.devtab-version is not $version"
  [[ -n "$(find "$state" -maxdepth 0 -perm 700)" ]] || bad "$shell: the state folder is not 0700"
  [[ -L $home/.local/bin/devtab && "$(readlink "$home/.local/bin/devtab")" == "$state/bin/devtab" ]] ||
    bad "$shell: ~/.local/bin/devtab does not link to bin/devtab"
  [[ "$("$home/.local/bin/devtab" --version)" == "devtab $version" ]] || bad "$shell: devtab --version through the link"
  [[ "$(line_count "$home/.zshrc" "$sh_line")" -eq 1 ]] || bad "$shell: ~/.zshrc does not have the line once"
  grep -qF "Set it up once with: devtab init" "$work/out" || bad "$shell: --no-init does not say to run devtab init"
  grep -qF "To remove it: devtab uninstall" "$work/out" || bad "$shell: no word of devtab uninstall"
  [[ ! -e $state/bin.previous && ! -e $state/bin.new ]] || bad "$shell: a first install left bin.previous or bin.new"
  ok
  run Darwin arm64 SHELL=/bin/zsh -- --no-init || bad "$shell: the second install failed"
  [[ "$(cat "$state/bin.previous/.devtab-version")" == "$version" ]] || bad "$shell: the second install kept no bin.previous"
  [[ -f $state/bin/devtab && ! -e $state/bin.new ]] || bad "$shell: the second install left no bin/ or a bin.new"
  [[ "$(line_count "$home/.zshrc" "$sh_line")" -eq 1 ]] || bad "$shell: a second install added the line again"
  grep -qF "has the line already" "$work/out" || bad "$shell: the second install did not say the line is there"
  [[ "$("$home/.local/bin/devtab" --version)" == "devtab $version" ]] || bad "$shell: the link after a second install"
  ok

  # Read from standard input, as `curl … | sh` runs it.
  new_home
  env -i HOME="$home" PATH="$stubs:$base_path" TMPDIR="$work" FAKE_SYSTEM=Darwin FAKE_MACHINE=arm64 SHELL=/bin/zsh \
    DEVTAB_INSTALL_FROM="$archives" "${shell_cmd[@]}" -s -- --no-init <"$script" >"$work/out" 2>&1 ||
    bad "$shell: the script read from standard input failed"
  [[ -f "$(mac_state)/bin/devtab" && "$(line_count "$home/.zshrc" "$sh_line")" -eq 1 ]] ||
    bad "$shell: the script read from standard input did not install"
  ok

  # This machine as it is, with its own uname, sysctl and C library.
  new_home
  run real real SHELL=/bin/zsh -- --no-init || bad "$shell: the install on this machine as it is failed"
  [[ "$("$home/.local/bin/devtab" --version)" == "devtab $version" ]] || bad "$shell: devtab on this machine as it is"
  ok

  # The startup file of each shell.
  new_home
  run Darwin arm64 SHELL=/bin/bash -- --no-init || bad "$shell: bash on macOS"
  [[ "$(line_count "$home/.bash_profile" "$sh_line")" -eq 1 ]] || bad "$shell: bash on macOS: not ~/.bash_profile"
  new_home
  echo "# mine" >"$home/.profile"
  run Darwin arm64 SHELL=/bin/bash -- --no-init || bad "$shell: bash on macOS with ~/.profile"
  [[ ! -e $home/.bash_profile && "$(line_count "$home/.profile" "$sh_line")" -eq 1 ]] ||
    bad "$shell: bash on macOS with only ~/.profile: a ~/.bash_profile would hide it"
  [[ "$(head -n 1 "$home/.profile")" == "# mine" ]] || bad "$shell: ~/.profile lost its own line"
  new_home
  run Linux x86_64 SHELL=/usr/bin/bash -- --no-init || bad "$shell: bash on Linux"
  [[ "$(line_count "$home/.bashrc" "$sh_line")" -eq 1 ]] || bad "$shell: bash on Linux: not ~/.bashrc"
  [[ -f "$(linux_state)/bin/devtab" ]] || bad "$shell: Linux: not in ~/.local/share/devtab/bin"
  new_home
  run Linux arm64 SHELL=/usr/bin/fish -- --no-init || bad "$shell: fish"
  [[ "$(line_count "$home/.config/fish/conf.d/devtab.fish" "$fish_line")" -eq 1 ]] || bad "$shell: fish: no conf.d/devtab.fish"
  new_home
  run Linux x86_64 SHELL=/bin/ksh -- --no-init || bad "$shell: another shell"
  [[ "$(line_count "$home/.profile" "$sh_line")" -eq 1 ]] || bad "$shell: another shell: not ~/.profile"
  new_home
  printf 'no newline at the end' >"$home/.zshrc"
  run Darwin arm64 SHELL=/bin/zsh -- --no-init || bad "$shell: zsh with a last line without a newline"
  [[ "$(line_count "$home/.zshrc" "$sh_line")" -eq 1 && "$(head -n 1 "$home/.zshrc")" == "no newline at the end" ]] ||
    bad "$shell: the line was glued to the file's last line"
  new_home
  mkdir -p "$home/.config/zsh"
  run Darwin arm64 SHELL=/bin/zsh ZDOTDIR="$home/.config/zsh" -- --no-init || bad "$shell: ZDOTDIR"
  [[ "$(line_count "$home/.config/zsh/.zshrc" "$sh_line")" -eq 1 && ! -e $home/.zshrc ]] || bad "$shell: ZDOTDIR not taken"
  ok

  # PATH left alone.
  new_home
  run Darwin arm64 SHELL=/bin/zsh -- --no-init --no-modify-path || bad "$shell: --no-modify-path"
  [[ ! -e $home/.zshrc ]] || bad "$shell: --no-modify-path wrote ~/.zshrc"
  grep -qF "left alone (--no-modify-path)" "$work/out" || bad "$shell: --no-modify-path said nothing"
  new_home
  run Darwin arm64 SHELL=/bin/zsh DEVTAB_NO_MODIFY_PATH=1 -- --no-init || bad "$shell: DEVTAB_NO_MODIFY_PATH=1"
  [[ ! -e $home/.zshrc ]] || bad "$shell: DEVTAB_NO_MODIFY_PATH=1 wrote ~/.zshrc"
  new_home
  env -i HOME="$home" PATH="$home/.local/bin:$stubs:$base_path" TMPDIR="$work" FAKE_SYSTEM=Darwin FAKE_MACHINE=arm64 \
    SHELL=/bin/zsh DEVTAB_INSTALL_FROM="$archives" "${shell_cmd[@]}" "$script" --no-init >"$work/out" 2>&1 ||
    bad "$shell: a PATH with ~/.local/bin"
  [[ ! -e $home/.zshrc ]] || bad "$shell: ~/.local/bin was on PATH, and ~/.zshrc was written"
  ok

  # A dry run.
  new_home
  run Darwin arm64 SHELL=/bin/zsh -- --no-init --dry-run --extension-id abcdefghijklmnopabcdefghijklmnop ||
    bad "$shell: --dry-run"
  untouched "--dry-run"
  grep -qF "Would put its bin/ in ~/Library/Application Support/DevTab.Dev/bin" "$work/out" || bad "$shell: --dry-run said nothing"
  grep -qF "Would not run devtab init (--no-init)" "$work/out" || bad "$shell: --dry-run --no-init"
  ok

  # Rosetta: a Mac with Apple silicon whose shell says x86_64.
  new_home
  run Darwin x86_64 SHELL=/bin/zsh FAKE_ARM64=1 -- --no-init --dry-run || bad "$shell: Rosetta"
  grep -qF "for macos-arm64" "$work/out" || bad "$shell: under Rosetta it did not take arm64"
  run Darwin x86_64 SHELL=/bin/zsh FAKE_ARM64=0 -- --no-init --dry-run || bad "$shell: an Intel Mac"
  grep -qF "for macos-x86_64" "$work/out" || bad "$shell: an Intel Mac did not take x86_64"
  untouched "two dry runs"
  ok

  # Refusals, each with nothing changed.
  new_home
  refuses 1 "SHA-256 is" Linux x86_64 SHELL=/bin/bash DEVTAB_INSTALL_FROM="$tampered" -- --no-init
  grep -qF "nothing was changed" "$work/out" || bad "$shell: the SHA-256 refusal does not say nothing changed"
  untouched "an archive whose SHA-256 differs"
  refuses 1 "built for macOS and Linux, not FreeBSD" FreeBSD x86_64 SHELL=/bin/sh -- --no-init
  grep -qF "https://devtab.dev/docs/companion/install/" "$work/out" || bad "$shell: an unknown system is not shown the page"
  refuses 1 "on Windows" MINGW64_NT-10.0 x86_64 SHELL=/bin/sh -- --no-init
  refuses 1 "not riscv64" Linux riscv64 SHELL=/bin/sh -- --no-init
  refuses 1 "needs glibc 2.39 or newer; this system has 2.35" Linux x86_64 SHELL=/bin/sh FAKE_LDD="glibc 2.35" -- --no-init
  refuses 1 "musl" Linux arm64 SHELL=/bin/sh FAKE_LDD=musl -- --no-init
  untouched "the refusals"
  run Linux x86_64 SHELL=/bin/sh FAKE_LDD="glibc 2.41" -- --no-init --dry-run || bad "$shell: glibc 2.41 was refused"
  run Linux x86_64 SHELL=/bin/sh FAKE_LDD="glibc 2.39" -- --no-init --dry-run || bad "$shell: glibc 2.39 was refused"
  refuses 2 "unknown option --frobnicate" Darwin arm64 SHELL=/bin/zsh -- --no-init --frobnicate
  refuses 2 "32 letters a to p" Darwin arm64 SHELL=/bin/zsh -- --no-init --extension-id abc
  refuses 2 "32 letters a to p" Darwin arm64 SHELL=/bin/zsh -- --no-init --extension-id ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP
  refuses 2 "needs the extension's id" Darwin arm64 SHELL=/bin/zsh -- --no-init --extension-id
  untouched "the wrong uses"
  run Darwin arm64 SHELL=/bin/zsh -- --help || bad "$shell: --help"
  grep -qF -- "--no-modify-path" "$work/out" || bad "$shell: --help does not name the options"
  ok

  # The template is not a script to run.
  new_home
  if env -i HOME="$home" PATH="$base_path" "${shell_cmd[@]}" "$template" --no-init >"$work/out" 2>&1; then
    bad "$shell: the template ran"
  fi
  grep -qF "this is the template" "$work/out" || bad "$shell: the template did not say what it is"
  untouched "the template"
  ok
  echo "selftest: $shell passed"
done

echo "selftest: all passed, $checks checks under ${#shells[@]} shells (${shells[*]})"
