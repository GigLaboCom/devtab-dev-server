#!/usr/bin/env bash
#
# Runs the update's release scripts end to end on this machine, as the release workflow's job publish-update runs
# them, against stand-ins, and checks that every refusal refuses:
#
#   scripts/release/update/selftest.sh
#
#   - statement.sh writes the bytes of tests/fixtures/update/statement.txt;
#   - update-keys.sh makes a working and a backup key and writes their PEMs and the table (its refusals too);
#   - for an archive of each platform, statement.sh and sign.sh write the statement and the `.update` file, the same
#     when standard input is a socket, and sign.sh refuses a key that is not committed, a wrong password, a statement
#     not in its form;
#   - publish.sh puts each archive on a stand-in of the release service (open, presign, upload, finalize), and refuses
#     an archive that is not its statement's, a missing token, an address that is not https, a slot that holds another
#     file;
#   - verify-served.sh reads back the stand-in's manifest and a stand-in GitHub release (a draft) with the `.update`
#     files and passes, and fails on each thing a companion would refuse or that differs between the two sources.
#
# Everything lives in a temporary folder, removed at the end: a copy of the scripts in a stand-in tree, the key pairs,
# small archives, and the stand-in itself — one server on the loopback address written with python3's standard
# library, stopped at the end. Nothing reaches the network. Needs bash, OpenSSL 3 or newer, python3 and curl; without
# one of them, and on Windows, it says so and stops with exit 0, so that script/check runs on a machine that lacks them.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in -h | --help) print_help; exit 0 ;; esac
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    echo "selftest: SKIPPED on Windows: the update's release scripts run on Linux and macOS runners"
    exit 0
    ;;
