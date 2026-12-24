#!/usr/bin/env bash
#
# The statement of a macOS archive built outside GitHub's runners: what its builder says of it, signed with the
# builder's key. It lies beside the archive as <archive>.import.
#
#   statement.sh write <archive> --commit <id> --builder <name> --facts <file> --inputs <file>
#       prints the statement. The facts are what the build saw, `name value` lines: team, notarized, smoke, install-sh,
#       minos, sdk, system, xcode, rustc, built
#   statement.sh sign <statement> <private key> <.import file to write>
#       signs it with the key (ssh-keygen), whose public half must be the one of the statement's builder in the table
#       scripts/release/import/builders of this tree
#   statement.sh builder <private key>
#       prints the name and the team the table gives that key
#   statement.sh verify <.import file> <archive> --commit <id> [--inputs <file>]
#       checks the form, the signature with the table's key, that the bytes are the archive's, that it is of this
#       commit and this version, that the team is the builder's and Apple notarized it, that the install script was
#       tried on a Mac, and that the build's inputs are the ones given. Prints `<builder> <team>`
#   statement.sh predicate <.import file>...
#       prints the JSON the release workflow attests when it has accepted these archives
#
# The form is fixed, a line each, in this order:
#   devtab-companion-import 1, version, commit, file, size, sha256, builder, team, notarized, smoke, install-sh, minos,
#   sdk, system, xcode, rustc, built, then `input NAME=value` for each input of the release build; in the .import file
#   then `sig <base64 of the SSH signature>`
#
# What it proves: whoever holds the builder's private key says these bytes were built from this commit with these
# inputs, signed by this team, notarized by Apple and installed on a Mac. What it does not prove: that it is so. A
# build on GitHub's runners is attested by GitHub, which nobody with a key can forge; this rests on the key, and on
# the machine that keeps it.

set -euo pipefail

# shellcheck source=scripts/release/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"

header='devtab-companion-import 1'
facts_of_it='version commit file size sha256 builder team notarized smoke install-sh minos sdk system xcode rustc built'
inputs='DEVTAB_RELEASE DEVTAB_UPDATE_GITHUB_REPO DEVTAB_UPDATE_SERVICE_URL DEVTAB_LINK_SOURCE DEVTAB_LINK_SITE'
inputs="$inputs DEVTAB_LINK_ISSUES"
namespace=devtab-companion-import
table="${DEVTAB_IMPORT_BUILDERS:-$release_root/scripts/release/import/builders}"

usage() {
  print_help >&2
  exit 2
}
# The value of field $2 in the statement in file $1.
value_of() { sed -n "s/^$2 //p" "$1" | head -n 1; }
# The table's lines, `<name> <team> <type> <key>`.
builders() { grep -Ev '^[[:space:]]*(#|$)' "$table" || true; }
builder_line() { builders | awk -v n="$1" '$1 == n { print; exit }'; }

# Whether the file $1 is a statement in the one form, without its signature.
is_statement() {
  local name line
  {
    IFS= read -r line && [[ $line == "$header" ]] || return 1
    for name in $facts_of_it; do
      IFS= read -r line && [[ $line =~ ^$name\ [[:print:]]+$ ]] || return 1
    done
    for name in $inputs; do
      IFS= read -r line && [[ $line =~ ^input\ $name=[[:graph:]]*$ ]] || return 1
    done
    ! IFS= read -r line && [[ -z $line ]]
  } <"$1"
}

# Reads the .import file $1: its statement into $2, its signature, as ssh-keygen writes it, into $3. Returns 1 when
# it is not one.
split_import() {
  local last
  last="$(tail -n 1 "$1")"
  [[ $last =~ ^sig\ [A-Za-z0-9+/]+=*$ ]] || return 1
  sed '$d' "$1" >"$2"
  { cat "$2"; printf '%s\n' "$last"; } | cmp -s - "$1" || return 1
  is_statement "$2" || return 1
  {
    echo '-----BEGIN SSH SIGNATURE-----'
    printf '%s\n' "${last#sig }" | fold -w 70
    echo '-----END SSH SIGNATURE-----'
  } >"$3"
}

# Takes the options of write and verify: commit, builder, facts, given (the inputs' file).
options() {
  commit='' builder='' facts='' given=''
  while [[ $# -gt 0 ]]; do
    [[ $# -ge 2 ]] || usage
    case "$1" in
      --commit) commit="$2" ;;
      --builder) builder="$2" ;;
      --facts) facts="$2" ;;
      --inputs) given="$2" ;;
      *) usage ;;
    esac
    shift 2
  done
  is_commit "$commit" || die "--commit is not a commit's whole id"
}

write_statement() {
  local archive="$1" file version name value
  shift
  options "$@"
  [[ -f $archive && -f $facts && -f $given ]] || die "write needs the archive, --facts and --inputs"
  file="$(basename "$archive")"
  version="$(sed -nE 's/^devtab-(.+)-macos-(arm64|x86_64)\.tar\.gz$/\1/p' <<<"$file")"
  is_release_version "$version" || die "$file is not a macOS archive of a release"
  make_scratch
  {
    echo "$header"
    for name in $facts_of_it; do
      case "$name" in
        version) value="$version" ;;
        commit) value="$commit" ;;
        file) value="$file" ;;
        size) value="$(size_of "$archive")" ;;
        sha256) value="$(sha256_of "$archive")" ;;
        builder) value="$builder" ;;
        *) value="$(value_of "$facts" "$name")" ;;
      esac
      printf '%s %s\n' "$name" "$value"
    done
    sed 's/^/input /' "$given"
  } >"$scratch/statement"
  is_statement "$scratch/statement" || die "a fact is missing or not one line: $(tr '\n' ';' <"$facts")"
  cat "$scratch/statement"
}

