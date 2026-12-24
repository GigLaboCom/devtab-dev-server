#!/usr/bin/env bash
#
# Prints what a release build is given: the six variables that are compiled into the programs, `NAME=value`, a line
# each, always in this order. Every builder prints them with this script, so that two builds can be compared, and the
# archives held to them (scripts/release/check-archive.py --inputs).
#
#   scripts/release/inputs.sh                               from the environment, as the build itself reads them
#   scripts/release/inputs.sh --from-github <owner>/<name>  from the repository's variables, as the release workflow
#                                                           gives them (gh, with a login that may read them)
#
#   DEVTAB_RELEASE             1: a release build
#   DEVTAB_UPDATE_GITHUB_REPO  <owner>/<name>, the update's source on GitHub
#   DEVTAB_UPDATE_SERVICE_URL  the release service (repository variable)
#   DEVTAB_LINK_SOURCE         the repository's page
#   DEVTAB_LINK_SITE, DEVTAB_LINK_ISSUES  the product's links (repository variables)
#
# From the environment every one of them must be set; the last four may be empty, which says that this build has no
# such address. One that is not set at all was forgotten, and is refused: the build would not fail without it.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in
  -h | --help) print_help; exit 0 ;;
  --from-github)
    [[ $# -eq 2 ]] || { echo "usage: inputs.sh --from-github <owner>/<name>" >&2; exit 2; }
    find_repository "$2"
    need_gh
    # The list, not each by its name: a login that may not read them fails here, and is not taken for "not set".
    variables="$(gh api "repos/$repo/actions/variables?per_page=100" --jq '.variables[] | "\(.name)=\(.value)"')" ||
      die "the variables of $repo cannot be read with this login"
    of_repository() { printf '%s\n' "$variables" | sed -n "s/^$1=//p"; }
    DEVTAB_RELEASE=1
    DEVTAB_UPDATE_GITHUB_REPO="$repo"
    # The rest is read below by its names.
    # shellcheck disable=SC2034
    DEVTAB_LINK_SOURCE="https://github.com/$repo"
    DEVTAB_UPDATE_SERVICE_URL="$(of_repository DEVTAB_UPDATE_SERVICE_URL)"
    # shellcheck disable=SC2034
    DEVTAB_LINK_SITE="$(of_repository DEVTAB_LINK_SITE)"
    # shellcheck disable=SC2034
    DEVTAB_LINK_ISSUES="$(of_repository DEVTAB_LINK_ISSUES)"
    ;;
  '') ;;
  *) echo "usage: inputs.sh [--from-github <owner>/<name>]" >&2; exit 2 ;;
esac

[[ ${DEVTAB_RELEASE:-} == 1 ]] || die "DEVTAB_RELEASE is not 1: that is not a release build"
is_repository "${DEVTAB_UPDATE_GITHUB_REPO:-}" || die "DEVTAB_UPDATE_GITHUB_REPO is not <owner>/<name>"
for name in DEVTAB_RELEASE DEVTAB_UPDATE_GITHUB_REPO DEVTAB_UPDATE_SERVICE_URL DEVTAB_LINK_SOURCE DEVTAB_LINK_SITE \
  DEVTAB_LINK_ISSUES; do
  [[ -n "${!name+set}" ]] || die "$name is not set (set it empty when this build has none)"
  [[ ${!name} =~ ^[[:graph:]]*$ ]] || die "$name is not one printable word"
  printf '%s=%s\n' "$name" "${!name}"
done
