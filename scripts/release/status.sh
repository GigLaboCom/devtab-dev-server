#!/usr/bin/env bash
#
# Says where a release stands and what to do next. It reads, and changes nothing.
#
#   scripts/release/status.sh <version> [--quick] [--repo <owner>/<name>]
#
#   --quick  does not download the archives: who built each, and whether Apple notarized it, is then not checked
#
# For each system: whether the release has its archive, who built it, from its attestations (origin.sh: GitHub at this
# commit, or an imported one and its builder), whether its sum in SHA256SUMS is right, and for macOS whether it is
# signed and notarized (asked of Apple when this runs on a Mac; elsewhere only what the signature says). Then the
# commit, draft or published, what was handed over and not accepted yet, whether the update went out on GitHub and on
# the release service, which release people get now, and the last run of the workflow.
#
# It warns of what should not be: a file not uploaded by the workflow's own account, a sum that differs, a file nobody
# attested, a tag moved away from the release, a published release without an update.
#
# A draft is seen only with a login that may write to the repository. Exit 0 when nothing is wrong, waiting included;
# 1 with a warning; 2 on a wrong use.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
esac
version="${1#v}"
is_release_version "$version" || { echo "usage: status.sh <version> [--quick] [--repo <owner>/<name>]" >&2; exit 2; }
shift
quick=0 in_repo=''
while [[ $# -gt 0 ]]; do
  case "$1" in
    --quick) quick=1; shift ;;
    --repo) in_repo="${2:-}"; shift; shift || true ;;
    *) die "unknown argument $1" ;;
  esac
done
tag="v$version"
find_repository "$in_repo"
need_gh
make_scratch
read_release "$version" "$scratch/release"
state="$(release_state "$scratch/release")"
field() { asset_field "$scratch/release" "$1" "$2"; }
has() { [[ -n "$(field "$1" 2)" ]]; }
warnings=()
warn() { warnings+=("$*"); }

commit="$(gh api "repos/$repo/commits/$tag" --jq .sha 2>/dev/null)" || commit=''
is_commit "$commit" || commit=''
echo "$tag of $repo"
echo "  commit    ${commit:-the tag is not pushed}"
case "$state" in
  none) echo "  release   none (or a draft this login may not see)" ;;
  draft) echo "  release   draft: only people who may write to the repository see it" ;;
  published) echo "  release   published" ;;
esac
latest="$(gh api "repos/$repo/releases/latest" --jq .tag_name 2>/dev/null)" || latest=none
echo "  latest    $latest is what people and the install script get now"
run="$(gh run list --repo "$repo" --workflow release.yml --limit 20 --json headBranch,status,conclusion,event,url,createdAt \
  --jq "[.[] | select(.headBranch == \"$tag\")][0] | select(.) | [.status, .conclusion, .event, .url] | join(\" \")" \
  2>/dev/null)" || run=''
running=0
if [[ -n $run ]]; then
  read -r run_status run_end run_event run_url <<<"$(sed -E 's/^([a-z_]+)  /\1 - /' <<<"$run")"
  if [[ $run_status != completed ]]; then running=1; run_end="$run_status"; fi
  echo "  last run  $run_end ($run_event) $run_url"
fi

if [[ $state != none ]]; then
  if [[ -z $commit ]]; then warn "the release has no tag on GitHub"; fi
  if has SHA256SUMS; then
    gh release download "$tag" --repo "$repo" --dir "$scratch" --pattern SHA256SUMS
  else
    : >"$scratch/SHA256SUMS"
    warn "no SHA256SUMS"
  fi
fi
sum_of() { awk -v n="$1" '$2 == n { print $1 }' "$scratch/SHA256SUMS"; }

# Sets `by`, `signed` and `sum` of the archive $1 of system $2.
look() {
  local digest file team
  digest="$(field "$1" 5)"
  sum=ok
  if [[ $digest == - || "$(sum_of "$1")" != "$digest" ]]; then
    sum=WRONG
    warn "$1 is not the file SHA256SUMS names"
  fi
  by='not checked' signed='-'
  [[ $2 != macos-* ]] || signed='not checked'
  [[ $quick -eq 0 && -n $commit ]] || return 0
  file="$scratch/$1"
  gh release download "$tag" --repo "$repo" --dir "$scratch" --pattern "$1"
  if by="$("$release_root/scripts/release/origin.sh" "$file" --version "$version" --commit "$commit" --repo "$repo" \
    2>"$scratch/said")"; then
    case "$by" in
      built) by=GitHub ;;
      imported*) by="$(sed -E 's/^imported ([^ ]+) .*/imported: \1/' <<<"$by")" ;;
    esac
  else
    by=NOBODY
    warn "$1 is not attested: $(tail -n 1 "$scratch/said")"
  fi
  if [[ $2 == macos-* ]]; then
    # Its facts only: what a release may carry was checked before it was put there.
    team="$("$release_root/scripts/release/check-archive.py" "$file" --version "$version" --facts 2>/dev/null |
      sed -n 's/^team //p')" || true
    if [[ ! $team =~ ^[A-Z0-9]{10}$ ]]; then
      signed=NO
      warn "$1 is not signed by one Apple team"
    elif [[ "$(uname -s)" != Darwin ]]; then
      signed="$team"
    elif "$release_root/scripts/release/macos/signature.sh" "$file" --team "$team" >/dev/null 2>"$scratch/said"; then
      signed="$team, notarized"
    else
      signed="NOT NOTARIZED"
      warn "$(tail -n 1 "$scratch/said")"
    fi
  fi
  rm -f "$file"
}

