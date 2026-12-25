#!/usr/bin/env bash
#
# Builds a release's macOS archives on a Mac, outside GitHub's runners, for a release GitHub has no Mac for. One Mac
# with Apple silicon makes both archives. It publishes nothing and has no way to: what it leaves is a folder, which a
# person hands over with scripts/release/import/put.sh, or does not.
#
#   scripts/release/macos/build.sh compile --commit <id> --work <folder> [--from <repository>] [--arch arm64|x86_64]
#   scripts/release/macos/build.sh pack    --commit <id> --work <folder> --out <folder> [--arch arm64|x86_64]
#                                          [--unsigned]
#
# Two steps, because the first runs the build scripts of every dependency, and those must find no secret: `compile`
# is given none, `pack` runs nothing but what this repository and Apple wrote.
#
#   compile  clones the repository (default: this one's address on GitHub) into <work>/source at that commit, installs
#            the toolchain rust-toolchain.toml names and downloads every crate into <work>, and builds with
#            script/package --build-only. It needs rustup, Xcode and, for x86_64, nothing more
#   pack     signs, notarizes and packs with script/package; checks each archive (check-archive.py, signature.sh);
#            tries it with the install script (install/smoke.sh); writes its signed statement (import/statement.sh);
#            and puts the set in <out>/<version>-<the commit's first 12 digits>/: the archives, their .import files
#            and SHA256SUMS. A set of the same version and commit is replaced; of all others the newest two stay
#
#   --work      a folder of the build's own, missing or left by `compile` of the same commit. The caller removes it
#   --unsigned  a trial: not signed, no statement, into <out>/trial-…; nothing it makes can be handed over
#
# The six inputs of a release build come from the environment (scripts/release/inputs.sh), for both steps, and
# CARGO_BUILD_JOBS when set. `pack` also needs, from the environment too:
#   APPLE_CERTIFICATE, APPLE_CERTIFICATE_PASSWORD  the Developer ID certificate, a .p12 in base64, and its password
#   APPLE_SIGNING_IDENTITY                         "Developer ID Application: … (TEAMID)"
#   APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_CONTENT  the App Store Connect key: its id, issuer and text
#   DEVTAB_IMPORT_KEY                              the builder's private key (scripts/release/import/builders)
# They are the workflow's six and the builder's own.
#
# What is on the Mac stays as it is. Home folder, cargo, rustup, temporary folder and keychain are the build's own,
# inside <work>: the login keychain and the list of keychains are not touched, no cargo or git configuration is read,
# and an installed companion is neither used nor stopped. The secrets lie in <work>/secrets only while `pack` runs; a
# process apart from it removes them when it ends in any way, also when it is killed.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

usage() {
  print_help >&2
  exit 2
}
say() { echo "== $*" >&2; }

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
  compile | pack) step="$1"; shift ;;
  *) usage ;;
esac
commit='' work='' out='' from='' channel='' tools='' archs='arm64 x86_64' signed=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --unsigned) signed=0; shift; continue ;;
  esac
  [[ $# -ge 2 ]] || usage
  case "$1" in
    --commit) commit="$2" ;;
    --work) work="$2" ;;
    --out) out="$2" ;;
    --from) from="$2" ;;
    --arch) archs="$2" ;;
    *) usage ;;
  esac
  shift 2
