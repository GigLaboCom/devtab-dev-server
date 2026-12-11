#!/usr/bin/env bash
#
# Reads back what the two update sources serve for a version, as the companion will read it, and checks it apart
# from the signer: every signature with the committed public key its id names (crates/devtab-update/keys/), through
# OpenSSL, and every archive downloaded and held to its statement.
#
#   scripts/release/update/verify-served.sh <version> [<archive>...]
#
# The release service (when DEVTAB_UPDATE_SERVICE_URL is set): its manifest <service>/downloads/devtab-companion,
# asked as the companion asks it, must answer 200 within 256 KiB and list <version> on the channel stable; for each
# file of that version the statement is rebuilt from the served fields (statement.sh) and its `sig` verified, the file
# must be the platform's archive of that version in the platform's format at the address the companion builds,
# <service>/devtab-companion/<version>/<platform>/<file>, which must answer 200 itself (the companion follows no
# redirect from the service) with the statement's size and sha256.
#
# GitHub (when DEVTAB_UPDATE_GITHUB_REPO is set): the release v<version> of that repository — a draft too, with a
# token — must carry a `<archive>.update` beside each archive; each is read as the companion reads it (the statement
# in its one form, `sig`, nothing else; within 256 KiB), must name that archive and version, and its signature must
# verify; each archive is downloaded and held to its statement.
#
# With both, each platform must be served by both with the same statement and the same signature. Each <archive>
# named (the release's own files) must be what each source states. Any failure is exit 1. It needs no secret, only
# a token while the release is a draft.
#
#   DEVTAB_UPDATE_SERVICE_URL  the release service's base, https://<host>
#   DEVTAB_UPDATE_GITHUB_REPO  <owner>/<name> of the companion's repository
#   GITHUB_API_URL             GitHub's API (default https://api.github.com; a workflow sets it)
#   GH_TOKEN                   a token that may read the repository's draft releases (sent only to GITHUB_API_URL)
#   OPENSSL                    an OpenSSL 3 or newer, when `openssl` on PATH is not one
#
# One line per check, and "verified" at the end.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in -h | --help) print_help; exit 0 ;; esac
[[ $# -ge 1 ]] || { echo "usage: verify-served.sh <version> [<archive>...]" >&2; exit 2; }
version="$1"
shift
is_version "$version" || die "not a version: $version"
base="$(service_base)"
repo="${DEVTAB_UPDATE_GITHUB_REPO:-}"
[[ -z $repo || $repo =~ ^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?/[A-Za-z0-9._-]+$ ]] ||
  die "DEVTAB_UPDATE_GITHUB_REPO is not <owner>/<name>"
[[ -n $base || -n $repo ]] ||
  die "neither DEVTAB_UPDATE_SERVICE_URL nor DEVTAB_UPDATE_GITHUB_REPO is set: nothing to read"
api="${GITHUB_API_URL:-https://api.github.com}"
api="${api%/}"
[[ $api =~ ^https://[^/[:space:]]+(/[^[:space:]]*)?$ ||
  $api =~ ^http://(127\.0\.0\.1|localhost):[0-9]+(/[^[:space:]]*)?$ ]] || die "GITHUB_API_URL is not an https address"
need_openssl
command -v curl >/dev/null || die "curl is needed"
command -v python3 >/dev/null || die "python3 is needed"
for local_archive in "$@"; do
  [[ -f $local_archive ]] || die "no archive at $local_archive"
  archive_platform "$(basename "$local_archive")" "$version" >/dev/null ||
    die "$(basename "$local_archive") is not a release archive of $version"
done

make_scratch
failed=0
fail() {
  echo "FAILED: $*"
  failed=1
}
# What each source states, one line per platform: <platform> <the statement's sha256> <sig>.
: >"$scratch/service.seen"
: >"$scratch/github.seen"
ua=(-H 'User-Agent: devtab-companion')

# The version's files in the service's manifest, one tab-separated line each, as the companion reads them; a line
# starting with `!` is what it would refuse.
cat >"$scratch/manifest.py" <<'PY'
import json, sys
try:
    manifest = json.load(open(sys.argv[1]))
    entries = [e for e in manifest["versions"] if isinstance(e, dict) and e.get("version") == sys.argv[2]]
except Exception:
    print("!shape")
    sys.exit(0)
if len(entries) > 1:
    print("!twice")
    sys.exit(0)
keys = ("os", "arch", "format", "filename", "size", "sha256", "sig", "url")
for entry in entries:
    for asset in entry.get("assets") or []:
        values = [asset.get(key) for key in keys] + [entry.get("channel")]
        missing = [name for name, value in zip(keys + ("channel",), values) if value in (None, "")]
        if missing:
            print("!missing\t%s\t%s" % (asset.get("filename"), ",".join(missing)))
        elif type(values[4]) is not int:
            print("!missing\t%s\tsize as a number" % asset.get("filename"))
        elif any("\t" in str(v) or "\n" in str(v) for v in values):
            print("!missing\t%s\tfields without tabs" % asset.get("filename"))
        else:
            print("\t".join(str(v) for v in values))
PY

# The files of the release tagged argv[2] in GitHub's list: a first line `!release <draft|published> <pre-release|release>`,
# then <id> <name> one tab-separated line each.
cat >"$scratch/release.py" <<'PY'
import json, sys
try:
    releases = [r for r in json.load(open(sys.argv[1])) if r.get("tag_name") == sys.argv[2]]
    for release in releases[:1]:
        print("!release\t%s\t%s" % ("draft" if release.get("draft") else "published",
                                    "pre-release" if release.get("prerelease") else "release"))
        for asset in release.get("assets") or []:
            name = str(asset["name"])
            if name and "\t" not in name and "\n" not in name:
                print("%d\t%s" % (int(asset["id"]), name))
except Exception:
    print("!shape")
PY

# Verifies the signature $2 over the statement in file $1 with the committed key its id names; says which key.
verify_signature() {
  local id pem
  is_sig "$2" || { fail "the signature is not dtc1:<key id>:<base64 of 64 bytes>"; return 1; }
  id="$(echo "$2" | cut -d: -f2)"
  pem="$(committed_key "$id")" || { fail "signed by key $id, which is not committed"; return 1; }
  printf '%s' "$2" | cut -d: -f3 | "$openssl" base64 -d -A >"$scratch/signature"
  if "$openssl" pkeyutl -verify -rawin -pubin -inkey "$pem" -sigfile "$scratch/signature" -in "$1" >/dev/null 2>&1
  then
    echo "signature: verified with $(basename "$pem")"
  else
    fail "the signature does not verify with $(basename "$pem")"
    return 1
  fi
}

# Holds the downloaded file $1 (named $2) to the statement read last.
held_to_statement() {
  local size sha
  size="$(size_of "$1")"
  sha="$(sha256_of "$1")"
  [[ $size == "$st_size" ]] || { fail "$2 is $size bytes, its statement says $st_size"; return 1; }
  [[ $sha == "$st_sha256" ]] || { fail "$2 hashes to $sha, its statement says $st_sha256"; return 1; }
  echo "bytes: $size, sha256 $sha"
}

# The statement read last is this version's archive of its platform, in its format, on stable.
statement_is_the_archives() {
  local expected
  expected="$(platform_archive "$st_platform" "$version")" || { fail "unknown platform $st_platform"; return 1; }
  [[ $st_version == "$version" ]] || { fail "the statement is of version $st_version"; return 1; }
  [[ $st_channel == stable ]] || { fail "the channel is $st_channel, not stable"; return 1; }
  [[ $st_file == "$expected" ]] || { fail "the file is $st_file, not $expected"; return 1; }
  [[ "$(archive_platform "$st_file" "$version")" == "$st_platform $st_format" ]] ||
    { fail "the format is $st_format, not the format of $st_platform"; return 1; }
}

service_read() {
  local manifest="$base/downloads/$update_slug" status size rows platform expected
  local os arch format file sha sig url channel
  echo "== the release service: $manifest"
  status="$(curl -sS -o "$scratch/manifest.json" -w '%{http_code}' "${ua[@]}" -H 'Accept: application/json' \
    "$manifest")" || { fail "the manifest could not be read"; return 0; }
  [[ $status == 200 ]] ||
    { fail "the manifest answered HTTP $status (the companion takes 200 and no redirect)"; return 0; }
  size="$(size_of "$scratch/manifest.json")"
  ((size <= update_body_limit)) ||
    { fail "the manifest is $size bytes, over the 256 KiB a companion reads: every one would refuse it"; return 0; }
  rows="$(python3 -I "$scratch/manifest.py" "$scratch/manifest.json" "$version")"
  case "$rows" in
    '!shape'*) fail "the manifest is not JSON of the service's shape"; return 0 ;;
    '!twice'*) fail "the manifest lists $version twice"; return 0 ;;
    '') fail "the manifest lists no file of $version"; return 0 ;;
  esac
  while IFS=$'\t' read -r os arch format file size sha sig url channel; do
    if [[ $os == '!missing' ]]; then
      fail "$arch: the manifest has no $format (the companion refuses the file)"
      continue
    fi
    platform="$os-$arch"
    echo "-- service: $platform $format $file"
    "$BASH" "$update_root/scripts/release/update/statement.sh" "$channel" "$version" "$platform" "$format" "$file" \
      "$size" "$sha" >"$scratch/statement" 2>/dev/null || { fail "its fields cannot be stated"; continue; }
    read_statement "$scratch/statement" || { fail "its statement cannot be read back"; continue; }
    statement_is_the_archives || continue
    expected="$base/$update_slug/$version/$platform/$file"
    [[ $url == "$expected" ]] || { fail "its url is $url, not $expected (the companion refuses it)"; continue; }
    verify_signature "$scratch/statement" "$sig" || continue
    status="$(curl -sS -o "$scratch/archive" -w '%{http_code}' "${ua[@]}" -H 'Accept: application/octet-stream' \
      "$url" </dev/null)" || { fail "$url could not be read"; continue; }
    [[ $status == 200 ]] || { fail "$url answered HTTP $status (the companion takes 200 and no redirect)"; continue; }
    held_to_statement "$scratch/archive" "$file" || continue
    rm -f "$scratch/archive"
    echo "$platform $(sha256_of "$scratch/statement") $sig" >>"$scratch/service.seen"
  done <<<"$rows"
}

github_read() {
  local auth=() status rows id name update_id platform
  if [[ -n "${GH_TOKEN:-}" ]]; then
    (umask 077 && printf 'Authorization: Bearer %s\n' "$GH_TOKEN" >"$scratch/github-auth")
    auth=(-H "@$scratch/github-auth")
  fi
  echo "== GitHub: the release v$version of $repo"
  status="$(curl -sS -o "$scratch/releases.json" -w '%{http_code}' ${auth[@]+"${auth[@]}"} \
    -H 'Accept: application/vnd.github+json' "$api/repos/$repo/releases?per_page=100")" ||
    { fail "the list of releases could not be read"; return 0; }
  [[ $status == 200 ]] || { fail "the list of releases answered HTTP $status"; return 0; }
  rows="$(python3 -I "$scratch/release.py" "$scratch/releases.json" "v$version")"
  case "$rows" in
    '!shape'*) fail "the list of releases is not GitHub's shape"; return 0 ;;
    '') fail "GitHub has no release v$version (a draft is seen only with GH_TOKEN)"; return 0 ;;
  esac
  echo "release: $(echo "$rows" | head -n 1 | cut -f2-3 | tr '\t' ' ')"
  echo "$rows" | tail -n +2 >"$scratch/assets"
  # Every `.update` belongs to an archive of the release.
  while IFS=$'\t' read -r id name; do
    [[ $name == *.update ]] || continue
    awk -F'\t' -v n="${name%.update}" '$2 == n { found = 1 } END { exit !found }' "$scratch/assets" ||
      fail "$name is on the release without its archive"
  done <"$scratch/assets"
  while IFS=$'\t' read -r id name; do
    archive_platform "$name" "$version" >/dev/null || continue
    echo "-- GitHub: $name"
    update_id="$(awk -F'\t' -v n="$name.update" '$2 == n { print $1 }' "$scratch/assets")"
    [[ -n $update_id ]] || { fail "$name has no $name.update beside it: no companion is offered it"; continue; }
    curl -fsSL -o "$scratch/update" ${auth[@]+"${auth[@]}"} -H 'Accept: application/octet-stream' \
      "$api/repos/$repo/releases/assets/$update_id" </dev/null || { fail "$name.update could not be read"; continue; }
    (($(size_of "$scratch/update") <= update_body_limit)) || { fail "$name.update is over 256 KiB"; continue; }
    read_update "$scratch/update" "$scratch/statement" ||
      { fail "$name.update is not the statement and its signature in the one form"; continue; }
    statement_is_the_archives || continue
    [[ $st_file == "$name" ]] || { fail "$name.update names $st_file"; continue; }
    verify_signature "$scratch/statement" "$update_sig" || continue
    curl -fsSL -o "$scratch/archive" ${auth[@]+"${auth[@]}"} -H 'Accept: application/octet-stream' \
      "$api/repos/$repo/releases/assets/$id" </dev/null || { fail "$name could not be read"; continue; }
    held_to_statement "$scratch/archive" "$name" || continue
    rm -f "$scratch/archive"
    platform="$(archive_platform "$name" "$version")"
    echo "${platform% *} $(sha256_of "$scratch/statement") $update_sig" >>"$scratch/github.seen"
  done <"$scratch/assets"
  [[ -s $scratch/github.seen ]] || fail "the release v$version has no archive whose .update verifies"
}