missing='' handed=''
if [[ $state != none ]]; then
  echo
  printf '  %-15s %-28s %-24s %-6s %s\n' system 'built by' 'Apple' sum update
  for system in $release_systems; do
    archive="$(archive_name "$version" "$system")"
    if has "$archive"; then
      look "$archive" "$system"
      update=no
      if has "$archive.update"; then update=yes; fi
      printf '  %-15s %-28s %-24s %-6s %s\n' "$system" "$by" "$signed" "$sum" "$update"
    else
      waits=MISSING
      if has "$incoming$archive"; then
        waits='handed over, not accepted yet'
        handed="$handed${handed:+ }$system"
      fi
      if [[ $system != windows-* || -n "$(field "$incoming$archive" 2)" ]]; then missing="$missing${missing:+ }$system"; fi
      printf '  %-15s %s\n' "$system" "$waits"
    fi
  done
  echo
  has install.sh || warn "no install.sh"
  if has install.sh && [[ "$(sum_of install.sh)" != "$(field install.sh 5)" ]]; then
    warn "install.sh is not the file SHA256SUMS names"
  fi
  while IFS=$'\t' read -r _ _ name _ _ who; do
    [[ -z $name || $name == "$incoming"* || $who == "$workflow_account" ]] ||
      warn "$name was uploaded by $who, not by the workflow ($workflow_account)"
  done <<<"$(grep '^asset' "$scratch/release" || true)"
  if [[ $state == published ]] && grep -q "	$incoming" "$scratch/release"; then
    warn "the published release still has files that were handed over (incoming-…): delete them"
  fi
fi

# The update: on GitHub the .update files above; on the release service, the version in its manifest.
service="$("$release_root/scripts/release/inputs.sh" --from-github "$repo" 2>/dev/null |
  sed -n 's/^DEVTAB_UPDATE_SERVICE_URL=//p')" || service=''
served=0
if [[ $state != none && -n $service ]]; then
  if curl --proto '=https' -fsS --max-time 30 "${service%/}/downloads/$update_slug" -o "$scratch/manifest" 2>/dev/null; then
    served="$(python3 -I -c '
import json, sys
print(sum(len(v.get("assets") or []) for v in json.load(open(sys.argv[1]))["versions"] if v.get("version") == sys.argv[2]))
' "$scratch/manifest" "$version" 2>/dev/null || echo 0)"
    echo "  service   $served files of $version (0: no companion is offered it there)"
  else
    echo "  service   does not answer"
  fi
fi
if [[ $state == published && $version != *-* ]]; then
  for system in $release_systems; do
    archive="$(archive_name "$version" "$system")"
    if has "$archive" && ! has "$archive.update"; then warn "published without the update of $system"; fi
  done
  if [[ -n $service && $served == 0 ]]; then warn "published, and the release service has nothing of it"; fi
fi

for warning in ${warnings[@]+"${warnings[@]}"}; do echo "  WARNING   $warning"; done
echo
again="gh workflow run release.yml --repo $repo --ref $tag"
echo "Next:"
if [[ $running -eq 1 ]]; then
  echo "  The workflow is running. Look again when it has ended."
elif [[ -z $commit ]]; then
  echo "  Push the tag: git tag -a $tag -m \"$version\" && git push origin $tag"
elif [[ $state == published ]]; then
  if [[ ${#warnings[@]} -eq 0 ]]; then
    echo "  Nothing: it is out."
  else
    echo "  Its archives stay as they are; what is wrong with them goes into the next version. The update again:"
    echo "    $again"
  fi
  [[ -z $missing ]] || echo "  It went out without $missing: they come with the next version."
elif [[ $state == none ]]; then
  echo "  The run ended before the draft: see why, then gh run rerun <its number> --failed --repo $repo"
elif [[ -n $handed && $handed == "$missing" ]]; then
  echo "  Have the workflow accept what was handed over and carry the release on:"
  echo "    $again"
elif [[ -n $missing ]]; then
  echo "  It waits for $missing, as long as it takes; nobody sees it meanwhile. One of:"
  echo "    GitHub has Macs again:   gh run rerun <the number of the tag's run> --failed --repo $repo"
  echo "    a build made elsewhere:  scripts/release/import/put.sh <its folder> --go"
  echo "    without macOS, for good: $again -f without_macos=$version"
else
  echo "  It is complete and not published: a step after the draft failed, or has not run. After looking why:"
  echo "    $again"
fi
[[ ${#warnings[@]} -eq 0 ]]
