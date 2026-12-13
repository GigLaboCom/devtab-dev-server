#!/usr/bin/env bash
#
# Writes the release statement of one archive: the eight lines the update key signs and the companion verifies, the
# same bytes as `Statement::text` in crates/devtab-update/src/statement.rs.
#
#   scripts/release/update/statement.sh <channel> <version> <archive>
#   scripts/release/update/statement.sh <channel> <version> <platform> <format> <file> <size> <sha256>
#
# The first form states a release archive: its platform and format from its name as script/package writes it
# (devtab-<version>-<os>-<arch>.<ext>: macos-aarch64, macos-x64, linux-aarch64 and linux-x64 in tar.gz, windows-x64 in
# zip), its size and sha256 from its bytes. The second states the fields as the release service's manifest serves
# them (verify-served.sh).
#
# The form is fixed: these eight lines in this order, one space after each name, each line ending in \n, nothing
# else. A byte moved here breaks every signature published. tests/fixtures/update/statement.txt is the one form; the
# crate's tests and the release workflow hold the Rust builder and this script to it:
#
#   scripts/release/update/statement.sh stable 0.2.0 macos-aarch64 tar.gz devtab-0.2.0-macos-arm64.tar.gz 41234567 \
#     0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef | cmp - tests/fixtures/update/statement.txt
#
# Prints the statement and nothing else. Exit 1 on a field that cannot be stated (the crate's rules: one printable
# word, a semantic version, a plain base name, a decimal size, 64 lowercase hex digits), 2 on a wrong use.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in -h | --help) print_help; exit 0 ;; esac
case $# in
  3)
    channel="$1" version="$2" path="$3"
    [[ -f $path ]] || die "no file at $path"
    file="$(basename "$path")"
    is_version "$version" || die "the version is not a semantic version: $version"
    kind="$(archive_platform "$file" "$version")" ||
      die "$file is not a release archive of $version (devtab-$version-<os>-<arch>.<tar.gz|zip>)"
    platform="${kind% *}" format="${kind#* }"
    size="$(size_of "$path")"
    sha256="$(sha256_of "$path")"
    ;;
  7)
    channel="$1" version="$2" platform="$3" format="$4" file="$5" size="$6" sha256="$7"
    ;;
  *)
    echo "usage: statement.sh <channel> <version> (<archive> | <platform> <format> <file> <size> <sha256>)" >&2
    exit 2
    ;;
esac

is_token "$channel" || die "the channel is empty or not one printable word"
is_token "$version" || die "the version is empty or not one printable word"
is_token "$platform" || die "the platform is empty or not one printable word"
is_token "$format" || die "the format is empty or not one printable word"
is_version "$version" || die "the version is not a semantic version: $version"
is_base_name "$file" || die "the file is not a plain base name"
is_size "$size" || die "the size is not a decimal number of bytes: $size"
is_sha256 "$sha256" || die "the sha256 is not 64 lowercase hex digits"

printf '%s\nchannel %s\nversion %s\nplatform %s\nformat %s\nfile %s\nsize %s\nsha256 %s\n' \
  "$update_header" "$channel" "$version" "$platform" "$format" "$file" "$size" "$sha256"
