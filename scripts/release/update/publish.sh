#!/usr/bin/env bash
#
# Puts one signed release archive on the release service, which then lists it in the manifest the companion reads
# (<service>/downloads/devtab-companion) at <service>/devtab-companion/<version>/<platform>/<file>.
#
#   scripts/release/update/publish.sh <archive> <archive>.update
#
# Everything it sends is read from the `.update` file sign.sh wrote — the channel, the version, the platform, the
# format, the file, the size, the sha256 and the signature — after the archive's own bytes are checked against it:
#   open      POST <service>/publish/devtab-companion/<version>/open
#             {channel, git_tag, expected_platforms}: idempotent, the first open of a version wins
#   presign   POST <service>/publish/devtab-companion/<version>/<platform>/presign {filename} → {url}
#   upload    PUT <url> the archive's bytes (straight to the service's storage; no storage credential here)
#   finalize  POST <service>/publish/devtab-companion/<version>/<platform>/finalize
#             {filename, sha256, size, format, git_sha, sig}
# The service checks the signature's form, never the signature: verify-served.sh does, and the companion.
# A second file name for one platform and format is refused by the service (409); the release's names never change,
# so publishing the same version again replaces each file in place.
#
#   DEVTAB_UPDATE_SERVICE_URL  the release service's base, https://<host> (the repository variable of that name)
#   RELEASES_PUBLISH_TOKEN     the service's publish token (never printed)
#   EXPECTED_PLATFORMS         the platforms this version is published for, separated by spaces: those of the
#                              release's archives (macos-aarch64 macos-x64 linux-aarch64 linux-x64 windows-x64)
#   TAG                        the git tag (default v<version>); GIT_SHA the commit, when known
#
# One line per step; exit 1 on any refusal, naming it.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in -h | --help) print_help; exit 0 ;; esac
[[ $# -eq 2 ]] || { echo "usage: publish.sh <archive> <archive>.update" >&2; exit 2; }
archive="$1" update="$2"
base="$(service_base)"
[[ -n $base ]] || die "DEVTAB_UPDATE_SERVICE_URL is not set: there is no release service to publish to"
[[ -n "${RELEASES_PUBLISH_TOKEN:-}" ]] || die "RELEASES_PUBLISH_TOKEN is not set"
command -v curl >/dev/null || die "curl is needed"
command -v python3 >/dev/null || die "python3 is needed"
[[ -f $archive ]] || die "no archive at $archive"
[[ -f $update ]] || die "no .update file at $update"

make_scratch
read_update "$update" "$scratch/statement" || die "$update is not a statement and its signature in the one form"
name="$(basename "$archive")"
[[ $st_file == "$name" ]] || die "$update states $st_file, not $name"
[[ "$(archive_platform "$name" "$st_version")" == "$st_platform $st_format" ]] ||
  die "$update states $st_platform $st_format, not the platform and format of $name"
[[ "$(size_of "$archive")" == "$st_size" ]] || die "$name is not the $st_size bytes its statement says"
[[ "$(sha256_of "$archive")" == "$st_sha256" ]] || die "$name is not the sha256 its statement says"
case "$st_channel" in stable | beta) ;; *) die "the channel $st_channel is not stable or beta" ;; esac

expected=()
for platform in ${EXPECTED_PLATFORMS:-}; do
  [[ " $update_platforms " == *" $platform "* ]] || die "EXPECTED_PLATFORMS names $platform, which is not a platform"
  expected+=("\"$platform\"")
done
[[ " ${EXPECTED_PLATFORMS:-} " == *" $st_platform "* ]] || die "EXPECTED_PLATFORMS does not name $st_platform"
tag="${TAG:-v$st_version}"
[[ $tag =~ ^v[0-9A-Za-z.+-]+$ ]] || die "TAG is not a version's tag: $tag"
git_sha="${GIT_SHA:-}"
[[ -z $git_sha || $git_sha =~ ^[0-9a-f]{40}$ ]] || die "GIT_SHA is not a commit's id"

(umask 077 && printf 'Authorization: Bearer %s\n' "$RELEASES_PUBLISH_TOKEN" >"$scratch/auth")
api="$base/publish/$update_slug/$st_version"

# POST $2 (JSON) to $1, the answer's body into $3; prints the status.
post() {
  curl -sS -o "$3" -w '%{http_code}' -X POST "$1" -H @"$scratch/auth" -H 'Content-Type: application/json' \
    --data-binary "$2"
}
answer() {
  head -c 2000 "$1"
}

joined="$(IFS=,; echo "${expected[*]}")"
code="$(post "$api/open" "{\"channel\":\"$st_channel\",\"git_tag\":\"$tag\",\"expected_platforms\":[$joined]}" \
  "$scratch/open.json")"
[[ $code == 2?? ]] || die "open answered HTTP $code: $(answer "$scratch/open.json")"
echo "opened $update_slug $st_version (channel $st_channel, platforms ${EXPECTED_PLATFORMS})"

code="$(post "$api/$st_platform/presign" "{\"filename\":\"$name\"}" "$scratch/presign.json")"
[[ $code == 2?? ]] || die "presign answered HTTP $code: $(answer "$scratch/presign.json")"
url="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("url") or "")' \
  "$scratch/presign.json" 2>/dev/null || true)"
[[ $url =~ ^https://[^[:space:]]+$ || $url =~ ^http://(127\.0\.0\.1|localhost):[0-9]+/[^[:space:]]*$ ]] ||
  die "presign answered no https url"

echo "uploading $st_platform/$st_format: $name ($st_size bytes)"
code="$(curl -sS -o "$scratch/put.txt" -w '%{http_code}' -X PUT "$url" --data-binary "@$archive")"
[[ $code == 2?? ]] || die "the upload answered HTTP $code: $(answer "$scratch/put.txt")"

body="{\"filename\":\"$name\",\"sha256\":\"$st_sha256\",\"size\":$st_size,\"format\":\"$st_format\""
body="$body,\"git_sha\":\"$git_sha\",\"sig\":\"$update_sig\"}"
code="$(post "$api/$st_platform/finalize" "$body" "$scratch/finalize.json")"
if [[ $code == 409 ]]; then
  {
    echo "publish.sh: $st_platform already has a $st_format of $st_version under another file name than $name."
    echo "Publishing would leave two files in one place; the release's names never change, so look at what is"
    echo "served (verify-served.sh $st_version) before anything is replaced."
  } >&2
  exit 1
fi
[[ $code == 2?? ]] || die "finalize answered HTTP $code: $(answer "$scratch/finalize.json")"
echo "published $st_platform/$st_format: $name (sha256 $st_sha256, ${update_sig%%:*}:$(echo "$update_sig" | cut -d: -f2))"
