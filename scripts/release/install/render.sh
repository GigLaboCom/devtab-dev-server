#!/usr/bin/env bash
#
# Writes a release's install script: packaging/install.sh.in with the release's version, the address its archives
# are downloaded from and the SHA-256 of each archive written in, as the release workflow's job `release` does
# before SHA256SUMS. The self-test (selftest.sh) runs the same.
#
#   scripts/release/install/render.sh --version <version> --source <url> [--site <url>] [--archives <folder>]
#                                     [--out <file>]
#
#   --version   the release's version, the workspace's in Cargo.toml (0.2.0, or 0.2.0-beta.1)
#   --source    the companion's source on GitHub, https://github.com/<owner>/<name>: the release workflow gives
#               github.server_url/github.repository, as DEVTAB_LINK_SOURCE. The script downloads from
#               <source>/releases/download/v<version>/
#   --site      the product's site (DEVTAB_LINK_SITE), optional: the script names <site>/docs/companion/install/
#               where it cannot install
#   --archives  the folder of the release's archives, devtab-<version>-<os>-<arch>.tar.gz (default: dist)
#   --out       the script to write (default: <archives>/install.sh)
#
# Each archive of macOS (arm64, x86_64) and Linux (x86_64, arm64) found in the folder is written in with its SHA-256;
# a missing one is left empty, and the script refuses that system. Windows has no one-command install.
#
# Prints the script's path and what it holds. Exit 1 when no archive is found, the template is not filled
# entirely, or `sh -n` refuses the result; 2 on a wrong use.

set -euo pipefail
export LC_ALL=C

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
template="$root/packaging/install.sh.in"

die() {
  echo "render: $*" >&2
  exit 1
}
usage_error() {
  echo "render: $* (see --help)" >&2
  exit 2
}

version='' source_link='' site='' archives='dist' out=''
while [[ $# -gt 0 ]]; do
  case "$1" in
    --version | --source | --site | --archives | --out)
      [[ $# -ge 2 ]] || usage_error "$1 needs a value"
      case "$1" in
        --version) version="$2" ;;
        --source) source_link="$2" ;;
        --site) site="$2" ;;
        --archives) archives="$2" ;;
        --out) out="$2" ;;
      esac
      shift 2
      ;;
    -h | --help)
      awk 'NR > 2 && /^#/ { sub(/^# ?/, ""); print; next } NR > 2 { exit }' "$0"
      exit 0
      ;;
    *) usage_error "unknown argument $1" ;;
  esac
done

[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?$ ]] ||
  usage_error "--version is <major>.<minor>.<patch>, or <major>.<minor>.<patch>-beta.<n>: '$version'"
# Only characters the script can hold between single quotes and sed can take as a replacement.
link_ok() { [[ $1 =~ ^https://[A-Za-z0-9.-]+(/[A-Za-z0-9._~/-]*)?$ ]]; }
link_ok "$source_link" ||
  usage_error "--source is an https address with no query, port or credentials: '$source_link'"
[[ -z $site ]] || link_ok "$site" || usage_error "--site is an https address with no query, port or credentials: '$site'"
[[ -d $archives ]] || usage_error "no folder $archives"
out="${out:-$archives/install.sh}"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

download="${source_link%/}/releases/download/v$version"
install_page=''
[[ -z $site ]] || install_page="${site%/}/docs/companion/install/"
script=(-e "s|@VERSION@|$version|g" -e "s|@DOWNLOAD@|$download|g" -e "s|@INSTALL_PAGE@|$install_page|g")
found=()
for target in macos-arm64 macos-x86_64 linux-x86_64 linux-arm64; do
  archive="$archives/devtab-$version-$target.tar.gz"
  sum=''
  if [[ -f $archive ]]; then
    sum="$(sha256_of "$archive")"
    found+=("$target $sum")
  fi
  key="$(tr '[:lower:]' '[:upper:]' <<<"${target//-/_}")"
  script+=(-e "s|@SHA256_${key}@|$sum|g")
done
[[ ${#found[@]} -gt 0 ]] || die "no archive devtab-$version-<os>-<arch>.tar.gz in $archives"

sed "${script[@]}" "$template" >"$out.tmp"
if left="$(grep -nE '@[A-Z0-9_]+@' "$out.tmp")"; then
  rm -f "$out.tmp"
  die "the template has placeholders this script does not fill: $left"
fi
sh -n "$out.tmp" || {
  rm -f "$out.tmp"
  die "sh -n refuses the script written from $template"
}
chmod 0644 "$out.tmp"
mv "$out.tmp" "$out"

echo "$out"
echo "  version $version, downloads from $download/"
for line in "${found[@]}"; do echo "  ${line% *}  ${line#* }"; done