done
is_commit "$commit" || die "--commit is a commit's whole id (scripts/release/macos/resolve.sh finds it)"
[[ $work == /* ]] || die "--work is a whole path"
[[ $archs == 'arm64 x86_64' || $archs == arm64 || $archs == x86_64 ]] || die "--arch is arm64 or x86_64"
[[ $step == compile || $out == /* ]] || die "--out is a whole path"
# Read before anything is cleaned away: they go into the build by name below, and into the statement.
given="$("$release_root/scripts/release/inputs.sh")"
[[ "$(uname -s)" == Darwin ]] || die "a macOS archive is built on a Mac"
if [[ "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null || true)" != 1 && $archs != x86_64 ]]; then
  die "a Mac with an Intel processor builds and tries only --arch x86_64"
fi
umask 077
export TMPDIR="$work/tmp"
# The SHA-256 of Apple's certificate "Developer ID Certification Authority", G2, valid to 2031.
apple_g2=f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a

# Runs a command with a home of its own and nothing of the caller's environment but what is named here.
clean() {
  local names=()
  while [[ $1 == *=* ]]; do names+=("$1"); shift; done
  while IFS= read -r line; do names+=("$line"); done <<<"$given"
  [[ -z ${CARGO_BUILD_JOBS:-} ]] || names+=("CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS")
  env -i HOME="$work/home" TMPDIR="$work/tmp" PATH="$tools/usr/bin:/bin:/usr/sbin:/sbin" LANG=en_US.UTF-8 \
    USER=build LOGNAME=build SHELL=/bin/bash GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 \
    CARGO_HOME="$work/cargo" RUSTUP_HOME="$work/rustup" ${channel:+RUSTUP_TOOLCHAIN="$channel"} \
    DEVELOPER_DIR="$developer" SDKROOT="$sdk" \
    "${names[@]}" "$@"
}
developer="$(/usr/bin/xcode-select -p)"
sdk="$(DEVELOPER_DIR="$developer" /usr/bin/xcrun --sdk macosx --show-sdk-path)"

compile() {
  local rustup='' candidate home triple arch
  [[ ! -e $work ]] || [[ -z "$(ls -A "$work")" ]] || die "$work is there already: a build begins in an empty folder"
  mkdir -p "$work/home" "$work/tmp" "$work/cargo" "$work/rustup"
  home="$(/usr/bin/dscl . -read "/Users/$(id -un)" NFSHomeDirectory 2>/dev/null | sed 's/^NFSHomeDirectory: //')"
  for candidate in "$(command -v rustup || true)" "${CARGO_HOME:-$HOME/.cargo}/bin/rustup" "$home/.cargo/bin/rustup"; do
    if [[ -n $candidate && -x $candidate ]]; then rustup="$candidate"; break; fi
  done
  [[ -n $rustup ]] || die "rustup is needed (https://rustup.rs)"
  if [[ -z $from ]]; then
    find_repository ''
    from="https://github.com/$repo.git"
  fi
  # Said now, and not after an hour of building.
  [[ $archs != *x86_64* ]] || /usr/bin/arch -x86_64 /usr/bin/true 2>/dev/null ||
    die "the x86_64 archive is tried under Rosetta, which is not installed (softwareupdate --install-rosetta)"

  say "The source of $commit"
  clean git clone --quiet --no-checkout "$from" "$work/source"
  clean git -C "$work/source" -c advice.detachedHead=false checkout --quiet --detach "$commit" ||
    die "$commit is not in the repository"

  find_channel
  say "The toolchain $channel"
  for arch in $archs; do
    case "$arch" in arm64) triple=aarch64-apple-darwin ;; *) triple=x86_64-apple-darwin ;; esac
    set -- "$@" --target "$triple"
  done
  clean "$rustup" toolchain install "$channel" --profile minimal --no-self-update "$@"
  # cargo and rustc are rustup under their names, as everywhere: it tells the toolchain's own programs where their
  # libraries are. Without it rust-objcopy does not start, rustc only warns, and the programs come out unstripped.
  mkdir -p "$work/cargo/bin"
  ln -s "$rustup" "$work/cargo/bin/cargo"
  ln -s "$rustup" "$work/cargo/bin/rustc"
  set_tools
  for arch in $archs; do
    say "The programs of $arch"
    # The Mac is somebody's: the build gives way to them, and keeps the Mac awake only while it runs.
    clean /usr/bin/caffeinate -i nice -n 10 script/package --arch "$arch" --build-only
  done
  [[ -z "$(clean git -C "$work/source" status --porcelain --untracked-files=no)" ]] ||
    die "the build changed files of the source"
  printf '%s\n' "$commit" >"$work/compiled"
}

find_channel() {
  channel="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$work/source/rust-toolchain.toml")"
  [[ -n $channel ]] || die "rust-toolchain.toml names no channel"
}
# The build's own cargo and rustc first on PATH, and no other program of the person's.
set_tools() {
  tools="$work/cargo/bin:"
  [[ -x $work/cargo/bin/cargo ]] || die "no toolchain in $work: compile first"
  cd "$work/source"
}

# Puts the secrets in <work>/secrets, the only place they are written, and sees to it that they do not outlive this.
take_secrets() {
  local name missing=()
  for name in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_API_KEY APPLE_API_ISSUER \
    APPLE_API_KEY_CONTENT DEVTAB_IMPORT_KEY; do
    [[ -n ${!name:-} ]] || missing+=("$name")
  done
  [[ ${#missing[@]} -eq 0 ]] || die "not set: ${missing[*]} (or --unsigned, for a trial)"
  [[ $APPLE_API_KEY =~ ^[A-Za-z0-9]+$ ]] || die "APPLE_API_KEY is the key's id, letters and digits"
  secrets="$work/secrets" keychain="$work/secrets/signing.keychain-db"
  rm -rf "$secrets"
  # In a session of its own, so that whatever ends this process and its group leaves it: it waits for the end, then
  # removes the folder. Nothing of this process is held open by it.
  /usr/bin/perl -MPOSIX -e '
    my ($parent, $folder) = @ARGV;
    fork and exit;
    POSIX::setsid();
    sleep 1 while kill 0, $parent;
    exec "/bin/rm", "-rf", $folder;' "$$" "$secrets" </dev/null >/dev/null 2>&1
  trap 'rm -rf "$secrets"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  # A home for the signing alone: the list of keychains is a file of it, and so is where notarytool's key lies.
  mkdir -p "$secrets/signing-home/private_keys" "$secrets/signing-home/Library/Preferences"
  printf '%s' "$APPLE_API_KEY_CONTENT" >"$secrets/signing-home/private_keys/AuthKey_$APPLE_API_KEY.p8"
  printf '%s\n' "$DEVTAB_IMPORT_KEY" >"$secrets/builder"
  printf '%s' "$APPLE_CERTIFICATE" | /usr/bin/base64 --decode >"$secrets/certificate.p12" ||
    die "APPLE_CERTIFICATE is not base64"
  identity="$APPLE_SIGNING_IDENTITY" api_key="$APPLE_API_KEY" api_issuer="$APPLE_API_ISSUER"
  local password="$APPLE_CERTIFICATE_PASSWORD" keychain_password
  unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY_CONTENT DEVTAB_IMPORT_KEY
  # Before the hour of Apple's: is this builder's word worth anything, and is the certificate its team's?
  read -r builder team <<<"$(clean "$source/scripts/release/import/statement.sh" builder "$secrets/builder")"
  [[ -n ${team:-} ]] || exit 1
  [[ $identity == *"($team)" ]] || die "APPLE_SIGNING_IDENTITY is not of the team of $builder"

  keychain_password="$(/usr/bin/openssl rand -base64 32)"
  signing /usr/bin/security create-keychain -p "$keychain_password" "$keychain"
  signing /usr/bin/security set-keychain-settings -lut 21600 "$keychain"
  signing /usr/bin/security unlock-keychain -p "$keychain_password" "$keychain"
  signing /usr/bin/security import "$secrets/certificate.p12" -P "$password" -A -t cert -f pkcs12 -k "$keychain" \
    >/dev/null || die "the certificate does not open with its password"
  rm -f "$secrets/certificate.p12"
  # Apple's certificate between its root and a Developer ID one (G2). macOS does not come with it, the .p12 need not
  # hold it, and the login keychain, where Xcode puts it, is not looked at. Without it codesign finds no chain. It may
  # be there after the import all the same, and a second import of it is an error.
  if [[ "$(signing /usr/bin/security find-certificate -a -Z "$keychain" | tr 'A-F' 'a-f')" != *"$apple_g2"* ]]; then
    signing /usr/bin/curl --proto '=https' --tlsv1.2 -fsS --retry 3 -o "$secrets/g2.cer" \
      https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer || die "Apple's G2 certificate cannot be downloaded"
    [[ "$(sha256_of "$secrets/g2.cer")" == "$apple_g2" ]] || die "that is not Apple's G2 certificate"
    signing /usr/bin/security import "$secrets/g2.cer" -t cert -k "$keychain" >/dev/null
  fi
  signing /usr/bin/security set-key-partition-list -S apple-tool:,apple: -k "$keychain_password" "$keychain" >/dev/null
  signing /usr/bin/security list-keychains -d user -s "$keychain"
  [[ "$(signing /usr/bin/security find-identity -v -p codesigning "$keychain")" == *"\"$identity\""* ]] ||
    die "the certificate is not of APPLE_SIGNING_IDENTITY, or is not valid any more"
}
signing() { clean HOME="$secrets/signing-home" "$@"; }

pack() {
  local arch name version set facts smoke
  [[ -f $work/compiled && "$(cat "$work/compiled")" == "$commit" ]] || die "$commit is not compiled in $work"
  source="$work/source"
  [[ "$(clean git -C "$source" rev-parse HEAD)" == "$commit" ]] || die "$source is not at $commit"
  [[ -z "$(clean git -C "$source" status --porcelain --untracked-files=no)" ]] || die "$source has changed files"
  version="$(workspace_version "$source")"
  find_channel
  set_tools
  # Every script from here on is the commit's own, as the release workflow runs them at the tag.
  local release="$source/scripts/release"
  printf '%s\n' "$given" >"$work/inputs"
  if [[ $signed -eq 1 ]]; then take_secrets; fi

  set="$work/set"
  rm -rf "$set"
  mkdir -p "$set"
  for arch in $archs; do
    name="$(archive_name "$version" "macos-$arch")"
    facts="$work/facts-$arch"
    say "$name"
    if [[ $signed -eq 1 ]]; then
      signing DEVTAB_SIGN=1 APPLE_SIGNING_IDENTITY="$identity" APPLE_API_KEY="$api_key" \
        APPLE_API_ISSUER="$api_issuer" script/package --arch "$arch" --no-build --out "$set" >&2
      clean "$release/check-archive.py" "$set/$name" --version "$version" --inputs "$work/inputs" --this-machine \
        --team "$team" --facts >"$facts.said"
      clean "$release/macos/signature.sh" "$set/$name" --team "$team" >"$facts"
    else
      clean script/package --arch "$arch" --no-build --out "$set" >&2
      clean "$release/check-archive.py" "$set/$name" --version "$version" --inputs "$work/inputs" --this-machine \
        --facts >"$facts.said"
    fi
    # The install script of a release that has this archive alone: the workflow writes the same again and compares.
    mkdir -p "$work/try-$arch"
    cp "$set/$name" "$work/try-$arch/"
    render "$version" "$work/try-$arch" >&2
    smoke="$(clean "$release/install/smoke.sh" "$work/try-$arch" --version "$version" --system "macos-$arch")"
    [[ $signed -eq 1 ]] || continue
    {
      sed -n '/^team /!p' "$facts.said"
      echo "smoke $smoke"
      echo "install-sh $(sha256_of "$work/try-$arch/install.sh")"
      echo "system macOS $(/usr/bin/sw_vers -productVersion)"
      echo "xcode $(DEVELOPER_DIR="$developer" /usr/bin/xcodebuild -version | tr '\n' ' ' | sed 's/ $//')"
      echo "rustc $(clean rustc --version | sed 's/^rustc //')"
      echo "built $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    } >>"$facts"
    clean "$release/import/statement.sh" write "$set/$name" --commit "$commit" --builder "$builder" --facts "$facts" \
      --inputs "$work/inputs" >"$work/statement-$arch"
    clean "$release/import/statement.sh" sign "$work/statement-$arch" "$secrets/builder" "$set/$name.import"
    clean "$release/import/statement.sh" verify "$set/$name.import" "$set/$name" --commit "$commit" \
      --inputs "$work/inputs" >/dev/null
  done
  keep "$set" "$version"
}

render() {
  local source_link site
  source_link="$(sed -n 's/^DEVTAB_LINK_SOURCE=//p' <<<"$given")"
  site="$(sed -n 's/^DEVTAB_LINK_SITE=//p' <<<"$given")"
  clean "$source/scripts/release/install/render.sh" --version "$1" --source "$source_link" ${site:+--site "$site"} \
    --archives "$2"
}

# Puts the set $1 of version $2 among the kept ones, whole or not at all.
keep() {
  local name="$2-${commit:0:12}" old=() folder
  [[ $signed -eq 1 ]] || name="trial-$name"
  chmod 644 "$1"/devtab-*
  (cd "$1" && shasum -a 256 devtab-*.tar.gz >SHA256SUMS)
  mkdir -p "$out"
  rm -rf "${out:?}/.$name.new"
  cp -R "$1" "$out/.$name.new"
  rm -rf "${out:?}/$name"
  mv "$out/.$name.new" "$out/$name"
  # By the time each was made: `ls -t`, of folders named by this script alone.
  while IFS= read -r folder; do
    [[ $folder == "$name" || ! $folder =~ ^(trial-)?[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?-[0-9a-f]{12}$ ]] || old+=("$folder")
  done < <(ls -t "$out")
  for folder in ${old[@]+"${old[@]:2}"}; do
    say "An older set goes: $folder"
    rm -rf "${out:?}/$folder"
  done
  say "Kept in $out/$name:"
  (cd "$out/$name" && cat SHA256SUMS && ls -l) >&2
  echo "$out/$name"
}

case "$step" in
  compile) compile ;;
  pack) pack ;;
esac