# Prints the name and the team of the private key $1 in the table.
name_builder() {
  local public line
  public="$(ssh-keygen -y -P '' -f "$1" 2>/dev/null | awk '{ print $1, $2 }')" || true
  [[ $public == 'ssh-ed25519 '* ]] || die "that is not an Ed25519 private key ssh-keygen can read without a password"
  line="$(builders | awk -v k="$public" '$3 " " $4 == k { print $1, $2; exit }')"
  [[ -n $line ]] || die "the key's public half is not in scripts/release/import/builders: nobody would accept its word"
  echo "$line"
}

sign_statement() {
  local name
  is_statement "$1" || die "$1 is not a statement in the one form"
  name="$(name_builder "$2")"
  [[ ${name% *} == "$(value_of "$1" builder)" && ${name#* } == "$(value_of "$1" team)" ]] ||
    die "the statement names another builder or team than the key's in the table"
  make_scratch
  cp "$1" "$scratch/statement"
  ssh-keygen -q -Y sign -f "$2" -n "$namespace" "$scratch/statement" >/dev/null 2>&1 || die "ssh-keygen could not sign"
  {
    cat "$1"
    printf 'sig %s\n' "$(grep -v '^-----' "$scratch/statement.sig" | tr -d '\n')"
  } >"$3"
}

verify_statement() {
  local import="$1" archive="$2" file line name team type key st
  shift 2
  options "$@"
  file="$(basename "$archive")"
  make_scratch
  st="$scratch/statement"
  split_import "$import" "$st" "$scratch/sig" || die "$(basename "$import") is not a statement and its signature"
  name="$(value_of "$st" builder)"
  line="$(builder_line "$name")"
  [[ -n $line ]] || die "$file: its builder is not in scripts/release/import/builders at this commit"
  read -r _ team type key <<<"$line"
  printf '%s namespaces="%s" %s %s\n' "$name" "$namespace" "$type" "$key" >"$scratch/allowed"
  ssh-keygen -Y verify -f "$scratch/allowed" -I "$name" -n "$namespace" -s "$scratch/sig" <"$st" >/dev/null 2>&1 ||
    die "$file: the signature of its statement is not $name's"
  # From here on it is the builder's word; each line is held to what is known here.
  [[ $(value_of "$st" file) == "$file" ]] || die "$file: its statement is of $(value_of "$st" file)"
  [[ $(archive_name "$(value_of "$st" version)" "$(sed -nE 's/.*-(macos-[a-z0-9_]+)\.tar\.gz$/\1/p' <<<"$file")") == "$file" ]] ||
    die "$file: its statement is of version $(value_of "$st" version)"
  [[ $(value_of "$st" size) == "$(size_of "$archive")" && $(value_of "$st" sha256) == "$(sha256_of "$archive")" ]] ||
    die "$file is not the bytes its statement is of"
  [[ $(value_of "$st" commit) == "$commit" ]] ||
    die "$file was built from the commit $(value_of "$st" commit), not from $commit"
  [[ $(value_of "$st" team) == "$team" ]] || die "$file is not signed by the team of $name"
  [[ $(value_of "$st" notarized) == yes ]] || die "$file is not notarized"
  [[ $(value_of "$st" smoke) =~ ^(native|rosetta)$ ]] || die "$file: the install script was not tried with it"
  if [[ -n $given ]]; then
    sed -n 's/^input //p' "$st" | cmp -s - "$given" || {
      sed -n 's/^input //p' "$st" | diff - "$given" >&2 || true
      die "$file was built with other inputs (< the builder's, > the release's)"
    }
  fi
  echo "$name $team"
}

print_predicate() {
  local import
  make_scratch
  for import in "$@"; do
    split_import "$import" "$scratch/statement" "$scratch/sig" || die "$import is not a statement and its signature"
  done
  python3 -I - "$@" <<'PY'
import json, sys
archives = []
for path in sys.argv[1:]:
    text = open(path, encoding="ascii").read()
    said = dict(line.split(" ", 1) for line in text.splitlines()[1:] if not line.startswith("input "))
    archives.append({"file": said["file"], "sha256": said["sha256"], "commit": said["commit"], "statement": text})
print(json.dumps({
    "about": "macOS archives built outside GitHub's runners. This workflow did not build them; it accepted them.",
    "checkedHere": [
        "each statement is signed by a builder's key committed at this commit (scripts/release/import/builders)",
        "the archive's bytes, version and commit are the statement's, the commit is this release's",
        "the inputs of the build are this release's, and are found in the programs",
        "the programs are for the archive's processor and say they are signed by the builder's Apple team",
        "the install script tried on the builder's Mac is this release's",
    ],
    "takenOnTheBuildersWord": [
        "that the bytes were built from that commit",
        "that Apple's signature is whole and Apple notarized the programs, which was checked on the builder's Mac",
        "that the install script put this archive in place there and devtab uninstall removed it",
    ],
    "archives": archives,
}, indent=2, ensure_ascii=True))
PY
}

command -v ssh-keygen >/dev/null || die "ssh-keygen is needed"
case "${1:-}" in
  -h | --help) print_help ;;
  write) [[ $# -ge 2 ]] || usage; shift; write_statement "$@" ;;
  sign) [[ $# -eq 4 ]] || usage; shift; sign_statement "$@" ;;
  builder) [[ $# -eq 2 ]] || usage; name_builder "$2" ;;
  verify) [[ $# -ge 3 ]] || usage; shift; verify_statement "$@" ;;
  predicate) [[ $# -ge 2 ]] || usage; shift; print_predicate "$@" ;;
  *) usage ;;
esac
