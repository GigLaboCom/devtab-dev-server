#!/usr/bin/env bash
#
# Runs the release's scripts on this machine against stand-ins, and checks what they do and that each refusal refuses:
#
#   scripts/release/selftest.sh
#
#   - shellcheck of them, when it is here (DEVTAB_SHELLCHECK=required: its absence fails);
#   - check-archive.py on small stand-in archives of all five systems, and on ones with a leaked path, a foreign
#     owner, another processor, a missing program, another update address, another team;
#   - import/statement.sh: written, signed, verified; another key, another file, another commit, other inputs, a
#     changed line and an unknown builder refused;
#   - a release from end to end as the workflow runs it (draft.sh, origin.sh, import/put.sh, status.sh): without a
#     macOS archive it waits, archives are handed over and accepted, and it is published; both builders delivering;
#     an archive dropped and replaced; published without macOS on a person's word; a published release closed;
#   - macos/resolve.sh on a small repository, and the refusals of macos/build.sh that come before a build;
#   - install/smoke.sh with a stand-in companion, and with one that tries to stop the real one.
#
# GitHub is a stand-in `gh` that keeps a release in a folder: nothing reaches the network, the keychain, launchd or
# systemd. The builder's key is made for the run. Not tried here: a real build, Apple's signature and notarization,
# and GitHub's own attestations.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
root="$(cd "$here/../.." && pwd -P)"
work="$(mktemp -d "${TMPDIR:-/tmp}/devtab-release-selftest.XXXXXX")"
work="$(cd "$work" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export TMPDIR="$work/tmp"
mkdir -p "$TMPDIR"

checks=0
ok() { checks=$((checks + 1)); }
bad() {
  echo "selftest: FAILED: $*" >&2
  if [[ -s $work/out ]]; then { echo "--- output:"; cat "$work/out"; } >&2; fi
  exit 1
}
passes() { "$@" >"$work/out" 2>&1 || bad "should pass: $*"; ok; }
# Runs the rest, which must fail and say $1.
refuses() {
  local said="$1"
  shift
  if "$@" >"$work/out" 2>&1; then bad "should refuse ($said): $*"; fi
  grep -qF -- "$said" "$work/out" || bad "refused without saying \"$said\": $*"
  ok
}
says() { grep -qF -- "$1" "$work/out" || bad "does not say \"$1\""; ok; }

for tool in python3 ssh-keygen git; do
  command -v "$tool" >/dev/null || { echo "selftest: SKIPPED, no $tool on this machine"; exit 0; }
