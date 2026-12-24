# shellcheck shell=bash disable=SC2034
# Shared by the scripts of a release (draft.sh, status.sh, origin.sh, inputs.sh, import/, macos/); sourced, not run.
# Bash 3.2 (macOS) and newer. What is set here is read by the scripts that source it (SC2034).
#
#   source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
#
# It takes the helpers of the update's scripts too (update/lib.sh: die, print_help, sha256_of, size_of, make_scratch).

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/update/lib.sh"

# The tree these scripts belong to.
release_root="$update_root"
# The systems of a release, as its archives name them. A release goes out without Windows by itself (its build may
# fail), without a macOS archive only on a person's word (draft.sh), and never without Linux.
release_systems='macos-arm64 macos-x86_64 linux-x86_64 linux-arm64 windows-x86_64'
# An archive handed over but not accepted yet lies on the draft under its name with this before it. Only the release
# workflow puts a file on the release under its own name.
incoming='incoming-'
# The account of the release workflow, which GitHub shows as the uploader of every file of a release.
workflow_account='github-actions[bot]'
# The type of the attestation of an archive built elsewhere: a name of this statement, not an address to open. Never
# the type of a build provenance: this repository's workflow did not build it.
import_predicate='https://devtab.dev/attestations/imported-archive/v1'

is_release_version() { [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?$ ]]; }
is_commit() { [[ $1 =~ ^[0-9a-f]{40}$ ]]; }
is_repository() { [[ $1 =~ ^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?/[A-Za-z0-9._-]+$ ]]; }

# The version of the workspace in the Cargo.toml of folder $1.
workspace_version() {
  sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$1/Cargo.toml"
}

# The archive's name of system $2 for version $1.
archive_name() {
  case "$2" in
    windows-*) echo "devtab-$1-$2.zip" ;;
    *) echo "devtab-$1-$2.tar.gz" ;;
  esac
}
is_system() { [[ " $release_systems " == *" $1 "* ]]; }

# Sets `repo` from $1, else from GITHUB_REPOSITORY, else from where this clone comes from.
find_repository() {
  repo="${1:-${GITHUB_REPOSITORY:-}}"
  if [[ -z $repo ]]; then
    repo="$(git -C "$release_root" remote get-url origin 2>/dev/null |
      sed -nE 's#^.*github\.com[:/]([^/]+/[^/]+)$#\1#p' | sed 's/\.git$//')"
  fi
  is_repository "$repo" || die "which repository on GitHub? --repo <owner>/<name>"
}

need_gh() { command -v gh >/dev/null 2>&1 || die "gh, GitHub's command line, is needed (https://cli.github.com)"; }

# Reads the release v$1 of `repo`, a draft too when the token may see one, into the file $2:
#   release <tab> draft|published <tab> pre-release|release <tab> <author> <tab> <address> <tab> <title>
#   asset <tab> <id> <tab> <name> <tab> <size> <tab> <sha256, or -> <tab> <uploader>
# An empty file: GitHub has no such release, or a draft the token does not show. Dies when it cannot be asked, and
# when there are two (GitHub takes several drafts for one tag): which one is meant, a person says.
read_release() {
  local count
  gh api "repos/$repo/releases?per_page=100" >"$2.json" || die "the releases of $repo cannot be read"
  python3 -I - "$2.json" "v$1" >"$2" <<'PY' || die "the releases of $repo are not in GitHub's shape"
import json, sys
clean = lambda value: str(value).replace("\t", " ").replace("\n", " ")
for release in json.load(open(sys.argv[1])):
    if release["tag_name"] != sys.argv[2]:
        continue
    print("release", "draft" if release["draft"] else "published",
          "pre-release" if release["prerelease"] else "release",
          clean((release.get("author") or {}).get("login") or "-"), clean(release.get("html_url") or "-"),
          clean(release.get("name") or "-"), sep="\t")
    for asset in release["assets"]:
        digest = asset.get("digest") or ""
        print("asset", int(asset["id"]), clean(asset["name"]), int(asset["size"]),
              digest[7:] if digest.startswith("sha256:") else "-",
              clean((asset.get("uploader") or {}).get("login") or "-"), sep="\t")
PY
  count="$(grep -c '^release	' "$2" || true)"
  [[ $count -le 1 ]] || die "$repo has $count releases of v$1: delete the ones not meant (gh release list)"
}
# From what read_release wrote ($1): the release's state (none, draft, published), and column $3 of the asset named $2
# (2 its id, 4 its size, 5 its sha256, 6 its uploader), nothing when it is not there.
release_state() { awk -F'\t' '$1 == "release" { s = $2 } END { print (s == "" ? "none" : s) }' "$1"; }
asset_field() { awk -F'\t' -v n="$2" -v c="$3" '$1 == "asset" && $3 == n { print $c }' "$1"; }