[[ -z $base ]] || service_read
[[ -z $repo ]] || github_read

# One statement and one signature in both places.
if [[ -n $base && -n $repo ]]; then
  echo "== the two sources"
  for platform in $update_platforms; do
    service="$(grep "^$platform " "$scratch/service.seen" || true)"
    github="$(grep "^$platform " "$scratch/github.seen" || true)"
    if [[ -z $service && -z $github ]]; then
      continue
    elif [[ -z $service ]]; then
      fail "$platform is on GitHub and not served by the release service"
    elif [[ -z $github ]]; then
      fail "$platform is served by the release service and not on GitHub"
    elif [[ $service != "$github" ]]; then
      fail "$platform: the two sources state or sign it differently"
    else
      echo "$platform: the same statement and signature"
    fi
  done
fi

# The release's own files are what is served.
for local_archive in "$@"; do
  name="$(basename "$local_archive")"
  kind="$(archive_platform "$name" "$version")"
  "$BASH" "$update_root/scripts/release/update/statement.sh" stable "$version" "$local_archive" >"$scratch/local"
  line="${kind% *} $(sha256_of "$scratch/local") "
  for source in service github; do
    if [[ $source == service && -z $base ]] || [[ $source == github && -z $repo ]]; then continue; fi
    if grep -q "^$line" "$scratch/$source.seen"; then
      echo "$name: what the $source states"
    else
      fail "$name is not what the $source states for ${kind% *}"
    fi
  done
done

[[ $failed -eq 0 ]] || { echo "verify-served: $version FAILED" >&2; exit 1; }
echo "verify-served: $version verified"
