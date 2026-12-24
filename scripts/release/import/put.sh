#!/usr/bin/env bash
#
# Hands macOS archives built outside GitHub's runners over to a release that waits for them: a person's step, with the
# person's own login of gh. Nothing else in this repository calls it.
#
#   scripts/release/import/put.sh <folder> [--go] [--yes] [--repo <owner>/<name>]
#
#   <folder>  what scripts/release/macos/build.sh kept: archives, their .import statements, SHA256SUMS
#   --go      then has the release workflow accept them and carry the release on
#   --yes     does not ask first
#
# Before anything is sent it checks what the workflow will check again: that GitHub has a draft of that version and
# its tag is on the commit the archives were built from; that the statements are signed by a builder of this tree's
# table and are of these bytes; that the inputs of the build are the repository's. Then it uploads, for each system
# the draft has no archive of, `incoming-<archive>` and `incoming-<archive>.import`. They are not the release's files
# yet: the workflow checks them, attests them as imported and uploads them under their own names itself.
#
# An archive already on the draft is not replaced (scripts/release/draft.sh drop takes it off first), and a published
# release takes nothing.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
[[ $# -ge 1 && -d $1 ]] || { echo "usage: put.sh <folder> [--go] [--yes] [--repo <owner>/<name>]" >&2; exit 2; }
folder="${1%/}"
shift
go=0 yes=0 in_repo=''
while [[ $# -gt 0 ]]; do
  case "$1" in
    --go) go=1; shift ;;
    --yes) yes=1; shift ;;
    --repo) in_repo="${2:-}"; shift; shift || true ;;
    *) die "unknown argument $1" ;;
  esac
done
statement="$release_root/scripts/release/import/statement.sh"
shopt -s nullglob
archives=("$folder"/devtab-*-macos-*.tar.gz)
[[ ${#archives[@]} -gt 0 ]] || die "no macOS archive in $folder"
said() { sed -n "s/^$2 //p" "$1" | head -n 1; }
[[ -f ${archives[0]}.import ]] || die "$(basename "${archives[0]}") has no statement: a trial build is not handed over"
version="$(said "${archives[0]}.import" version)"
commit="$(said "${archives[0]}.import" commit)"
is_release_version "$version" || die "the statement names no release's version"
is_commit "$commit" || die "the statement names no commit"
tag="v$version"

find_repository "$in_repo"
need_gh
make_scratch
read_release "$version" "$scratch/release"
case "$(release_state "$scratch/release")" in
  none) die "$repo has no draft of $tag: push the tag first, and let its run end" ;;
  published) die "$tag is published and takes no files: release the next version" ;;
esac
# The commit of the tag, through the tag's own object when it has one.
tagged="$(gh api "repos/$repo/commits/$tag" --jq .sha)" || die "$repo has no tag $tag"
[[ $tagged == "$commit" ]] || die "$tag is the commit $tagged, and these archives are of $commit"
"$release_root/scripts/release/inputs.sh" --from-github "$repo" >"$scratch/inputs"

send=()
for archive in "${archives[@]}"; do
  name="$(basename "$archive")"
  [[ -f $archive.import ]] || die "$name has no statement"
  builder="$("$statement" verify "$archive.import" "$archive" --commit "$commit" --inputs "$scratch/inputs")" || exit 1
  if [[ -n "$(asset_field "$scratch/release" "$name" 2)" ]]; then
    echo "$name: the draft has one already, not sent (scripts/release/draft.sh drop $version <system>, to replace it)"
    continue
  fi
  echo "$name: built by ${builder% *}, signed by the team ${builder#* }, $(said "$archive.import" built)"
  cp "$archive" "$scratch/$incoming$name"
  cp "$archive.import" "$scratch/$incoming$name.import"
  send+=("$scratch/$incoming$name" "$scratch/$incoming$name.import")
done
[[ ${#send[@]} -gt 0 ]] || die "the draft $tag needs none of these"

if [[ $yes -eq 0 ]]; then
  [[ -t 0 ]] || die "nothing was sent: --yes says it without a terminal to ask on"
  read -r -p "Send them to the draft $tag of $repo? [y/N] " answer
  [[ $answer == [yY]* ]] || die "nothing was sent"
fi
gh release upload "$tag" --repo "$repo" --clobber "${send[@]}"
echo "Handed over to the draft $tag."
if [[ $go -eq 1 ]]; then
  gh workflow run release.yml --repo "$repo" --ref "$tag"
  echo "The release workflow goes on: gh run list --repo $repo --workflow release.yml"
else
  echo "Next, to have the workflow accept them and carry the release on:"
  echo "  gh workflow run release.yml --repo $repo --ref $tag"
fi
