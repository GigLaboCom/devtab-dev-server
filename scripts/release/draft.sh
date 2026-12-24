#!/usr/bin/env bash
#
# The draft of a release: what it has, what it still waits for, what may go on it. The release workflow
# (.github/workflows/release.yml) fills it, completes it and publishes it with this; a person only drops from it.
#
#   draft.sh drop <version> <system> [--repo <owner>/<name>]
#       a person's: takes one system's archive off the draft (macos-arm64, macos-x86_64, …), or what was handed over
#       for it, so that another can take its place. A published release loses nothing: a file people may have
#       downloaded, and whose signed statement their companions read, is never replaced. The next version is
#
#   draft.sh take <version> --commit <id> --work <folder> --inputs <file> [--built <folder>] [--without-macos <text>]
#       the workflow's: collects in <work>/release the archives of this release, each from the first of
#         1. the draft, where it was accepted before        (its attestation is checked again, origin.sh)
#         2. this run's own builds, in the --built folder   (they are put in <work>/built too, to be attested)
#         3. what a person handed over, `incoming-…`        (statement and archive are checked, and it is put in
#                                                            <work>/imported, with <work>/predicate.json)
#       So what is on the draft stays until it is dropped, and a build of GitHub's own goes before one handed over:
#       of two for a system one is taken, and the other is named in a warning. Prints `name=value` lines, the
#       outputs of the workflow's step:
#         state     none, draft or published
#         missing   the macOS systems without an archive
#         held      true: the release waits, as a draft, and nothing after this may run. A Linux archive missing is no
#                   wait but a failure, a Windows one a warning
#         built, imported   how many archives of each kind are new
#         smoke     the runners the install script is tried on, a JSON list: Linux always; a Mac unless its arm64
#                   archive was handed over, whose builder tried it (GitHub has no Mac then)
#         release   the systems this release has archives of
#       <work>/origins says where each is from, `<system> <origin.sh's answer>`
#       --without-macos holds the version, typed by a person: then the release goes out without what is missing
#
#   draft.sh put <version> --work <folder> --notes <file>
#       the workflow's: puts <work>/release on the draft, opening it if there is none, with every file uploaded by the
#       workflow's own account, and then removes what was handed over
#
#   draft.sh publish <version>
#       the workflow's last step: publishes it, and refuses while it waits
#
# On a run of its own nothing here waits: a draft that waits is only a draft. People, `releases/latest`, the install
# script and the companions' update see nothing of it, for as long as it takes.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

usage() {
  print_help >&2
  exit 2
}
# A line for the person who reads the run: an annotation in a workflow, plain words elsewhere.
warn() {
  if [[ ${GITHUB_ACTIONS:-} == true ]]; then echo "::warning title=$1::$2" >&2; else echo "draft: $1: $2" >&2; fi
}
held_title() { echo "v$version (waits for $(tr ' ' ',' <<<"$1" | sed 's/,/, /g'))"; }

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
  drop | take | put | publish) command="$1" ;;
  *) usage ;;
esac
[[ $# -ge 2 ]] || usage
version="$2"
shift 2
is_release_version "$version" || die "'$version' is not a release's version"
system='' commit='' work='' inputs='' built='' without='' notes='' in_repo=''
if [[ $command == drop ]]; then
  [[ $# -ge 1 ]] || usage
  system="$1"
  shift
fi
while [[ $# -gt 0 ]]; do
  [[ $# -ge 2 ]] || usage
  case "$1" in
    --commit) commit="$2" ;;
    --work) work="$2" ;;
    --inputs) inputs="$2" ;;
    --built) built="$2" ;;
    --without-macos) without="$2" ;;
    --notes) notes="$2" ;;
    --repo) in_repo="$2" ;;
    *) usage ;;
  esac
  shift 2
done
tag="v$version"
find_repository "$in_repo"
need_gh
make_scratch
read_release "$version" "$scratch/release"
state="$(release_state "$scratch/release")"
has() { [[ -n "$(asset_field "$scratch/release" "$1" 2)" ]]; }
remove() {
  if has "$1"; then gh release delete-asset "$tag" "$1" --repo "$repo" --yes >&2; fi
}

drop() {
  local archive file found=0
  is_system "$system" || die "a system is one of: $release_systems"
  archive="$(archive_name "$version" "$system")"
  [[ $state != published ]] ||
    die "$tag is published: its files stay as they are (people and companions may have them). Release the next version"
  [[ $state == draft ]] || die "$repo has no draft of $tag"
  for file in "$archive" "$incoming$archive" "$incoming$archive.import" "$archive.update"; do
    if has "$file"; then
      remove "$file"
      echo "$file is off the draft $tag"
      found=1
    fi
  done
  [[ $found -eq 1 ]] || die "the draft $tag has nothing of $system"
  echo "The draft waits for $system again. Next: scripts/release/status.sh $version"
}

