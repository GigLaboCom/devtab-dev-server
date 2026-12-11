#!/usr/bin/env bash
#
# Makes the update's signing keys and does everything the repository needs from their public halves, on the machine
# that keeps the keys: one command, then the steps it prints.
#
#   scripts/release/update-keys.sh <working key file> <backup key file>   the first pair, once
#   scripts/release/update-keys.sh --add <next|backup> <key file>          one more key (rotation)
#   scripts/release/update-keys.sh --table                                 the table again from the committed PEMs
#   --no-test, before the rest                                             skip the crate's checks (no cargo)
#
# A companion believes a release statement only when it is signed by a key compiled into it. Two keys from the first
# release that carries them:
#   working  signs every release; its private half goes to the GitHub Environment `releases` (tags v* only) as the
#            secret DEVTAB_UPDATE_SIGNING_KEY, encrypted, with its password as DEVTAB_UPDATE_SIGNING_KEY_PASSWORD;
#   backup   never touches GitHub: kept offline in the password manager, it signs only when the working key must be
#            dropped (leaked or lost), so that a release it signs can carry a table without that key.
#
# Each pair is made with OpenSSL 3 or newer (`genpkey -algorithm ed25519`); the private half is encrypted with
# AES-256 under a password typed twice (at least 12 characters; read from standard input when it is not a terminal)
# and written with mode 0600 to the file named, which must not exist and must be outside this repository — a private
# half is never written into its tree. The public half goes to crates/devtab-update/keys/<role>-<key id>.pem, and the
# table between `// BEGIN KEYS` and `// END KEYS` in crates/devtab-update/src/keys.rs is rewritten from every PEM
# there, so that the two cannot differ; then the crate's key tests and rustfmt check them. Nothing it prints is a key
# or a password; at the end it says what goes into which secret and what into the password manager.
#
# Rotation, one release ahead: `--add next <file>`; release N carries the next key beside the working one; then the
# Environment's two signing secrets take the next key, and N+1 is signed by it; release N+2 drops the old key (delete
# its PEM, rename next-<id>.pem to working-<id>.pem, --table). A leaked working key: the backup's file and password
# become the two signing secrets at once, and the next release, signed by the backup, drops the leaked key: delete
# its PEM, rename backup-<id>.pem to working-<id>.pem, `--add backup <file>` for a new backup.
#
#   OPENSSL  an OpenSSL 3 or newer, when `openssl` on PATH is not one (macOS's own is LibreSSL; Homebrew's is found)
#
# Needs OpenSSL 3 or newer, python3 and, without --no-test, cargo.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/update/lib.sh"

table="$update_root/crates/devtab-update/src/keys.rs"
test_crate=1
if [[ "${1:-}" == --no-test ]]; then
  test_crate=0
  shift
fi
case "${1:-}" in "" | -h | --help) print_help; exit 0 ;; esac
command -v python3 >/dev/null || die "python3 is needed"
[[ -f $table ]] || die "no $table"

# The first of the files named that exists.
first_file() {
  local file
  for file in "$@"; do
    if [[ -e $file ]]; then
      echo "$file"
      return 0
    fi
  done
  return 1
}

lower() { tr '[:upper:]' '[:lower:]' <<<"$1"; }

# The absolute name of the private key file $2 for role $1, once it is known to be one that may be written.
key_file() {
  local role="$1" path="$2" folder
  case "$role" in working | next | backup) ;; *) die "the role $role is not working, next or backup" ;; esac
  if first_file "$update_keys/$role-"*.pem >/dev/null; then
    die "a $role key is committed already ($(basename "$(first_file "$update_keys/$role-"*.pem)")): rename or remove it first"
  fi
  [[ ! -e $path && ! -L $path ]] || die "$path exists; nothing is overwritten"
  folder="$(cd "$(dirname "$path")" 2>/dev/null && pwd -P)" || die "no folder $(dirname "$path")"
  # Compared without case: macOS's file system does not tell the two apart.
  case "$(lower "$folder/")" in "$(lower "$update_root/")"*) die "$path is inside this repository; a private key never is" ;; esac
  echo "$folder/$(basename "$path")"
}

