#!/usr/bin/env bash
#
# Asks macOS and Apple whether the programs of a macOS release archive are signed and notarized. A Mac is needed, and
# the network: a bare program cannot carry Apple's ticket, so Apple is asked for it.
#
#   scripts/release/macos/signature.sh <archive> --team <Apple team>
#
# Every program: its signature is whole, was made with a Developer ID certificate of that team, and Apple notarized
# exactly these bytes. Every application: the same, and Apple's ticket is stapled to it.
#
# Prints `team <team>` and `notarized yes`. Exit 1 naming the first program that is not. (What a signature says of
# itself any system reads: scripts/release/check-archive.py --team.)

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
[[ $# -eq 3 && $2 == --team && -f $1 ]] || { echo "usage: signature.sh <archive> --team <Apple team>" >&2; exit 2; }
[[ $3 =~ ^[A-Z0-9]{10}$ ]] || die "an Apple team is ten letters and digits"
[[ "$(uname -s)" == Darwin ]] || die "only a Mac can check Apple's signature"
make_scratch
/usr/bin/tar -xzf "$1" -C "$scratch"

requirement="=anchor apple generic and certificate leaf[subject.OU] = \"$3\""
# Developer ID: the certificate's own mark, and its authority's.
requirement="$requirement and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
requirement="$requirement and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
short() { echo "${1#"$scratch"/*/}"; }
count=0
while IFS= read -r -d '' code; do
  count=$((count + 1))
  /usr/bin/codesign --verify --strict --deep "$code" 2>/dev/null || die "$(short "$code"): its signature is broken or missing"
  /usr/bin/codesign --verify -R "$requirement" "$code" 2>/dev/null ||
    die "$(short "$code"): not signed with a Developer ID certificate of $3"
  /usr/bin/codesign --verify --check-notarization -R '=notarized' "$code" 2>/dev/null ||
    die "$(short "$code"): Apple does not say it is notarized"
  if [[ $code == *.app ]]; then
    /usr/bin/xcrun stapler validate "$code" >/dev/null 2>&1 || die "$(short "$code"): Apple's ticket is not stapled to it"
  fi
done < <(
  find "$scratch" -name '*.app' -prune -print0
  find "$scratch"/*/bin -maxdepth 1 -type f -perm -u+x -print0
)
[[ $count -gt 0 ]] || die "no program in $(basename "$1")"
echo "team $3"
echo "notarized yes"