esac
missing=()
find_openssl || missing+=("OpenSSL 3 or newer (OPENSSL=…)")
python3 -c 'import http.server, json' >/dev/null 2>&1 || missing+=(python3)
command -v curl >/dev/null 2>&1 || missing+=(curl)
if [[ ${#missing[@]} -gt 0 ]]; then
  echo "selftest: SKIPPED, this machine has no ${missing[*]}: the update's release scripts were not run"
  exit 0
fi
export OPENSSL="$openssl"

here="$update_root/scripts/release/update"
work="$(mktemp -d "${TMPDIR:-/tmp}/devtab-update-selftest.XXXXXX")"
work="$(cd "$work" && pwd -P)"
standin=''
cleanup() {
  if [[ -n $standin ]]; then
    kill "$standin" 2>/dev/null || true
    wait "$standin" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

checks=0
ok() {
  checks=$((checks + 1))
  echo "ok: $*"
}
bad() {
  echo "selftest: FAILED: $*" >&2
  exit 1
}
# Runs the command after `--` and expects it to fail, saying $1.
refuses() {
  local said="$1"
  shift 2
  if "$@" >"$work/out" 2>&1; then
    cat "$work/out" >&2
    bad "this should have been refused ($said): $*"
  fi
  grep -qF -- "$said" "$work/out" || { cat "$work/out" >&2; bad "refused without saying \"$said\": $*"; }
  ok "refused: $said"
}
run() {
  "$@" >"$work/out" 2>&1 || { cat "$work/out" >&2; bad "failed: $*"; }
}

# --- a stand-in tree: the scripts, the crate's key table, the reference statement ----------------------------------
root="$work/root"
S="$root/scripts/release/update"
mkdir -p "$S" "$root/crates/devtab-update/src" "$work/private" "$work/dist" "$work/statements"
for script in lib.sh statement.sh sign.sh publish.sh verify-served.sh; do
  /bin/cp -f "$here/$script" "$S/$script"
done
/bin/cp -f "$update_root/scripts/release/update-keys.sh" "$root/scripts/release/update-keys.sh"
/bin/cp -f "$update_root/crates/devtab-update/src/keys.rs" "$root/crates/devtab-update/src/keys.rs"

# --- the statement's form ------------------------------------------------------------------------------------------
"$BASH" "$S/statement.sh" stable 0.2.0 macos-aarch64 tar.gz devtab-0.2.0-macos-arm64.tar.gz 41234567 \
  0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef |
  cmp - "$update_root/tests/fixtures/update/statement.txt" || bad "statement.sh is not the reference statement"
ok "statement.sh writes tests/fixtures/update/statement.txt"

# --- the keys ------------------------------------------------------------------------------------------------------
password=selftest-password-1
printf '%s\n%s\n%s\n%s\n' "$password" "$password" "$password-b" "$password-b" |
  run "$BASH" "$root/scripts/release/update-keys.sh" --no-test "$work/private/working.pem" "$work/private/backup.pem"
keys="$root/crates/devtab-update/keys"
working_pem="$(ls "$keys"/working-*.pem)"
backup_pem="$(ls "$keys"/backup-*.pem)"
[[ "$(ls "$keys" | wc -l | tr -d ' ')" -eq 2 ]] || bad "update-keys.sh did not write two public keys"
for private in working backup; do
  [[ "$(head -n 1 "$work/private/$private.pem")" == *' ENCRYPTED PRIVATE '* ]] ||
    bad "the $private key is not encrypted"
  [[ "$(ls -l "$work/private/$private.pem" | cut -c1-10)" == -rw------- ]] || bad "the $private key is not 0600"
done
! grep -rq 'PRIVATE KEY' "$root/crates" || bad "a private key is in the tree"
python3 -I - "$keys" "$root/crates/devtab-update/src/keys.rs" <<'PY' || bad "the table is not the PEMs"
import base64, hashlib, pathlib, re, sys
keys, table = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]).read_text()
block = table[table.index("// BEGIN KEYS"):table.index("// END KEYS")]
rows = re.findall(r'\(\s*"(\w+)",\s*"([0-9a-f]{16})",\s*"([0-9a-f]{64})",\s*\)', block)
pems = []
for pem in keys.glob("*.pem"):
    der = base64.b64decode("".join(l for l in pem.read_text().splitlines() if "-----" not in l))
    raw = der[12:]
    role, _, key_id = pem.stem.partition("-")
    assert hashlib.sha256(raw).digest()[:8].hex() == key_id, pem
    pems.append((role, key_id, raw.hex()))
assert sorted(rows) == sorted(pems) and len(rows) == 2 and rows[0][0] == "working", (rows, pems)
PY
ok "update-keys.sh: two encrypted private keys outside the tree, their PEMs and the table agree"
/bin/cp -f "$root/crates/devtab-update/src/keys.rs" "$work/keys.rs"
run "$BASH" "$root/scripts/release/update-keys.sh" --no-test --table
cmp -s "$work/keys.rs" "$root/crates/devtab-update/src/keys.rs" || bad "--table changed a table that was current"
ok "update-keys.sh --table leaves a current table as it is"
refuses "inside this repository" -- "$BASH" "$root/scripts/release/update-keys.sh" --no-test --add next "$root/next.pem"
refuses "exists; nothing is overwritten" -- \
  "$BASH" "$root/scripts/release/update-keys.sh" --no-test --add next "$work/private/working.pem"
refuses "keys are committed already" -- \
  "$BASH" "$root/scripts/release/update-keys.sh" --no-test "$work/private/a.pem" "$work/private/b.pem"
refuses "fewer than 12 characters" -- \
  "$BASH" "$root/scripts/release/update-keys.sh" --no-test --add next "$work/private/next.pem" <<<$'short\nshort'
[[ ! -e $work/private/next.pem ]] || bad "a refused key was written"
# A key that is not committed: a stranger's.
export OPENSSL_PASSWORD="$password"
ossl genpkey -algorithm ed25519 -aes-256-cbc -pass env:OPENSSL_PASSWORD \
  -out "$work/private/stranger.pem" 2>/dev/null

# --- the statements and the signatures -----------------------------------------------------------------------------
version=0.3.0
archives=()
size=1000
for platform in $update_platforms; do
  name="$(platform_archive "$platform" "$version")"
  head -c "$size" /dev/urandom >"$work/dist/$name"
  size=$((size + 7))
  archives+=("$work/dist/$name")
done
export DEVTAB_UPDATE_SIGNING_KEY_PASSWORD="$password"
for archive in "${archives[@]}"; do
  name="$(basename "$archive")"
  "$BASH" "$S/statement.sh" stable "$version" "$archive" >"$work/statements/$name"
  sig="$("$BASH" "$S/sign.sh" "$work/statements/$name" "$work/private/working.pem" "$archive.update")"
  { cat "$work/statements/$name"; printf 'sig %s\n' "$sig"; } | cmp -s - "$archive.update" ||
    bad "$name.update is not the statement and its signature"
  # Verified apart from sign.sh: OpenSSL and the committed PEM alone.
  printf '%s' "${sig##*:}" | "$openssl" base64 -d -A >"$work/signature"
  ossl pkeyutl -verify -rawin -pubin -inkey "$working_pem" -sigfile "$work/signature" \
    -in "$work/statements/$name" >/dev/null 2>&1 || bad "the signature of $name does not verify"
done
ok "statement.sh and sign.sh: a .update for each of the five platforms, verified with the committed key"
# Given a password, OpenSSL still opens its console for it, and fails when standard input is a socket.
socket_input='import socket, subprocess, sys
mine, theirs = socket.socketpair()
sys.exit(subprocess.run(sys.argv[1:], stdin=theirs).returncode)'
python3 -I -c "$socket_input" "$BASH" "$S/sign.sh" "$work/statements/$name" "$work/private/working.pem" \
  "$work/socket.update" >/dev/null || bad "sign.sh does not sign when its standard input is a socket"
cmp -s "$work/socket.update" "${archives[4]}.update" || bad "sign.sh signed another way on a socket"
ok "sign.sh signs the same whatever its standard input is (a socket too)"
refuses "is not committed" -- "$BASH" "$S/sign.sh" "$work/statements/$name" "$work/private/stranger.pem" "$work/x"
refuses "this password opens" -- \
  env DEVTAB_UPDATE_SIGNING_KEY_PASSWORD=wrong-password "$BASH" "$S/sign.sh" "$work/statements/$name" \
  "$work/private/working.pem" "$work/x"
sed 's/^size \(.*\)$/size \1 /' "$work/statements/$name" >"$work/spaced"
refuses "not a statement in the one form" -- \
  "$BASH" "$S/sign.sh" "$work/spaced" "$work/private/working.pem" "$work/x"
/bin/cp -f "${archives[0]}" "$work/devtab-$version-macos-arm64.tgz"
refuses "is not a release archive of $version" -- \
  "$BASH" "$S/statement.sh" stable "$version" "$work/devtab-$version-macos-arm64.tgz"
[[ ! -e $work/x ]] || bad "a refused signing wrote a .update file"

# --- the stand-in ----------------------------------------------------------------------------------------------------
cat >"$work/standin.py" <<'PY'
"""The release service and GitHub's release API as far as the scripts speak to them, on the loopback address.

The service: POST /publish/<slug>/<v>/open, /<platform>/presign, PUT /r2/<id>, POST /<platform>/finalize (the publish
token as a bearer), GET /downloads/<slug> (the manifest), GET /<slug>/<v>/<platform>/<file>. Like the real one, it
checks the form of `sig` and never the signature, and stores the sha256 it is told without hashing the bytes.
GitHub: GET /gh/repos/<owner>/<repo>/releases (a draft listed only with the token) and /releases/assets/<id>, which
redirects to another host name (localhost) as GitHub does to its download host. The state is files under argv[1],
which the selftest changes to make each failure. Every request is logged with the credential it carried."""
import hashlib, http.server, json, os, re, sys, threading

STATE, PUBLISH_TOKEN, GITHUB_TOKEN, PORT_FILE = sys.argv[1:5]
SLUG = "devtab-companion"
SIG = re.compile(r"^dtc1:[0-9a-f]{16}:[A-Za-z0-9+/]{86}==$")
PLATFORMS = {"macos-aarch64", "macos-x64", "linux-aarch64", "linux-x64", "windows-x64"}
FORMATS = {"tar.gz", "zip", "dmg", "deb", "rpm", "AppImage", "nsis", "msi", "pkg", "exe"}
lock = threading.Lock()
port = 0


def state(*parts):
    return os.path.join(STATE, *parts)


def load():
    try:
        with open(state("service.json")) as f:
            return json.load(f)
    except FileNotFoundError:
        return {"releases": {}, "presigned": {}}


def save(value):
    with open(state("service.json.tmp"), "w") as f:
        json.dump(value, f, indent=1)
    os.replace(state("service.json.tmp"), state("service.json"))


def modes():
    try:
        with open(state("modes")) as f:
            return set(f.read().split())
    except FileNotFoundError:
        return set()


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def log(self):
        auth = self.headers.get("Authorization") or ""
        who = "none"
        if auth == "Bearer " + PUBLISH_TOKEN:
            who = "publish-token"
        elif auth == "Bearer " + GITHUB_TOKEN:
            who = "github-token"
        elif auth:
            who = "other"
        with lock, open(state("requests.log"), "a") as f:
            f.write("%s %s %s auth=%s\n" % (self.command, self.headers.get("Host"), self.path.split("?")[0], who))

    def reply(self, status, body=b"", kind="application/json", headers=()):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for name, value in headers:
            self.send_header(name, value)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def read_body(self):
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def base(self, host="127.0.0.1"):
        return "http://%s:%d" % (host, port)

    def do_POST(self):
        self.log()
        body = self.read_body()
        match = re.fullmatch(r"/publish/%s/([^/]+)/(?:open|([^/]+)/(presign|finalize))" % SLUG, self.path)
        if not match:
            return self.reply(404, {"error": "not found"})
        if self.headers.get("Authorization") != "Bearer " + PUBLISH_TOKEN:
            return self.reply(401, {"error": "unauthorized"})
        try:
            data = json.loads(body)
        except ValueError:
            return self.reply(400, {"error": "not json"})
        version, platform, step = match.groups()
        with lock:
            service = load()
            releases = service["releases"]
            if step is None:
                if not set(data.get("expected_platforms") or []) <= PLATFORMS or data.get("channel") not in ("stable", "beta"):
                    return self.reply(400, {"error": "bad open"})
                release = releases.setdefault(version, {"expected": data["expected_platforms"], "files": {}})
                release["channel"] = data["channel"]
                release["git_tag"] = data.get("git_tag")
                save(service)
                return self.reply(200, {"ok": True})
            release = releases.get(version)
            if release is None:
                return self.reply(404, {"error": "version not opened"})
            if platform not in release["expected"]:
                return self.reply(400, {"error": "platform not expected"})
            if step == "presign":
                key = hashlib.sha256(("%s/%s/%s/%d" % (version, platform, data.get("filename"), len(service["presigned"]))).encode()).hexdigest()[:20]
                service["presigned"][key] = {"version": version, "platform": platform, "filename": data.get("filename")}
                save(service)
                return self.reply(200, {"url": self.base() + "/r2/" + key})
            if not SIG.match(str(data.get("sig") or "")):
                return self.reply(400, {"error": "sig does not match the pattern"})
            if data.get("format") not in FORMATS or not isinstance(data.get("size"), int):
                return self.reply(400, {"error": "bad format or size"})
            uploaded = [key for key, p in service["presigned"].items()
                        if p == {"version": version, "platform": platform, "filename": data.get("filename")}
                        and os.path.exists(state("objects", key))]
            if not uploaded:
                return self.reply(400, {"error": "not uploaded"})
            slot = "%s/%s" % (platform, data["format"])
            held = release["files"].get(slot)
            if held and held["filename"] != data["filename"]:
                return self.reply(409, {"error": "another file in this slot"})
            release["files"][slot] = {"filename": data["filename"], "sha256": data.get("sha256"), "size": data["size"],
                                      "format": data["format"], "sig": data["sig"], "object": uploaded[-1]}
            save(service)
            return self.reply(201, {"ok": True})

    def do_PUT(self):
        self.log()
        body = self.read_body()
        match = re.fullmatch(r"/r2/([0-9a-f]+)", self.path)
        with lock:
            if not match or match.group(1) not in load()["presigned"]:
                return self.reply(403, "", "text/plain")
            os.makedirs(state("objects"), exist_ok=True)
            with open(state("objects", match.group(1)), "wb") as f:
                f.write(body)
        return self.reply(200, "", "text/plain")

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        self.log()
        path = self.path.split("?")[0]
        with lock:
            service = load()
        if path == "/downloads/" + SLUG:
            versions = []
            for version, release in service["releases"].items():
                assets = []
                for slot, held in sorted(release["files"].items()):
                    platform = slot.split("/")[0]
                    os_name, arch = platform.split("-")
                    asset = {"os": os_name, "arch": arch, "format": held.get("format"), "filename": held["filename"],
                             "url": "%s/%s/%s/%s/%s" % (self.base(), SLUG, version, platform, held["filename"]),
                             "size": held.get("size"), "sha256": held.get("sha256"), "sig": held.get("sig"),
                             "built_at": "2026-12-01T00:00:00.000Z"}
                    assets.append({key: value for key, value in asset.items() if value is not None})
                complete = {slot.split("/")[0] for slot in release["files"]} >= set(release["expected"])
                versions.append({"version": version, "channel": release["channel"], "released_at": "2026-12-01T00:00:00.000Z",
                                 "status": "complete" if complete else "building", "assets": assets})
            manifest = {"slug": SLUG, "updated_at": "2026-12-01T00:00:00.000Z", "latest_by_platform": {}, "versions": versions}
            if "big-manifest" in modes():
                manifest["padding"] = "x" * 300000
            return self.reply(200, manifest)
        match = re.fullmatch(r"/%s/([^/]+)/([^/]+)/([^/]+)" % SLUG, path)
        if match:
            version, platform, name = match.groups()
            for slot, held in service["releases"].get(version, {}).get("files", {}).items():
                if slot.startswith(platform + "/") and held["filename"] == name:
                    if "redirect-files" in modes():
                        return self.reply(302, "", "text/plain", [("Location", self.base() + "/r2/" + held["object"])])
                    with open(state("objects", held["object"]), "rb") as f:
                        return self.reply(200, f.read(), "application/octet-stream")
            return self.reply(404, {"error": "not found"})
        authorized = self.headers.get("Authorization") == "Bearer " + GITHUB_TOKEN
        releases = []
        folder = state("github")
        for number, tag in enumerate(sorted(os.listdir(folder)) if os.path.isdir(folder) else []):
            draft = os.path.exists(os.path.join(folder, tag, ".draft"))
            names = sorted(n for n in os.listdir(os.path.join(folder, tag)) if not n.startswith("."))
            releases.append((1000 * (number + 1), tag, draft, names))
        match = re.fullmatch(r"/gh/repos/[^/]+/[^/]+/releases", path)
        if match:
            listed = []
            for number, tag, draft, names in releases:
                if draft and not authorized:
                    continue
                listed.append({"id": number, "tag_name": tag, "draft": draft, "prerelease": False, "assets": [
                    {"id": number + i + 1, "name": name, "size": os.path.getsize(os.path.join(folder, tag, name)),
                     "url": "%s/gh/repos/owner/companion/releases/assets/%d" % (self.base(), number + i + 1)}
                    for i, name in enumerate(names)]})
            return self.reply(200, listed)
        match = re.fullmatch(r"/gh/repos/[^/]+/[^/]+/releases/assets/(\d+)", path)
        if match:
            for number, tag, draft, names in releases:
                for i, name in enumerate(names):
                    if number + i + 1 == int(match.group(1)) and (authorized or not draft):
                        return self.reply(302, "", "text/plain",
                                          [("Location", "%s/objects/%s/%s" % (self.base("localhost"), tag, name))])
            return self.reply(404, {"message": "Not Found"})
        match = re.fullmatch(r"/objects/([^/]+)/([^/]+)", path)
        if match and os.path.isfile(os.path.join(folder, *match.groups())):
            with open(os.path.join(folder, *match.groups()), "rb") as f:
                return self.reply(200, f.read(), "application/octet-stream")
        return self.reply(404, {"error": "not found"})


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
server.daemon_threads = True
port = server.server_address[1]
with open(PORT_FILE + ".tmp", "w") as f:
    f.write(str(port))
os.replace(PORT_FILE + ".tmp", PORT_FILE)
server.serve_forever()
PY
mkdir -p "$work/state"
publish_token=selftest-publish-token
github_token=selftest-github-token
python3 -I "$work/standin.py" "$work/state" "$publish_token" "$github_token" "$work/port" &
standin=$!
# A wait for what must come, guarded only against a hang.
for ((tries = 0; tries < 1200; tries++)); do
  [[ -s $work/port ]] && break
  kill -0 "$standin" 2>/dev/null || bad "the stand-in did not start"
  sleep 0.1
done
[[ -s $work/port ]] || bad "the stand-in did not say its port"
port="$(cat "$work/port")"
service="http://127.0.0.1:$port"
ok "the stand-in answers on $service"

# --- publishing ----------------------------------------------------------------------------------------------------
export DEVTAB_UPDATE_SERVICE_URL="$service" RELEASES_PUBLISH_TOKEN="$publish_token" TAG="v$version"
export EXPECTED_PLATFORMS="$update_platforms" GIT_SHA=0123456789abcdef0123456789abcdef01234567
linux="$work/dist/devtab-$version-linux-x86_64.tar.gz"
mac="$work/dist/devtab-$version-macos-arm64.tar.gz"
/bin/cp -f "$linux" "$work/changed.tar.gz"
printf 'x' >>"$work/changed.tar.gz"
mkdir -p "$work/changed"
/bin/cp -f "$work/changed.tar.gz" "$work/changed/$(basename "$linux")"
refuses "is not the" -- "$BASH" "$S/publish.sh" "$work/changed/$(basename "$linux")" "$linux.update"
refuses "states devtab-$version-macos-arm64.tar.gz" -- "$BASH" "$S/publish.sh" "$linux" "$mac.update"
refuses "RELEASES_PUBLISH_TOKEN is not set" -- env RELEASES_PUBLISH_TOKEN= "$BASH" "$S/publish.sh" "$linux" "$linux.update"
refuses "is not https" -- env DEVTAB_UPDATE_SERVICE_URL=http://releases.example "$BASH" "$S/publish.sh" "$linux" \
  "$linux.update"
refuses "does not name linux-x64" -- env EXPECTED_PLATFORMS=macos-aarch64 "$BASH" "$S/publish.sh" "$linux" \
  "$linux.update"
[[ ! -e $work/state/requests.log ]] || bad "a refused publishing asked the service"
refuses "open answered HTTP 401" -- env RELEASES_PUBLISH_TOKEN=wrong "$BASH" "$S/publish.sh" "$linux" "$linux.update"
for archive in "${archives[@]}"; do
  run "$BASH" "$S/publish.sh" "$archive" "$archive.update"
  grep -q "^published " "$work/out" || bad "publish.sh did not say it published $(basename "$archive")"
done
ok "publish.sh: the five archives opened, presigned, uploaded and finalized with their signatures"
run "$BASH" "$S/publish.sh" "$linux" "$linux.update"
ok "publish.sh again replaces a file in place"
/bin/cp -f "$work/state/service.json" "$work/service.json"
python3 -I -c 'import json, sys
s = json.load(open(sys.argv[1])); s["releases"]["0.3.0"]["files"]["linux-x64/tar.gz"]["filename"] = "devtab-old.tar.gz"
json.dump(s, open(sys.argv[1], "w"))' "$work/state/service.json"
refuses "under another file name" -- "$BASH" "$S/publish.sh" "$linux" "$linux.update"
/bin/cp -f "$work/service.json" "$work/state/service.json"

# --- GitHub's draft release, with what `gh release upload` would put there ------------------------------------------
mkdir -p "$work/state/github/v$version"
touch "$work/state/github/v$version/.draft"
for archive in "${archives[@]}"; do
  /bin/cp -f "$archive" "$archive.update" "$work/state/github/v$version/"
done

# --- reading back --------------------------------------------------------------------------------------------------
unset RELEASES_PUBLISH_TOKEN
export DEVTAB_UPDATE_GITHUB_REPO=owner/companion GITHUB_API_URL="$service/gh" GH_TOKEN="$github_token"
: >"$work/state/requests.log"
run "$BASH" "$S/verify-served.sh" "$version" "${archives[@]}"
grep -q "verify-served: $version verified" "$work/out" || bad "verify-served.sh did not say verified"
[[ "$(grep -c 'signature: verified with working-' "$work/out")" -eq 10 ]] || bad "not ten signatures verified"
ok "verify-served.sh: the service's five files and GitHub's five .update files verified, the same in both"
grep -q '^GET localhost' "$work/state/requests.log" || bad "GitHub's download was not redirected to another host"
! grep -v '^GET 127.0.0.1:[0-9]* /gh/' "$work/state/requests.log" | grep -q 'auth=github-token' ||
  bad "the GitHub token was sent somewhere but GitHub's API"
! grep -q 'auth=publish-token' "$work/state/requests.log" || bad "verify-served.sh sent the publish token"
ok "verify-served.sh sends the GitHub token to GitHub's API alone, nothing to the service"
run env DEVTAB_UPDATE_GITHUB_REPO= "$BASH" "$S/verify-served.sh" "$version" "${archives[@]}"
run env DEVTAB_UPDATE_SERVICE_URL= "$BASH" "$S/verify-served.sh" "$version" "${archives[@]}"
ok "verify-served.sh reads one source alone when the build has one"

refuses "GitHub has no release v$version" -- env GH_TOKEN= "$BASH" "$S/verify-served.sh" "$version"
refuses "nothing to read" -- env DEVTAB_UPDATE_SERVICE_URL= DEVTAB_UPDATE_GITHUB_REPO= "$BASH" "$S/verify-served.sh" \
  "$version"

# Each change below is one a companion would refuse, or one that makes the two sources differ; each is undone. Each
# reads the one source it changes.
service_only=(env DEVTAB_UPDATE_GITHUB_REPO= "$BASH" "$S/verify-served.sh" "$version")
github_only=(env DEVTAB_UPDATE_SERVICE_URL= "$BASH" "$S/verify-served.sh" "$version")
object="$(python3 -I -c 'import json, sys
print(json.load(open(sys.argv[1]))["releases"]["0.3.0"]["files"]["linux-x64/tar.gz"]["object"])' "$work/state/service.json")"
/bin/cp -f "$work/state/objects/$object" "$work/object"
printf 'x' >>"$work/state/objects/$object"
refuses "bytes, its statement says" -- "${service_only[@]}"
/bin/cp -f "$work/object" "$work/state/objects/$object"

edit_service() { # <python statement on `f`, the linux file's record>
  python3 -I -c 'import json, sys
s = json.load(open(sys.argv[1])); f = s["releases"]["0.3.0"]["files"]["linux-x64/tar.gz"]
exec(sys.argv[2])
json.dump(s, open(sys.argv[1], "w"))' "$work/state/service.json" "$1"
}
stranger_der="$(key_der_hex "$work/private/stranger.pem" private OPENSSL_PASSWORD)"
ossl pkeyutl -sign -rawin -inkey "$work/private/stranger.pem" \
  -passin env:OPENSSL_PASSWORD -in "$work/statements/$(basename "$linux")" -out "$work/stranger.sig"
stranger_sig="dtc1:$(key_id_of "$stranger_der"):$(ossl base64 -A -in "$work/stranger.sig")"
edit_service "f['sig'] = '$stranger_sig'"
refuses "which is not committed" -- "${service_only[@]}"
/bin/cp -f "$work/service.json" "$work/state/service.json"
edit_service "f['size'] += 1"
refuses "the signature does not verify" -- "${service_only[@]}"
/bin/cp -f "$work/service.json" "$work/state/service.json"
edit_service "f['sha256'] = f['sha256'].upper()"
refuses "its fields cannot be stated" -- "${service_only[@]}"
/bin/cp -f "$work/service.json" "$work/state/service.json"
edit_service "del f['sig']"
refuses "the manifest has no sig" -- "${service_only[@]}"
/bin/cp -f "$work/service.json" "$work/state/service.json"
python3 -I -c 'import json, sys
s = json.load(open(sys.argv[1])); s["releases"]["0.3.0"]["channel"] = "beta"
json.dump(s, open(sys.argv[1], "w"))' "$work/state/service.json"
refuses "the channel is beta, not stable" -- "${service_only[@]}"
/bin/cp -f "$work/service.json" "$work/state/service.json"
echo redirect-files >"$work/state/modes"
refuses "answered HTTP 302" -- "${service_only[@]}"
echo big-manifest >"$work/state/modes"
refuses "over the 256 KiB" -- "${service_only[@]}"
rm -f "$work/state/modes"
refuses "is not what the service states" -- "${service_only[@]}" "$work/changed/$(basename "$linux")"
refuses "(the companion refuses it)" -- env DEVTAB_UPDATE_SERVICE_URL="http://localhost:$port" \
  DEVTAB_UPDATE_GITHUB_REPO= "$BASH" "$S/verify-served.sh" "$version"

release="$work/state/github/v$version"
mv "$release/$(basename "$linux").update" "$work/held.update"
refuses "has no $(basename "$linux").update beside it" -- "${github_only[@]}"
/bin/cp -f "$mac.update" "$release/$(basename "$linux").update"
refuses "names devtab-$version-macos-arm64.tar.gz" -- "${github_only[@]}"
# Signed by the backup key, which is committed: GitHub's file verifies, but it is not what the service serves.
DEVTAB_UPDATE_SIGNING_KEY_PASSWORD="$password-b" "$BASH" "$S/sign.sh" "$work/statements/$(basename "$linux")" \
  "$work/private/backup.pem" "$release/$(basename "$linux").update" >/dev/null
refuses "the two sources state or sign it differently" -- "$BASH" "$S/verify-served.sh" "$version"
grep -q "signature: verified with $(basename "$backup_pem")" "$work/out" ||
  bad "the backup key's signature was not verified"
mv "$work/held.update" "$release/$(basename "$linux").update"
printf 'x' >>"$release/$(basename "$linux")"
refuses "bytes, its statement says" -- "${github_only[@]}"
/bin/cp -f "$linux" "$release/"
rm "$release/$(basename "$mac")"
refuses "is on the release without its archive" -- "${github_only[@]}"
/bin/cp -f "$mac" "$release/"
run "$BASH" "$S/verify-served.sh" "$version" "${archives[@]}"
ok "verify-served.sh passes again once every change is undone"

echo "selftest: $checks checks passed"
