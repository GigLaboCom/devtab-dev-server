#!/usr/bin/env bash
#
# Says where a file of a release comes from, by its attestations, or refuses it. The release workflow asks this before
# it signs an update for an archive, and anybody may ask it of a download.
#
#   scripts/release/origin.sh <file> --version <version> --commit <id> [--inputs <file>] [--repo <owner>/<name>]
#
# There are two answers, and no third:
#
#   built                          GitHub attests that the workflow release.yml of this repository built these bytes,
#                                  on a GitHub runner, from the tag v<version> at this commit
#   imported <builder> <smoke>     a macOS archive: GitHub attests that the same workflow, at the same tag, accepted
#                                  these bytes, which it did not build, from a builder of the committed table; and the
#                                  builder's statement, kept in the attestation, is checked again here with the table's
#                                  key (import/statement.sh says what each of them proves)
#
# A file with neither, with a statement for another commit, or attested by any other workflow, tag or runner, is
# refused with exit 1. Needs gh with a login or GH_TOKEN; downloads nothing but the attestations.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
[[ $# -ge 5 && -f $1 ]] || { echo "usage: origin.sh <file> --version <version> --commit <id> [options]" >&2; exit 2; }
file="$1"
shift
version='' commit='' inputs='' in_repo=''
while [[ $# -ge 2 ]]; do
  case "$1" in
    --version) version="$2" ;;
    --commit) commit="$2" ;;
    --inputs) inputs="$2" ;;
    --repo) in_repo="$2" ;;
    *) die "unknown argument $1" ;;
  esac
  shift 2
done
is_release_version "$version" || die "--version is a release's version"
is_commit "$commit" || die "--commit is a commit's whole id"
find_repository "$in_repo"
need_gh
name="$(basename "$file")"
make_scratch

attested() {
  gh attestation verify "$file" --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" \
    --source-ref "refs/tags/v$version" --source-digest "$commit" --deny-self-hosted-runners \
    --predicate-type "$1" --format json 2>"$scratch/why"
}

if attested https://slsa.dev/provenance/v1 >"$scratch/built"; then
  echo built
  exit 0
fi
built_why="$(tail -n 1 "$scratch/why")"
case "$name" in
  devtab-"$version"-macos-*.tar.gz) ;;
  *) die "$name has no build provenance of this release: $built_why" ;;
esac
attested "$import_predicate" >"$scratch/imported" ||
  die "$name is neither attested as built nor as imported by this release's workflow: $built_why"
# Several, when the workflow accepted the same bytes again: each holds the same statement.
python3 -I - "$scratch/imported" "$name" "$(sha256_of "$file")" >"$scratch/import" <<'PY' || die "$name: its attestation holds no statement of it"
import json, sys
said = {archive["statement"] for one in json.load(open(sys.argv[1]))
        for archive in one["verificationResult"]["statement"]["predicate"]["archives"]
        if archive["file"] == sys.argv[2] and archive["sha256"] == sys.argv[3]}
if len(said) != 1:
    sys.exit(1)
sys.stdout.write(said.pop())
PY
"$release_root/scripts/release/import/statement.sh" verify "$scratch/import" "$file" --commit "$commit" \
  ${inputs:+--inputs "$inputs"} >"$scratch/builder"
echo "imported $(cut -d' ' -f1 "$scratch/builder") $(sed -n 's/^smoke //p' "$scratch/import")"
