#!/usr/bin/env bash
#
# Builds the throwaway repository the tests, the golden answers and manual passes run against.
#
#   tests/fixtures/make-repo.sh <empty or missing directory>
#
# Inside <directory> it makes `repo/` (the project) and `outside/` (files the project must never reveal):
#
#   src/app.txt          30 lines, committed, then three lines changed on disk (hunks)
#   src/new.txt          untracked
#   gone.txt             committed, deleted on disk
#   crlf.txt, bom.txt    CRLF line ends; a UTF-8 byte order mark
#   latin1.txt           windows-1252 bytes
#   image.bin            binary (NUL bytes)
#   big.txt              6 MiB of text: above the 5 MiB read limit
#   .env, keys/id_rsa    secrets (dummy values)
#   build/out.txt        ignored by .gitignore
#   link-out             symlink to ../outside/secret.txt (leads out of the project)
#   link-in              symlink to src/app.txt (stays inside)
#   link-git             symlink to .git/config (inside, but into .git)
#   docs/readme.md       plain text
#   .git/hooks/pre-commit  a hook that refuses every commit (run only by a commit in a writable project)
#
# Neutral content only: no paths of the machine, no real names. git runs with an empty global configuration.

set -euo pipefail

dir="${1:?usage: make-repo.sh <directory>}"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd -P)"
repo="$dir/repo"
outside="$dir/outside"
if [[ -e "$repo" ]]; then
  echo "make-repo: $repo exists" >&2
  exit 1
fi
mkdir -p "$repo" "$outside"

export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_NAME=Fixture GIT_AUTHOR_EMAIL=fixture@example.invalid
export GIT_COMMITTER_NAME=Fixture GIT_COMMITTER_EMAIL=fixture@example.invalid
export GIT_AUTHOR_DATE=2026-01-01T00:00:00Z GIT_COMMITTER_DATE=2026-01-01T00:00:00Z
g() { git -C "$repo" -c init.defaultBranch=main -c core.autocrlf=false "$@"; }

printf 'outside secret: not for the page\n' >"$outside/secret.txt"

g init -q
mkdir -p "$repo/src" "$repo/docs" "$repo/keys" "$repo/build"
for i in $(seq 1 30); do printf 'line %02d of the app\n' "$i"; done >"$repo/src/app.txt"
printf 'This file will be deleted.\n' >"$repo/gone.txt"
printf 'first\r\nsecond\r\nthird\r\n' >"$repo/crlf.txt"
printf '\xef\xbb\xbfwith a byte order mark\n' >"$repo/bom.txt"
printf 'caf\xe9 au lait\n' >"$repo/latin1.txt"
printf 'BIN\x00\x01\x02\x03binary\x00\n' >"$repo/image.bin"
printf '# Readme\n\nPlain text for the tree.\n' >"$repo/docs/readme.md"
printf 'API_TOKEN=dummy-value-for-tests\n' >"$repo/.env"
printf -- '-----BEGIN DUMMY KEY-----\nnot a real key\n-----END DUMMY KEY-----\n' >"$repo/keys/id_rsa"
printf 'build/\n.env\n' >"$repo/.gitignore"
g add -A
g commit -q -m 'First commit'

printf 'second commit\n' >>"$repo/docs/readme.md"
g add -A
GIT_AUTHOR_DATE=2026-01-02T00:00:00Z GIT_COMMITTER_DATE=2026-01-02T00:00:00Z g commit -q -m 'Second commit'

# Changes on disk, not committed.
sed -e 's/^line 03 /line 03 changed /' -e 's/^line 15 /line 15 changed /' "$repo/src/app.txt" >"$repo/src/app.tmp"
printf 'line 31 added at the end\n' >>"$repo/src/app.tmp"
mv "$repo/src/app.tmp" "$repo/src/app.txt"
rm "$repo/gone.txt"
printf 'not yet in git\n' >"$repo/src/new.txt"
printf 'ignored build output\n' >"$repo/build/out.txt"
awk 'BEGIN { line = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n"; for (i = 0; i < 98304; i++) printf "%s", line }' >"$repo/big.txt"
ln -s ../outside/secret.txt "$repo/link-out"
ln -s src/app.txt "$repo/link-in"
ln -s .git/config "$repo/link-git"
printf '#!/bin/sh\necho "the fixture'"'"'s pre-commit hook refuses every commit" >&2\nexit 1\n' >"$repo/.git/hooks/pre-commit"
chmod +x "$repo/.git/hooks/pre-commit"

echo "$repo"
