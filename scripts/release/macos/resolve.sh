#!/usr/bin/env bash
#
# Says which release a commit is, before anything of it is built: the beginning of a commit's id in, the whole one out.
#
#   scripts/release/macos/resolve.sh <10 to 40 digits of a commit's id> [--clone <folder>]
#
#   --clone  a whole clone of the companion's repository, just fetched (default: the one these scripts are in)
#
# Refuses an id that is not exactly one commit, a commit that is not on main, a version that is no release's or has no
# section in CHANGELOG.md, and a commit other than the one the version's tag is on, when it has a tag already.
#
# Prints `commit <id>`, `version <version>` and `tag <v…, or none yet>`.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
clone="$release_root"
[[ $# -ne 3 || $2 != --clone ]] || clone="$3"
[[ $# -eq 1 || ( $# -eq 3 && $2 == --clone ) ]] || { echo "usage: resolve.sh <commit> [--clone <folder>]" >&2; exit 2; }
[[ $1 =~ ^[0-9a-f]{10,40}$ ]] || die "'$1' is not 10 to 40 digits (0-9, a-f) of a commit's id"
git_() { git -C "$clone" "$@"; }
[[ "$(git_ rev-parse --is-shallow-repository)" == false ]] || die "$clone is not a whole clone"

commits=()
while IFS= read -r id; do
  [[ "$(git_ cat-file -t "$id" 2>/dev/null)" == commit ]] && commits+=("$id")
done < <(git_ rev-parse --disambiguate="$1")
[[ ${#commits[@]} -eq 1 ]] || die "$1 names ${#commits[@]} commits of the repository, not one"
commit="${commits[0]}"
git_ merge-base --is-ancestor "$commit" refs/remotes/origin/main || die "$commit is not on main"

make_scratch
git_ show "$commit:Cargo.toml" >"$scratch/Cargo.toml" 2>/dev/null || die "$commit has no Cargo.toml"
version="$(workspace_version "$scratch")"
is_release_version "$version" || die "the version of $commit, '$version', is not a release's"
git_ show "$commit:CHANGELOG.md" >"$scratch/changes" 2>/dev/null || die "$commit has no CHANGELOG.md"
grep -q "^## $version\b" "$scratch/changes" || die "CHANGELOG.md of $commit has no section $version"
tag='none yet'
if tagged="$(git_ rev-parse -q --verify "refs/tags/v$version^{commit}")"; then
  [[ $tagged == "$commit" ]] || die "v$version is another commit, $tagged: this one is not that release"
  tag="v$version"
fi
printf 'commit %s\nversion %s\ntag %s\n' "$commit" "$version" "$tag"
