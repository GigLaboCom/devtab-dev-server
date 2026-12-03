#!/usr/bin/env bash
#
# Builds the throwaway repository of the history's graph (G-REAL, 49 commits) the tests run the real server against.
#
#   crates/devtabd/tests/fixtures/make-graph-repo.sh <empty or missing directory>
#
# Inside <directory> it makes `repo/` and a home folder for git (`home/`). The history, by commit (parents; minutes
# after 2026-01-01T00:00:00Z of the author's and committer's time):
#
#   c00 (-; 0) c01 (c00; 1) c02 (c01; 1.5) c03 (c02; 2.5)    on main; c00 tagged v0.1
#   p1 (-; 2) p2 (p1; 3)                                      gh-pages, an orphan branch
#   f1 (c03; 4) f2 (f1; 6)                                    topic
#   c04 (c03; 5) c05 (c04; 7) M1 (c05, f2; 8)                main, M1 merges topic
#   L1 (M1; 9)                                                long
#   c06 … c37 (the one before; 10 … 41)                       main, c06 on M1
#   a1, b1, c1 (c37; 42, 43, 44)                              branches a, b, c
#   O (c37, a1, b1, c1; 45)                                   octopus merge; refs/remotes/origin/main
#   M2 (O, L1; 46)                                            main and HEAD, tagged v1.0; merges long
#
# Each commit writes its own file `<name>.txt` holding its name; its message is `Commit <name>`, a merge's
# `Merge <name>`. git runs with no system or global configuration, a home folder of its own and fixed dates, so two
# runs give the same commit ids. No network, no other repository.

set -euo pipefail

dir="${1:?usage: make-graph-repo.sh <directory>}"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd -P)"
repo="$dir/repo"
if [[ -e "$repo" ]]; then
  echo "make-graph-repo: $repo exists" >&2
  exit 1
fi
mkdir -p "$repo" "$dir/home"

export HOME="$dir/home" XDG_CONFIG_HOME="$dir/home/.config"
export GIT_CONFIG_NOSYSTEM=1
unset GIT_CONFIG_GLOBAL GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
export GIT_AUTHOR_NAME=Fixture GIT_AUTHOR_EMAIL=fixture@example.invalid
export GIT_COMMITTER_NAME=Fixture GIT_COMMITTER_EMAIL=fixture@example.invalid
g() {
  git -C "$repo" -c init.defaultBranch=main -c user.name=Fixture -c user.email=fixture@example.invalid \
    -c commit.gpgsign=false -c tag.gpgsign=false -c core.autocrlf=false -c core.hooksPath=/dev/null "$@"
}

# 2026-01-01T00:00:00Z
start=1767225600

# The time of a commit `seconds` after the start, for the author and the committer.
at() {
  export GIT_AUTHOR_DATE="@$((start + $1)) +0000" GIT_COMMITTER_DATE="@$((start + $1)) +0000"
}

# commit <name> <seconds>: writes <name>.txt and commits it.
commit() {
  at "$2"
  printf '%s\n' "$1" >"$repo/$1.txt"
  g add -- "$1.txt"
  g commit -q -m "Commit $1"
}

# merge <name> <seconds> <branch>...: merges without fast-forward, with <name>.txt in the merge.
merge() {
  local name="$1" seconds="$2"
  shift 2
  at "$seconds"
  g merge -q --no-ff --no-commit "$@" >/dev/null
  printf '%s\n' "$name" >"$repo/$name.txt"
  g add -- "$name.txt"
  g commit -q -m "Merge $name"
}

g init -q
commit c00 0
g tag v0.1
commit c01 60
commit c02 90
commit c03 150

g checkout -q --orphan gh-pages
g rm -rf -q .
commit p1 120
commit p2 180

g checkout -q -b topic main
commit f1 240
g checkout -q main
commit c04 300
g checkout -q topic
commit f2 360
g checkout -q main
commit c05 420
merge M1 480 topic

g checkout -q -b long
commit L1 540
g checkout -q main
# c06 at minute 10 … c37 at minute 41.
for i in $(seq 6 37); do
  commit "$(printf 'c%02d' "$i")" $(((i + 4) * 60))
done

# a1, b1, c1 at minutes 42, 43, 44.
minutes=42
for b in a b c; do
  g checkout -q -b "$b" main
  commit "${b}1" $((minutes * 60))
  g checkout -q main
  minutes=$((minutes + 1))
done
merge O 2700 a b c
g update-ref refs/remotes/origin/main HEAD
merge M2 2760 long
g tag v1.0

echo "$repo"
