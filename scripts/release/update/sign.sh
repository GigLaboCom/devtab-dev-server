#!/usr/bin/env bash
#
# Signs one release statement with the update key and writes the archive's `.update` file: the statement's eight
# lines, then `sig <signature>` and \n, nothing else (`UpdateFile::text_of` in crates/devtab-update/src/
# update_file.rs). Prints the signature, the release service's `sig` of the same archive: one signing, two places.
#
#   scripts/release/update/sign.sh <statement> <private key PEM> <.update file to write>
#
# The signature is raw Ed25519 over the statement's exact bytes, through OpenSSL 3 or newer (the companion verifies
# it with ring, an implementation apart from this one), in the companion's form:
#   dtc1:<key id, 16 lowercase hex>:<standard base64 of the 64 bytes>
# where the key id is the first 8 bytes of the sha256 of the raw 32-byte public key.
#
# Refused: a statement that is not in the one form (statement.sh), and a key whose public half is not committed as
# crates/devtab-update/keys/<role>-<id>.pem in this tree — no build would trust its signature.
#
#   DEVTAB_UPDATE_SIGNING_KEY_PASSWORD  the key's password (the key is always encrypted in the release workflow)
#   OPENSSL                             an OpenSSL 3 or newer, when `openssl` on PATH is not one
#
# Prints the signature and nothing else; no key material and no password is ever printed. Exit 1 on any refusal.

set -euo pipefail

# shellcheck source=scripts/release/update/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

case "${1:-}" in -h | --help) print_help; exit 0 ;; esac
[[ $# -eq 3 ]] || { echo "usage: sign.sh <statement> <private key PEM> <.update file to write>" >&2; exit 2; }
statement="$1" key="$2" update="$3"
need_openssl
[[ -f $statement ]] || die "no statement at $statement"
[[ -f $key ]] || die "no key at $key"
read_statement "$statement" || die "$statement is not a statement in the one form (statement.sh writes it)"

if ! der="$(key_der_hex "$key" private DEVTAB_UPDATE_SIGNING_KEY_PASSWORD)"; then
  # OpenSSL's own words (they never hold the key).
  "$openssl" pkey -in "$key" -passin "env:DEVTAB_UPDATE_SIGNING_KEY_PASSWORD" -noout 2>&1 | head -n 3 >&2 || true
  die "$key is not an Ed25519 private key this password opens"
fi
id="$(key_id_of "$der")"
[[ $id =~ ^[0-9a-f]{16}$ ]] || die "the key's id could not be computed"
committed="$(committed_key "$id")" ||
  die "key $id is not committed under crates/devtab-update/keys/: no build would trust its signature"
[[ "$(key_der_hex "$committed" public)" == "$der" ]] ||
  die "$(basename "$committed") is named for key $id but holds another key"

make_scratch
umask 077
if [[ -n "${DEVTAB_UPDATE_SIGNING_KEY_PASSWORD:-}" ]]; then
  pass=(-passin env:DEVTAB_UPDATE_SIGNING_KEY_PASSWORD)
else
  pass=(-passin pass:)
fi
"$openssl" pkeyutl -sign -rawin -inkey "$key" "${pass[@]}" -in "$statement" -out "$scratch/signature" 2>/dev/null ||
  die "OpenSSL could not sign with $key"
[[ "$(size_of "$scratch/signature")" -eq 64 ]] || die "the signature is not 64 bytes"
# Checked with the committed half before it leaves: a signature no build would accept is never written.
"$openssl" pkeyutl -verify -rawin -pubin -inkey "$committed" -sigfile "$scratch/signature" -in "$statement" \
  >/dev/null 2>&1 || die "the signature does not verify with $(basename "$committed")"
sig="dtc1:$id:$("$openssl" base64 -A -in "$scratch/signature")"
is_sig "$sig" || die "the signature is not in the dtc1 form"

{ cat "$statement"; printf 'sig %s\n' "$sig"; } >"$scratch/update"
mv -f "$scratch/update" "$update"
chmod 0644 "$update"
echo "$sig"