# Asks the password of the role $1 key twice; keeps it in password_$1.
ask_password() {
  local role="$1" first second
  if [[ -t 0 ]]; then
    read -r -s -p "Password for the $role key (at least 12 characters): " first
    echo >&2
    read -r -s -p "Again: " second
    echo >&2
  else
    IFS= read -r first || die "no password for the $role key on standard input"
    IFS= read -r second || die "no second password for the $role key on standard input"
  fi
  [[ $first == "$second" ]] || die "the two passwords of the $role key differ"
  ((${#first} >= 12)) || die "the $role key's password has fewer than 12 characters"
  printf -v "password_$role" '%s' "$first"
}

# Makes the role $1 pair: its private half encrypted at $2, its public half as keys/$1-<id>.pem. Sets `made_id`.
make_key() {
  local role="$1" path="$2" password="password_$1" der id
  export DEVTAB_UPDATE_NEW_KEY_PASSWORD="${!password}"
  (umask 077 && "$openssl" genpkey -algorithm ed25519 -aes-256-cbc -pass env:DEVTAB_UPDATE_NEW_KEY_PASSWORD \
    -out "$path" 2>/dev/null) || die "OpenSSL could not make the $role key"
  chmod 0600 "$path"
  # Encrypted: without its password OpenSSL cannot open it.
  ! "$openssl" pkey -in "$path" -passin pass: -noout 2>/dev/null || die "the $role key's file is not encrypted"
  der="$(key_der_hex "$path" private DEVTAB_UPDATE_NEW_KEY_PASSWORD)" || die "the $role key cannot be read back"
  id="$(key_id_of "$der")"
  [[ $id =~ ^[0-9a-f]{16}$ ]] || die "the $role key's id could not be computed"
  ! first_file "$update_keys/"*-"$id".pem >/dev/null || die "a key with id $id is committed already"
  mkdir -p "$update_keys"
  # The public half as OpenSSL writes it: what the crate's PEM reader and the release workflow read.
  "$openssl" pkey -in "$path" -passin env:DEVTAB_UPDATE_NEW_KEY_PASSWORD -pubout -out "$update_keys/$role-$id.pem"
  unset DEVTAB_UPDATE_NEW_KEY_PASSWORD "$password"
  chmod 0644 "$update_keys/$role-$id.pem"
  [[ "$(key_der_hex "$update_keys/$role-$id.pem" public)" == "$der" ]] || die "the $role key's public half differs"
  echo "$role key $id: private half at $path (encrypted, 0600); public half at crates/devtab-update/keys/$role-$id.pem"
  made_id="$id"
}

# Rewrites the table from every PEM under keys/: (role, key id, the raw key in hex), the working key first, then
# next, then backup; each entry as rustfmt writes a tuple too long for one line.
write_table() {
  python3 -I - "$update_keys" "$table" <<'PY'
import base64, hashlib, pathlib, sys
keys, table = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
prefix = bytes.fromhex("302a300506032b6570032100")
order = {"working": 0, "next": 1, "backup": 2}
entries = []
for pem in sorted(keys.glob("*.pem")) if keys.is_dir() else []:
    lines = [line.strip() for line in pem.read_text().splitlines()]
    try:
        body = lines[lines.index("-----BEGIN PUBLIC KEY-----") + 1 : lines.index("-----END PUBLIC KEY-----")]
        der = base64.b64decode("".join(body), validate=True)
    except ValueError:
        sys.exit(f"update-keys.sh: {pem.name} is not a public key in PEM")
    if len(der) != 44 or not der.startswith(prefix):
        sys.exit(f"update-keys.sh: {pem.name} is not an Ed25519 public key")
    raw = der[len(prefix):]
    key_id = hashlib.sha256(raw).digest()[:8].hex()
    role, _, named = pem.stem.partition("-")
    if role not in order:
        sys.exit(f"update-keys.sh: {pem.name}: the role {role!r} is not working, next or backup")
    if named != key_id:
        sys.exit(f"update-keys.sh: {pem.name} is named for another key than {key_id}")
    entries.append((order[role], role, key_id, raw.hex()))
entries.sort()
rows = "".join(
    f'    (\n        "{role}",\n        "{key_id}",\n        "{raw}",\n    ),\n' for _, role, key_id, raw in entries
)
text = table.read_text()
opening = "const COMPILED: &[(&str, &str, &str)] = &["
start = text.index(opening, text.index("// BEGIN KEYS"))
end = text.index("// END KEYS", start)
table.write_text(text[:start] + opening + ("\n" + rows if rows else "") + "];\n" + text[end:])
listed = ", ".join(f"{role} {key_id}" for _, role, key_id, _ in entries) or "none"
print(f"crates/devtab-update/src/keys.rs: the table holds {len(entries)} key(s): {listed}")
PY
}

# The crate's checks of the table: the compiled-in keys are the committed ones, in rustfmt's form.
check_table() {
  if [[ $test_crate -eq 0 ]]; then
    echo "the crate's checks are skipped (--no-test): run cargo test -p devtab-update --lib keys:: before committing"
    return 0
  fi
  # shellcheck source=script/lib.sh
  source "$update_root/script/lib.sh"
  find_cargo update-keys.sh || exit 1
  (cd "$update_root" && cargo test --locked -q -p devtab-update --lib keys::) ||
    die "cargo test -p devtab-update --lib keys:: failed: the table and the PEMs differ"
  (cd "$update_root" && cargo fmt -p devtab-update -- --check) ||
    die "cargo fmt -p devtab-update -- --check failed on the table"
  echo "the crate's key tests hold the table and the PEMs equal; rustfmt keeps the table as written"
}

case "$1" in
  --table)
    [[ $# -eq 1 ]] || die "--table takes nothing more"
    write_table
    check_table
    exit 0
    ;;
  --add)
    [[ $# -eq 3 ]] || { echo "usage: update-keys.sh --add <next|backup> <key file>" >&2; exit 2; }
    [[ $2 == next || $2 == backup ]] || die "--add makes a next or a backup key"
    need_openssl
    role="$2"
    file="$(key_file "$role" "$3")"
    ask_password "$role"
    make_key "$role" "$file"
    write_table
    check_table
    cat <<STEPS

What goes where — nothing here prints a key or a password:
 1. Commit crates/devtab-update/keys/$role-$made_id.pem and crates/devtab-update/src/keys.rs, and release from that
    commit: every installation that takes the release trusts key $made_id too.
 2. The password manager, the entry "devtab-companion-update-signing-keys-$(date +%Y-%m-%d)": $file and its password,
    named as the $role key $made_id. Then delete every other copy of the file.
STEPS
    if [[ $role == next ]]; then
      cat <<STEPS
 3. Once that release is out, the one after it is signed by the next key; before its tag, in this clone:
      gh secret set DEVTAB_UPDATE_SIGNING_KEY --env releases < $file
      gh secret set DEVTAB_UPDATE_SIGNING_KEY_PASSWORD --env releases      (asks for the value)
    The release after that drops the old working key: delete its PEM, rename next-$made_id.pem to
    working-$made_id.pem, scripts/release/update-keys.sh --table, commit.
STEPS
    fi
    exit 0
    ;;
  -*)
    die "unknown option $1"
    ;;
esac

[[ $# -eq 2 ]] || { echo "usage: update-keys.sh <working key file> <backup key file>" >&2; exit 2; }
need_openssl
! first_file "$update_keys/"*.pem >/dev/null || die "keys are committed already under crates/devtab-update/keys/: rotate with --add"
working_file="$(key_file working "$1")"
backup_file="$(key_file backup "$2")"
[[ $working_file != "$backup_file" ]] || die "the two keys need two files"
ask_password working
ask_password backup
make_key working "$working_file"
working_id="$made_id"
make_key backup "$backup_file"
backup_id="$made_id"
write_table
check_table

cat <<STEPS

What goes where — nothing here prints a key or a password. Run the gh commands in this clone: they act on its GitHub
repository.
 1. Commit the public halves and the table; builds made from that commit trust the two keys, earlier builds none:
      git add crates/devtab-update/keys crates/devtab-update/src/keys.rs
      git commit -m "update: Add the update's signing keys"
 2. The GitHub Environment \`releases\`, which only tags v* may use (once):
      gh api -X PUT 'repos/{owner}/{repo}/environments/releases' \\
        -F 'deployment_branch_policy[protected_branches]=false' -F 'deployment_branch_policy[custom_branch_policies]=true'
      gh api -X POST 'repos/{owner}/{repo}/environments/releases/deployment-branch-policies' -f name='v*' -f type=tag
 3. Its three secrets (the last two ask for their value and do not show it):
      gh secret set DEVTAB_UPDATE_SIGNING_KEY --env releases < $working_file
      gh secret set DEVTAB_UPDATE_SIGNING_KEY_PASSWORD --env releases      the working key's password
      gh secret set RELEASES_PUBLISH_TOKEN --env releases                  the release service's publish token
 4. The repository variable (not a secret) that every release build and the publishing read: the release service's
    base, https and its host, nothing more:
      gh variable set DEVTAB_UPDATE_SERVICE_URL --body 'https://<the release service's host>'
 5. The password manager, one entry "devtab-companion-update-signing-keys-$(date +%Y-%m-%d)": both files and both
    passwords, each named — working $working_id: $working_file; backup $backup_id: $backup_file.
    The backup key never goes to GitHub.
 6. Then delete every other copy of the two files: the password manager and the Environment hold them.
 Check: gh secret list --env releases names the three secrets; gh variable list names DEVTAB_UPDATE_SERVICE_URL.
STEPS