# Downloads the asset $1 of the draft into the folder $2, whole: held to the digest GitHub shows.
fetch() {
  local digest
  gh release download "$tag" --repo "$repo" --dir "$2" --pattern "$1" --clobber >&2
  digest="$(asset_field "$scratch/release" "$1" 5)"
  [[ $digest == - || $digest == "$(sha256_of "$2/$1")" ]] || die "$1 did not arrive as GitHub has it"
}

take() {
  local one archive origin missing='' have='' new_built=0 new_imported=0 held=false runners='"ubuntu-24.04"'
  if ! is_commit "$commit" || [[ -z $work || ! -f $inputs ]]; then usage; fi
  [[ -z $without || $without == "$version" ]] ||
    die "to publish without macOS the version is typed, $version, not '$without'"
  if [[ $state == published ]]; then
    for one in $release_systems; do
      if has "$(archive_name "$version" "$one")"; then have="$have${have:+ }$one"; fi
    done
    printf 'state=published\nheld=false\nbuilt=0\nimported=0\nmissing=\nsmoke=[]\nrelease=%s\n' "$have"
    return
  fi
  rm -rf "$work"
  mkdir -p "$work/release" "$work/built" "$work/imported" "$work/incoming"
  for one in $release_systems; do
    archive="$(archive_name "$version" "$one")"
    origin=''
    if has "$archive"; then
      fetch "$archive" "$work/release"
      origin="$("$release_root/scripts/release/origin.sh" "$work/release/$archive" --version "$version" \
        --commit "$commit" --inputs "$inputs" --repo "$repo")" ||
        die "$archive is on the draft, and this workflow did not put it there: draft.sh drop $version $one"
      check "$work/release/$archive"
      echo "$archive: on the draft already, $origin" >&2
      if [[ -n $built && -f $built/$archive ]] && ! cmp -s "$built/$archive" "$work/release/$archive"; then
        warn "Two archives of $one" "the draft's stays ($origin); this run's is not taken. To take it: draft.sh drop $version $one, and run again"
      fi
    elif [[ -n $built && -f $built/$archive ]]; then
      check "$built/$archive"
      cp "$built/$archive" "$work/release/"
      cp "$built/$archive" "$work/built/"
      new_built=$((new_built + 1))
      origin=built
      echo "$archive: built by this run" >&2
    fi
    if has "$incoming$archive"; then
      if [[ -n $origin ]]; then
        warn "Two archives of $one" "taken: $([[ $origin == built ]] && echo "GitHub's build" || echo "the one accepted before"). What was handed over is removed. To take that one: draft.sh drop $version $one, then hand it over again"
      else
        accept "$archive"
        origin="$accepted"
        new_imported=$((new_imported + 1))
      fi
    fi
    if [[ -z $origin ]]; then
      case "$one" in
        macos-*) missing="$missing${missing:+ }$one" ;;
        linux-*) die "no archive of $one: a release has no wait for Linux, its build has to pass" ;;
        *) warn "No Windows archive" "its build failed: this release, and its update, go out without Windows" ;;
      esac
      continue
    fi
    have="$have${have:+ }$one"
    printf '%s %s\n' "$one" "$origin" >>"$work/origins"
    if [[ $one == macos-arm64 && $origin == built ]]; then runners="$runners,\"macos-15\""; fi
  done
  if [[ -n $missing && -z $without ]]; then held=true; fi
  if [[ $new_imported -gt 0 ]]; then
    "$release_root/scripts/release/import/statement.sh" predicate "$work"/imported/*.import >"$work/predicate.json"
    # Only the archives are the attestation's subjects; their statements are in it.
    mkdir -p "$work/statements"
    mv "$work"/imported/*.import "$work/statements/"
  fi
  printf '%s\n' "$missing" >"$work/missing"
  printf 'state=%s\nheld=%s\nbuilt=%s\nimported=%s\nmissing=%s\nsmoke=[%s]\nrelease=%s\n' "$state" "$held" \
    "$new_built" "$new_imported" "$missing" "$runners" "$have"
}
check() {
  "$release_root/scripts/release/check-archive.py" "$1" --version "$version" --inputs "$inputs" "${@:2}" >&2 ||
    die "$(basename "$1") is not what a release may carry"
}

# Checks what was handed over for the archive $1, and takes it. Sets `accepted` to its origin.
accept() {
  local archive="$1" said
  has "$incoming$archive.import" || die "$incoming$archive was handed over without its statement ($incoming$archive.import)"
  fetch "$incoming$archive" "$work/incoming"
  fetch "$incoming$archive.import" "$work/incoming"
  mv "$work/incoming/$incoming$archive" "$work/imported/$archive"
  mv "$work/incoming/$incoming$archive.import" "$work/imported/$archive.import"
  said="$("$release_root/scripts/release/import/statement.sh" verify "$work/imported/$archive.import" \
    "$work/imported/$archive" --commit "$commit" --inputs "$inputs")" || exit 1
  check "$work/imported/$archive" --team "${said#* }"
  same_install_script "$archive"
  cp "$work/imported/$archive" "$work/release/"
  accepted="imported ${said% *} $(sed -n 's/^smoke //p' "$work/imported/$archive.import")"
  echo "$archive: handed over by ${said% *}, accepted" >&2
}

# The builder tried its archive with an install script that names it alone: this release writes the same.
same_install_script() {
  local site
  mkdir -p "$scratch/try"
  rm -f "$scratch/try/"*
  cp "$work/imported/$1" "$scratch/try/"
  site="$(sed -n 's/^DEVTAB_LINK_SITE=//p' "$inputs")"
  "$release_root/scripts/release/install/render.sh" --version "$version" \
    --source "$(sed -n 's/^DEVTAB_LINK_SOURCE=//p' "$inputs")" ${site:+--site "$site"} --archives "$scratch/try" >/dev/null
  [[ "$(sha256_of "$scratch/try/install.sh")" == "$(sed -n 's/^install-sh //p' "$work/imported/$1.import")" ]] ||
    die "$1 was tried with another install script than this release's"
}

put() {
  local missing title file name pre=() stale=()
  [[ -d $work/release && -f $notes ]] || usage
  [[ $state != published ]] || die "$tag is published: nothing on it is replaced"
  missing="$(cat "$work/missing")"
  title="$tag"
  if [[ -n $missing && $without != "$version" ]]; then title="$(held_title "$missing")"; fi
  [[ $version != *-* ]] || pre=(--prerelease)
  if [[ $state == none ]]; then
    gh release create "$tag" --repo "$repo" --title "$title" --verify-tag --draft ${pre[@]+"${pre[@]}"} \
      --notes-file "$notes" "$work"/release/* >&2
  else
    for file in "$work"/release/*; do
      name="$(basename "$file")"
      if [[ "$(asset_field "$scratch/release" "$name" 5)" != "$(sha256_of "$file")" ||
        "$(asset_field "$scratch/release" "$name" 6)" != "$workflow_account" ]]; then
        stale+=("$file")
      fi
    done
    if [[ ${#stale[@]} -gt 0 ]]; then
      gh release upload "$tag" --repo "$repo" --clobber "${stale[@]}" >&2
    fi
    gh release edit "$tag" --repo "$repo" --title "$title" --notes-file "$notes" >&2
  fi
  # Read back: every file whole, and uploaded by this workflow.
  read_release "$version" "$scratch/release"
  for file in "$work"/release/*; do
    name="$(basename "$file")"
    [[ "$(asset_field "$scratch/release" "$name" 5)" == "$(sha256_of "$file")" ]] ||
      die "$name is not on the draft as it was uploaded"
    [[ "$(asset_field "$scratch/release" "$name" 6)" == "$workflow_account" ]] ||
      warn "Uploader" "$name was uploaded by $(asset_field "$scratch/release" "$name" 6), not by $workflow_account"
  done
  remove_incoming
  echo "$title" >&2
}
remove_incoming() {
  local name
  while IFS= read -r name; do
    [[ -z $name ]] || remove "$name"
  done <<<"$(awk -F'\t' -v p="$incoming" '$1 == "asset" && index($3, p) == 1 { print $3 }' "$scratch/release")"
}

publish() {
  local title
  [[ $state != published ]] || { echo "$tag is published already"; return; }
  [[ $state == draft ]] || die "$repo has no draft of $tag"
  title="$(awk -F'\t' '$1 == "release" { print $6 }' "$scratch/release")"
  [[ $title == "$tag" ]] || die "the draft is titled '$title': it waits, and is not published"
  remove_incoming
  gh release edit "$tag" --repo "$repo" --draft=false >&2
  echo "$tag is published"
}

case "$command" in
  drop) drop ;;
  take) take ;;
  put) put ;;
  publish) publish ;;
esac