done
scripts=("$here"/*.sh "$here"/import/*.sh "$here"/macos/*.sh "$here"/install/*.sh)
if command -v shellcheck >/dev/null 2>&1; then
  (cd "$root" && shellcheck -x "${scripts[@]}") || bad "shellcheck of scripts/release/"
  echo "selftest: shellcheck passed"
elif [[ ${DEVTAB_SHELLCHECK:-} == required ]]; then
  bad "shellcheck is not on PATH, and DEVTAB_SHELLCHECK=required"
else
  echo "selftest: shellcheck SKIPPED, not on this machine"
fi

version=9.8.7
commit=0123456789abcdef0123456789abcdef01234567
repo=owner/devtab-dev-server
team=ABCDE12345

# ---- stand-in archives ----
cat >"$work/archive.py" <<'PY'
"""archive.py <folder> <version> <system> <inputs> [<change>...]: a small archive that is laid out as a release's."""
import io, struct, sys, tarfile, zipfile
folder, version, system, inputs = sys.argv[1:5]
changes = set(sys.argv[5:])
os_, arch = system.split("-")
given = "\n".join(line.rstrip("\n").split("=", 1)[1] for line in open(inputs)).encode()
if "other-address" in changes:
    given = given.replace(b"releases.example", b"elsewhere.example")
if "other-processor" in changes:
    arch = {"arm64": "x86_64", "x86_64": "arm64"}[arch]
team = b"ZZZZZ99999" if "other-team" in changes else b"ABCDE12345"

def macho():
    ident, name = b"dev.devtab\0", team + b"\0"
    directory = struct.pack(">9I4BI", 0xFADE0C02, 0, 0x20400, 0x10000, 0, 48 + 4, 0, 0, 0, 32, 2, 0, 12, 0)
    directory += struct.pack(">II", 0, 48 + 4 + len(ident)) [:8]
    directory = directory[:44] + struct.pack(">II", 0, 52 + len(ident)) + ident + name
    directory = directory[:4] + struct.pack(">I", len(directory)) + directory[8:]
    wrapper = struct.pack(">II", 0xFADE0B01, 16) + b"certsign"
    head = 12 + 16
    blob = struct.pack(">III", 0xFADE0CC0, head + len(directory) + len(wrapper), 2)
    blob += struct.pack(">IIII", 0, head, 0x10000, head + len(directory)) + directory + wrapper
    minos = (27 << 16) if "new-system" in changes else ((11 << 16) if arch == "arm64" else (10 << 16 | 12 << 8))
    build = struct.pack("<6I", 0x32, 24, 1, minos, 15 << 16 | 5 << 8, 0)
    at = 32 + len(build) + 16
    text = given + extra
    sign = struct.pack("<4I", 0x1D, 16, at + len(text), len(blob))
    cpu = 0x0100000C if arch == "arm64" else 0x01000007
    return struct.pack("<8I", 0xFEEDFACF, cpu, 0, 2, 2, len(build) + 16, 0, 0) + build + sign + text + blob

def elf():
    return b"\x7fELF" + bytes(14) + struct.pack("<H", 183 if arch == "arm64" else 62) + given + extra

def pe():
    return b"MZ" + bytes(58) + struct.pack("<I", 64) + b"PE\0\0" + struct.pack("<H", 0x8664) + given + extra

# The last is no path: words of a list one behind another, as a linker lays them.
# In two halves each: the repository's own hook refuses a line with somebody's home folder.
extra = (b"stand-in /Us" b"ers/runner/.cargo/x.rs /ho" b"me/linuxbrew/.linuxbrew/bin "
         b"/ho" b"me/mediaDesktopDownloads/rootthe")
if "here" in changes:
    # Packed on this machine, which may be GitHub's own Mac: the runner's folder is its home folder then.
    extra = b"stand-in"
if "leak" in changes:
    extra += b" /Us" b"ers/somebody/.cargo/registry/src/x.rs"
if "unstripped" in changes:
    extra += b" /private/tmp/x/target/release/deps/devtab.core.e78f-cgu.0.rcgu.o"
make = {"macos": macho, "linux": elf, "windows": pe}[os_]
exe = ".exe" if os_ == "windows" else ""
bin_ = {name + exe: make() for name in ("devtabd", "devtab-host", "devtab", "devtab-open")}
if os_ == "macos":
    for app, program in (("Open", "devtab-open"), ("Link", "devtab-open"), ("Companion", "devtab-menubar")):
        bin_[f"helpers.noindex/DevTab.Dev {app}.app/Contents/MacOS/{program}"] = make()
elif os_ == "linux":
    bin_.update({"devtab-menubar": make(), "helpers/dev.devtab.open/devtab-open": make(),
                 "helpers/dev.devtab.link/devtab-open": make()})
else:
    bin_.update({"devtab-git.exe": make(), "devtab-menubar.exe": make(),
                 "helpers.noindex/DevTab.Dev Open/devtab-open.exe": make(),
                 "helpers.noindex/DevTab.Dev Link/devtab-open.exe": make()})
if "no-host" in changes:
    del bin_["devtab-host" + exe]
files = {"bin/" + name: data for name, data in bin_.items()}
for name in ("LICENSE", "NOTICE", "THIRD_PARTY_LICENSES.md"):
    files["bin/licenses/openidea-server/" + name] = b"words\n"
for name in ("LICENSE.md", "README.md", "CHANGELOG.md"):
    files[name] = b"words\n"
top = f"devtab-{version}-{system}"
if os_ == "windows":
    with zipfile.ZipFile(f"{folder}/{top}.zip", "w") as out:
        for name, data in files.items():
            out.writestr(f"{top}/{name}", data)
    sys.exit()
with tarfile.open(f"{folder}/{top}.tar.gz", "w:gz") as out:
    def add(name, data=None, link=None):
        info = tarfile.TarInfo(f"{top}/{name}")
        info.mode = 0o700 if "closed" in changes else 0o755
        info.uname, info.gname = ("somebody", "staff") if "owner" in changes else ("root", "wheel")
        if link:
            info.type, info.linkname = tarfile.SYMTYPE, link
            out.addfile(info)
        else:
            info.size = len(data)
            out.addfile(info, io.BytesIO(data))
    for name, data in files.items():
        add(name, data)
    add("bin/devtab-git", link="devtab")
PY
make_archive() { python3 -I "$work/archive.py" "$@"; }

export DEVTAB_RELEASE=1 DEVTAB_UPDATE_GITHUB_REPO=$repo DEVTAB_UPDATE_SERVICE_URL=https://releases.example
export DEVTAB_LINK_SOURCE=https://github.com/$repo DEVTAB_LINK_SITE=https://devtab.dev DEVTAB_LINK_ISSUES=''
inputs="$work/inputs"
"$here/inputs.sh" >"$inputs" || bad "inputs.sh"
(unset DEVTAB_LINK_SITE && refuses "DEVTAB_LINK_SITE is not set" "$here/inputs.sh") || exit 1
(export DEVTAB_RELEASE=0 && refuses "not a release build" "$here/inputs.sh") || exit 1

dist="$work/dist" check="$here/check-archive.py"
mkdir -p "$dist" "$work/changed"
for system in macos-arm64 macos-x86_64 linux-x86_64 linux-arm64 windows-x86_64; do
  make_archive "$dist" $version $system "$inputs"
  file="$(echo "$dist/devtab-$version-$system".*)"
  passes "$check" "$file" --version $version --inputs "$inputs"
  make_archive "$work/changed" $version $system "$inputs" here
  file="$(echo "$work/changed/devtab-$version-$system".*)"
  passes "$check" "$file" --version $version --inputs "$inputs" --this-machine
  rm -f "$file"
done
arm="$dist/devtab-$version-macos-arm64.tar.gz"
passes "$check" "$arm" --version $version --team $team --facts
says "team $team"
says "minos 11.0"
changed() {
  local said="$1" system="$2" file
  shift 2
  make_archive "$work/changed" $version "$system" "$inputs" "$1"
  file="$(echo "$work/changed/devtab-$version-$system".*)"
  shift
  refuses "$said" "$check" "$file" --version $version --inputs "$inputs" "$@"
  rm -f "$file"
}
changed "holds the folder of an account" macos-arm64 leak
changed "holds the folder of an account" windows-x86_64 leak
changed "is not stripped" macos-x86_64 unstripped
changed "closed to other accounts" linux-arm64 closed
changed "names the account it was packed by" macos-x86_64 owner
changed "is a program for macos-x86_64" macos-arm64 other-processor
changed "is a program for linux-arm64" linux-x86_64 other-processor
changed "no bin/devtab-host" linux-arm64 no-host
changed "was not given DEVTAB_UPDATE_SERVICE_URL" macos-arm64 other-address
changed "needs a newer macOS" macos-x86_64 new-system
changed "is signed by the team ZZZZZ99999" macos-arm64 other-team --team $team
refuses "is not a release archive of 9.8.6" "$check" "$arm" --version 9.8.6
# This machine's own home folder and the folder of the build, found and not told.
mkdir -p "$work/leak" && cp "$arm" "$work/leak/" && python3 -I - "$work/leak/$(basename "$arm")" "$HOME $root/x" <<'PY'
import io, sys, tarfile
source = tarfile.open(sys.argv[1]).getmembers()
kept = [(m, tarfile.open(sys.argv[1]).extractfile(m).read() if m.isreg() else None) for m in source]
with tarfile.open(sys.argv[1], "w:gz") as out:
    for member, data in kept:
        if member.name.endswith("README.md"):
            data += sys.argv[2].encode()
            member.size = len(data)
        out.addfile(member, io.BytesIO(data) if data is not None else None)
PY
refuses "README.md holds this account's home folder" "$check" "$work/leak/$(basename "$arm")" --version $version --this-machine
says "README.md holds the folder it was built in"
if grep -qF -- "$HOME" "$work/out"; then bad "check-archive.py prints the home folder"; fi
ok

# ---- the statement ----
statement="$here/import/statement.sh"
ssh-keygen -q -t ed25519 -N '' -C '' -f "$work/key"
ssh-keygen -q -t ed25519 -N '' -C '' -f "$work/other-key"
export DEVTAB_IMPORT_BUILDERS="$work/builders"
echo "# stand-in" >"$DEVTAB_IMPORT_BUILDERS"
refuses "nobody would accept its word" "$statement" builder "$work/key"
echo "mac-1 $team $(cut -d' ' -f1,2 "$work/key.pub")" >>"$DEVTAB_IMPORT_BUILDERS"
passes "$statement" builder "$work/key"
says "mac-1 $team"

# What macos/build.sh leaves for system $1 with the change $3, in the folder $2.
built_elsewhere() {
  local file="$2/devtab-$version-$1.tar.gz"
  mkdir -p "$2"
  make_archive "$2" $version "$1" "$inputs" ${3:+"$3"}
  rm -rf "$work/try" && mkdir "$work/try" && cp "$file" "$work/try/"
  "$here/install/render.sh" --version $version --source "$DEVTAB_LINK_SOURCE" --site "$DEVTAB_LINK_SITE" \
    --archives "$work/try" >/dev/null
  {
    echo "team $team"
    printf 'notarized yes\nsmoke native\nminos 11.0\nsdk 15.5\nsystem macOS 15.5\nxcode Xcode 16.4\nrustc 1.100.0\n'
    echo "install-sh $(shasum -a 256 "$work/try/install.sh" 2>/dev/null | cut -d' ' -f1)"
    echo "built 2026-01-02T03:04:05Z"
  } >"$work/facts"
  "$statement" write "$file" --commit "${4:-$commit}" --builder mac-1 --facts "$work/facts" --inputs "$inputs" >"$work/st"
  "$statement" sign "$work/st" "$work/key" "$file.import"
}
set_="$work/kept"
built_elsewhere macos-arm64 "$set_"
built_elsewhere macos-x86_64 "$set_"
mac="$set_/devtab-$version-macos-arm64.tar.gz"
passes "$statement" verify "$mac.import" "$mac" --commit $commit --inputs "$inputs"
says "mac-1 $team"
refuses "not from ffff" "$statement" verify "$mac.import" "$mac" --commit "$(printf 'f%.0s' $(seq 40))"
refuses "its statement is of" "$statement" verify "$mac.import" "$set_/devtab-$version-macos-x86_64.tar.gz" --commit $commit
refuses "is not the bytes" "$statement" verify "$mac.import" "$work/leak/$(basename "$mac")" --commit $commit
sed 's/releases.example/elsewhere.example/' "$inputs" >"$work/other-inputs"
refuses "built with other inputs" "$statement" verify "$mac.import" "$mac" --commit $commit --inputs "$work/other-inputs"
sed 's/^smoke native/smoke rosetta/' "$mac.import" >"$work/edited"
refuses "the signature of its statement is not mac-1's" "$statement" verify "$work/edited" "$mac" --commit $commit
sed '$d' "$mac.import" >"$work/edited"
refuses "is not a statement and its signature" "$statement" verify "$work/edited" "$mac" --commit $commit
refuses "nobody would accept its word" "$statement" sign "$work/st" "$work/other-key" "$work/edited"
echo "mac-1 $team $(cut -d' ' -f1,2 "$work/other-key.pub")" >"$work/other-builders"
refuses "is not mac-1's" env DEVTAB_IMPORT_BUILDERS="$work/other-builders" "$statement" verify "$mac.import" "$mac" --commit $commit
: >"$work/no-builders"
refuses "its builder is not in" env DEVTAB_IMPORT_BUILDERS="$work/no-builders" "$statement" verify "$mac.import" "$mac" --commit $commit

# ---- a stand-in of GitHub ----
github="$work/github"
mkdir -p "$work/bin" "$github/files" "$github/attested"
cat >"$work/bin/gh" <<'PY'
#!/usr/bin/env -S python3 -I
"""One repository with releases, kept in $FAKE_GITHUB; $FAKE_LOGIN is who asks."""
import fnmatch, hashlib, json, os, shutil, sys
home, login = os.environ["FAKE_GITHUB"], os.environ.get("FAKE_LOGIN", "somebody")
args = sys.argv[1:]
store = home + "/releases.json"
releases = json.load(open(store)) if os.path.exists(store) else []
def option(name, default=None):
    return args[args.index(name) + 1] if name in args else default
def save():
    json.dump(releases, open(store, "w"), indent=1)
def release():
    for one in releases:
        if one["tag_name"] == args[2]:
            return one
    sys.exit("release not found")
def attach(one, paths, clobber):
    for path in paths:
        name, data = os.path.basename(path), open(path, "rb").read()
        old = [a for a in one["assets"] if a["name"] == name]
        if old and not clobber:
            sys.exit(f"asset {name} already exists")
        one["assets"] = [a for a in one["assets"] if a["name"] != name]
        shutil.copy(path, f"{home}/files/{one['tag_name']}-{name}")
        number = 1 + max([a["id"] for r in releases for a in r["assets"]] or [0])
        one["assets"].append({"id": number, "name": name, "size": len(data), "uploader": {"login": login},
                              "digest": "sha256:" + hashlib.sha256(data).hexdigest()})
def words():  # what is neither an option nor its value
    found, skip = [], False
    for word in args[3:]:
        if skip: skip = False
        elif word in ("--clobber", "--draft", "--prerelease", "--verify-tag", "--yes", "--draft=false"): pass
        elif word.startswith("--"): skip = True
        else: found.append(word)
    return found
what = " ".join(args[:2])
if args[0] == "api":
    path = args[1].split("?")[0]
    if path.endswith("/releases"):
        print(json.dumps(releases))
    elif "/commits/" in path:
        tags = json.load(open(home + "/tags.json"))
        print(tags.get(path.split("/")[-1]) or sys.exit("HTTP 422"))
    elif path.endswith("/releases/latest"):
        print("v9.8.6")
    elif path.endswith("/actions/variables"):
        print("DEVTAB_UPDATE_SERVICE_URL=" + os.environ.get("FAKE_SERVICE", "https://releases.example"))
        print("DEVTAB_LINK_SITE=https://devtab.dev")
    else:
        sys.exit("no such address: " + path)
elif what == "run list":
    print(os.environ.get("FAKE_RUN", ""))
elif what == "workflow run":
    open(home + "/dispatched", "a").write(" ".join(args[2:]) + "\n")
elif what == "release download":
    one = release()
    found = [a["name"] for a in one["assets"] if fnmatch.fnmatch(a["name"], option("--pattern"))]
    if not found:
        sys.exit("no assets match the file pattern")
    for name in found:
        shutil.copy(f"{home}/files/{one['tag_name']}-{name}", f"{option('--dir')}/{name}")
elif what == "release create":
    if any(r["tag_name"] == args[2] for r in releases):
        sys.exit("a release with the same tag name already exists")
    one = {"tag_name": args[2], "name": option("--title"), "draft": "--draft" in args, "assets": [],
           "prerelease": "--prerelease" in args, "author": {"login": login}, "html_url": "https://example/r",
           "notes": open(option("--notes-file")).read()}
    releases.append(one)
    attach(one, words(), False)
    save()
elif what == "release upload":
    attach(release(), words(), "--clobber" in args)
    save()
elif what == "release edit":
    one = release()
    one["name"] = option("--title", one["name"])
    if "--draft=false" in args:
        one["draft"] = False
    save()
elif what == "release delete-asset":
    one = release()
    one["assets"] = [a for a in one["assets"] if a["name"] != args[3]]
    save()
elif what == "attestation verify":
    digest = hashlib.sha256(open(args[2], "rb").read()).hexdigest()
    kind = option("--predicate-type")
    path = f"{home}/attested/{digest}.json"
    said = json.load(open(path)) if os.path.exists(path) else []
    said = [s["result"] for s in said if s["kind"] == kind and s["ref"] == option("--source-ref")
            and s["commit"] == option("--source-digest")]
    if not said:
        sys.exit("Error: HTTP 404: Not Found")
    print(json.dumps(said))
else:
    sys.exit("the stand-in does not know: " + " ".join(args))
PY
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" FAKE_GITHUB="$github" GITHUB_REPOSITORY=$repo
unset GITHUB_ACTIONS
echo "{\"v$version\": \"$commit\"}" >"$github/tags.json"
# The workflow's attestations: of what was built ($1 a file), of what was imported ($2 its predicate).
attest() {
  python3 -I - "$github/attested" "$1" "${2:-}" "v$version" $commit <<'PY'
import hashlib, json, os, sys
folder, file, predicate, tag, commit = sys.argv[1:]
path = f"{folder}/{hashlib.sha256(open(file, 'rb').read()).hexdigest()}.json"
said = json.load(open(path)) if os.path.exists(path) else []
kind = "https://devtab.dev/attestations/imported-archive/v1" if predicate else "https://slsa.dev/provenance/v1"
said.append({"kind": kind, "ref": "refs/tags/" + tag, "commit": commit, "result": {"verificationResult": {"statement": {
    "predicateType": kind, "predicate": json.load(open(predicate)) if predicate else {}}}}})
json.dump(said, open(path, "w"))
PY
}
state_of() { python3 -I -c '
import json, sys
one = json.load(open(sys.argv[1]))[0]
print("draft" if one["draft"] else "published", "|", one["name"], "|",
      " ".join(sorted(a["name"] for a in one["assets"])), "|",
      " ".join(sorted({a["uploader"]["login"] for a in one["assets"]})))' "$github/releases.json"; }
output() { sed -n "s/^$1=//p" "$work/taken"; }
# The workflow's job `release`, with this run's builds in the folder $1 and the word $2.
job_release() {
  local file
  export FAKE_LOGIN='github-actions[bot]'
  "$here/draft.sh" take $version --commit $commit --work "$work/draft" --inputs "$inputs" --built "$1" \
    --without-macos "${2:-}" >"$work/taken" 2>"$work/out" || { export FAKE_LOGIN=somebody; return 1; }
  if [[ "$(output state)" != published ]]; then
    "$here/install/render.sh" --version $version --source "$DEVTAB_LINK_SOURCE" --site "$DEVTAB_LINK_SITE" \
      --archives "$work/draft/release" >/dev/null
    (cd "$work/draft/release" && shasum -a 256 devtab-* install.sh >SHA256SUMS)
    for file in "$work"/draft/built/devtab-* "$work/draft/release/install.sh"; do
      [[ ! -f $file ]] || attest "$file"
    done
    for file in "$work"/draft/imported/devtab-*; do
      [[ ! -f $file ]] || attest "$file" "$work/draft/predicate.json"
    done
    echo notes >"$work/notes"
    "$here/draft.sh" put $version --work "$work/draft" --notes "$work/notes" --without-macos "${2:-}" >>"$work/out" 2>&1 ||
      { export FAKE_LOGIN=somebody; return 1; }
  fi
  export FAKE_LOGIN=somebody
}
new_github() { rm -f "$github/releases.json" "$github"/files/* "$github"/attested/* "$github/dispatched"; }
is() { [[ $1 == "$2" ]] || bad "expected '$2', got '$1'"; ok; }
export FAKE_LOGIN=somebody

# ---- a release GitHub has no Mac for ----
new_github
linux="$work/linux-only"
mkdir -p "$linux" && cp "$dist"/devtab-*-linux-* "$dist"/devtab-*-windows-* "$linux/"
refuses "has no draft of v$version" "$here/import/put.sh" "$set_" --yes
passes "$here/status.sh" $version
says "The run ended before the draft"
job_release "$linux" || bad "the job release without a macOS archive"
is "$(output held) $(output missing)" "true macos-arm64 macos-x86_64"
is "$(state_of | cut -d'|' -f1,2)" "draft | v$version (waits for macos-arm64, macos-x86_64) "
refuses "it waits, and is not published" "$here/draft.sh" publish $version
FAKE_SERVICE='' passes "$here/status.sh" $version
says "It waits for macos-arm64 macos-x86_64"
says "-f without_macos=$version"
FAKE_SERVICE='' FAKE_RUN="in_progress  push https://example/1" passes "$here/status.sh" $version
says "The workflow is running"
# Run again with nothing new: the same draft.
before="$(state_of)"
job_release "$work/nothing" || bad "the job release again"
is "$(state_of)" "$before"

# Handing over: each refusal, then for real.
FAKE_SERVICE=https://elsewhere.example refuses "built with other inputs" "$here/import/put.sh" "$set_" --yes
echo "{\"v$version\": \"ffffffffffffffffffffffffffffffffffffffff\"}" >"$github/tags.json"
refuses "these archives are of $commit" "$here/import/put.sh" "$set_" --yes
echo "{\"v$version\": \"$commit\"}" >"$github/tags.json"
refuses "nothing was sent" "$here/import/put.sh" "$set_" </dev/null
passes "$here/import/put.sh" "$set_" --yes --go
is "$(cat "$github/dispatched")" "release.yml --repo $repo --ref v$version"
FAKE_SERVICE='' passes "$here/status.sh" $version
says "handed over, not accepted yet"
says "Have the workflow accept what was handed over"
job_release "$work/nothing" || bad "the job release with what was handed over"
is "$(output held) $(output imported) $(output built) $(output smoke)" 'false 2 0 ["ubuntu-24.04"]'
is "$(state_of)" "draft | v$version | SHA256SUMS devtab-$version-linux-arm64.tar.gz devtab-$version-linux-x86_64.tar.gz devtab-$version-macos-arm64.tar.gz devtab-$version-macos-x86_64.tar.gz devtab-$version-windows-x86_64.zip install.sh | github-actions[bot]"
passes "$here/origin.sh" "$mac" --version $version --commit $commit --inputs "$inputs"
is "$(cat "$work/out")" "imported mac-1 native"
passes "$here/origin.sh" "$linux/devtab-$version-linux-arm64.tar.gz" --version $version --commit $commit
is "$(cat "$work/out")" "built"
refuses "nor as imported by this release" "$here/origin.sh" "$arm" --version $version --commit $commit
refuses "its builder is not in" env DEVTAB_IMPORT_BUILDERS="$work/no-builders" "$here/origin.sh" "$mac" --version $version --commit $commit
"$here/status.sh" $version >"$work/out" 2>&1 || true
says "imported: mac-1"
says "It is complete and not published"
passes "$here/draft.sh" publish $version

# ---- published: closed ----
is "$(state_of | cut -d'|' -f1,2)" "published | v$version "
refuses "takes no files" "$here/import/put.sh" "$set_" --yes
refuses "its files stay as they are" "$here/draft.sh" drop $version macos-arm64
before="$(state_of)"
job_release "$dist" || bad "the job release of a published release"
is "$(output state) $(output held) $(output release)" "published false macos-arm64 macos-x86_64 linux-x86_64 linux-arm64 windows-x86_64"
is "$(state_of)" "$before"
refuses "is published: nothing on it is replaced" "$here/draft.sh" put $version --work "$work/draft" --notes "$work/notes"
refuses "published without the update of macos-arm64" "$here/status.sh" $version

# ---- both deliver: GitHub's own goes first, and the other is named ----
new_github
job_release "$linux" || bad "the job release, second release"
passes "$here/import/put.sh" "$set_" --yes
job_release "$dist" || bad "the job release with both"
says "Two archives of macos-arm64"
is "$(output imported) $(output built) $(output smoke)" '0 2 ["ubuntu-24.04","macos-15"]'
passes "$here/origin.sh" "$arm" --version $version --commit $commit
is "$(cat "$work/out")" "built"
if [[ "$(state_of)" == *incoming* ]]; then bad "what was handed over is still on the draft"; fi
refuses "needs none of these" "$here/import/put.sh" "$set_" --yes
# Replaced on a person's word: dropped, and handed over.
passes "$here/draft.sh" drop $version macos-arm64
refuses "has nothing of macos-arm64" "$here/draft.sh" drop $version macos-arm64
job_release "$work/nothing" || bad "the job release after a drop"
is "$(output held) $(output missing)" "true macos-arm64"
passes "$here/import/put.sh" "$set_" --yes
job_release "$dist" || bad "the job release with a build and a hand-over again"
is "$(output held) $(output built) $(output imported)" "false 1 0"

# ---- what a person puts on the draft past the scripts ----
new_github
job_release "$linux" || bad "the job release, third release"
gh release upload v$version "$arm" --repo $repo
if job_release "$work/nothing"; then bad "an archive nobody attested was accepted"; fi
says "this workflow did not put it there"
passes "$here/draft.sh" drop $version macos-arm64
cp "$mac" "$work/incoming-$(basename "$mac")"
gh release upload v$version "$work/incoming-$(basename "$mac")" --repo $repo
if job_release "$work/nothing"; then bad "an archive without a statement was accepted"; fi
says "was handed over without its statement"
passes "$here/draft.sh" drop $version macos-arm64
# A statement that is true, of an archive that is not what a release may carry.
built_elsewhere macos-arm64 "$work/leaky" leak
cp "$work/leaky/$(basename "$mac")" "$work/incoming-$(basename "$mac")"
cp "$work/leaky/$(basename "$mac").import" "$work/incoming-$(basename "$mac").import"
gh release upload v$version "$work/incoming-$(basename "$mac")" "$work/incoming-$(basename "$mac").import" --repo $repo
if job_release "$work/nothing"; then bad "an archive with a leaked path was accepted"; fi
says "holds the folder of an account"
passes "$here/draft.sh" drop $version macos-arm64

# ---- without macOS, on a person's word ----
if job_release "$work/nothing" 9.8.6; then bad "another version was taken for the word"; fi
says "the version is typed"
job_release "$work/nothing" $version || bad "the job release without macOS"
is "$(output held) $(output release)" "false linux-x86_64 linux-arm64 windows-x86_64"
is "$(state_of | cut -d'|' -f1,2)" "draft | v$version "
passes "$here/draft.sh" publish $version
# Linux has no wait: no draft at all.
new_github
if job_release "$work/nothing"; then bad "a release without Linux was opened"; fi
says "a release has no wait for Linux"
[[ ! -f $github/releases.json ]] || bad "a draft was opened without Linux"
ok

# ---- which commit ----
clone="$work/clone"
git init -q -b main "$work/origin"
in_origin() { git -C "$work/origin" -c user.name=x -c user.email=x@example.com -c commit.gpgsign=false -c tag.gpgsign=false "$@"; }
printf '[workspace.package]\nversion = "%s"\n' $version >"$work/origin/Cargo.toml"
printf '# Changes\n\n## %s\n\n- words\n' $version >"$work/origin/CHANGELOG.md"
in_origin add . && in_origin commit -q -m one
first="$(in_origin rev-parse HEAD)"
in_origin commit -q --allow-empty -m two
second="$(in_origin rev-parse HEAD)"
in_origin checkout -q -b aside && in_origin commit -q --allow-empty -m three
aside="$(in_origin rev-parse HEAD)"
git clone -q "$work/origin" "$clone"
passes "$here/macos/resolve.sh" "${first:0:10}" --clone "$clone"
is "$(cat "$work/out")" "commit $first
version $version
tag none yet"
in_origin tag -a v$version -m x "$second" && git -C "$clone" fetch -q --tags
passes "$here/macos/resolve.sh" "$second" --clone "$clone"
says "tag v$version"
refuses "is another commit" "$here/macos/resolve.sh" "$first" --clone "$clone"
refuses "is not on main" "$here/macos/resolve.sh" "$aside" --clone "$clone"
refuses "names 0 commits" "$here/macos/resolve.sh" 0123456789 --clone "$clone"
refuses "is not 10 to 40 digits" "$here/macos/resolve.sh" "${first:0:9}" --clone "$clone"
refuses "is not 10 to 40 digits" "$here/macos/resolve.sh" v$version --clone "$clone"

# ---- the build's refusals before a build ----
build="$here/macos/build.sh"
refuses "whole id" "$build" compile --commit "${first:0:10}" --work "$work/b"
if [[ "$(uname -s)" == Darwin ]]; then
  refuses "is not compiled in" "$build" pack --commit "$first" --work "$work/b" --out "$work/o" --arch x86_64
  mkdir -p "$work/full" && touch "$work/full/x"
  refuses "begins in an empty folder" "$build" compile --commit "$first" --work "$work/full" --arch x86_64
else
  refuses "built on a Mac" "$build" compile --commit "$first" --work "$work/b"
fi

# ---- the install script's trial ----
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) system='macos-arm64' ;;
  Darwin-*) system='macos-x86_64' ;;
  Linux-aarch64 | Linux-arm64) system='linux-arm64' ;;
  *) system='linux-x86_64' ;;
esac
# A companion that is a shell script: --version, and an uninstall that asks what the real one asks.
companion() {
  local name="devtab-$version-$system"
  rm -rf "$work/pack" "$work/smoke" && mkdir -p "$work/pack/$name/bin" "$work/smoke"
  cat >"$work/pack/$name/bin/devtab" <<DEVTAB
#!/bin/sh
case "\$1" in
  --version) echo "devtab ${2:-$version}" ;;
  uninstall)
    launchctl print gui/1/dev.devtab.companion
    ${1:-:}
    case "\$(uname -s)" in Darwin) state="\$HOME/Library/Application Support/DevTab.Dev" rc="\$HOME/.bash_profile" ;;
      *) state="\$HOME/.local/share/devtab" rc="\$HOME/.bashrc" ;; esac
    rm -rf "\$state/bin" "\$HOME/.local/bin/devtab"
    grep -v '# DevTab.Dev\$' "\$rc" >"\$rc.new"; mv "\$rc.new" "\$rc" ;;
esac
DEVTAB
  chmod 755 "$work/pack/$name/bin/devtab"
  tar -C "$work/pack" -czf "$work/smoke/$name.tar.gz" "$name"
  "$here/install/render.sh" --version $version --source "$DEVTAB_LINK_SOURCE" --archives "$work/smoke" >/dev/null
}
can_smoke=1
if [[ $system == linux-* && ! "$(ldd --version 2>&1 | sed -n 1p)" =~ 2\.(39|[4-9][0-9])$ ]]; then
  can_smoke=0
  echo "selftest: the install script's trial SKIPPED: this system's C library is older than the companion needs"
fi
if [[ $can_smoke -eq 1 ]]; then
  companion
  passes "$here/install/smoke.sh" "$work/smoke" --version $version
  says "installed, installed again, removed (native)"
  companion 'launchctl bootout gui/1/dev.devtab.companion'
  refuses "asked the system for more" "$here/install/smoke.sh" "$work/smoke" --version $version
  companion : 1.0.0
  refuses "not 'devtab $version'" "$here/install/smoke.sh" "$work/smoke" --version $version
fi

echo "selftest: $checks checks passed"
