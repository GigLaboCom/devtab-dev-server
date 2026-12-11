# shellcheck shell=bash
# Shared by the update's release scripts (statement.sh, sign.sh, publish.sh, verify-served.sh, selftest.sh and
# ../update-keys.sh); sourced, not run. Bash 3.2 (macOS) and newer.
#
#   source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
#
# What the companion reads is crates/devtab-update; what is written here is held to it: the statement's form
# (statement.rs, tests/fixtures/update/statement.txt), the signature's (`dtc1:<key id>:<base64>`), the `.update` file's
# (update_file.rs), the platforms and formats (lib.rs, `Platform`), the release service's addresses (endpoints.rs).
# crates/devtab-update/tests/release_scripts.rs and selftest.sh check that they agree.

# One meaning for [[:graph:]] and ranges, whatever the caller's locale: printable ASCII.
export LC_ALL=C

# The tree these scripts belong to (never the current folder): its committed public keys are the ones trusted.
update_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
update_keys="$update_root/crates/devtab-update/keys"
update_slug=devtab-companion
update_header='devtab-companion-update 1'
# The platforms a release is built for, as the release service keys them (`Platform::id`).
update_platforms='macos-aarch64 macos-x64 linux-aarch64 linux-x64 windows-x64'
# The most of a manifest or a `.update` file the companion reads (`Limits::body`): more is a source that failed.
update_body_limit=262144

die() {
  echo "$(basename "$0"): $*" >&2
  exit 1
}

# The header comment of the script that runs, as its help.
print_help() {
  awk 'NR > 2 && /^#/ { sub(/^# ?/, ""); print; next } NR > 2 { exit }' "$0"
}

# Sets `openssl` to an OpenSSL 3 or newer: $OPENSSL when set (it must be one), else `openssl` on PATH, else Homebrew's
# (macOS's own /usr/bin/openssl is LibreSSL, which cannot be relied on for Ed25519). Returns 1 without one.
find_openssl() {
  local candidate
  if [[ -n "${OPENSSL:-}" ]]; then
    openssl_ok "$OPENSSL" || return 1
    openssl="$OPENSSL"
    return 0
  fi
  for candidate in openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
    if openssl_ok "$candidate"; then
      openssl="$candidate"
      return 0
    fi
  done
  return 1
}

# OpenSSL with nothing on its standard input. Given a password (-pass, -passin), OpenSSL 3 still opens its console
# for it first, and fails to open an encrypted key when standard input is a socket, as some agents and terminals give:
# every call that reads a key goes through here. A call that reads data from a pipe calls "$openssl" itself.
ossl() {
  "$openssl" "$@" </dev/null
}

openssl_ok() {
  local version
  version="$("$1" version 2>/dev/null)" || return 1
  [[ $version =~ ^OpenSSL\ ([0-9]+)\. ]] && ((BASH_REMATCH[1] >= 3))
}

need_openssl() {
  find_openssl || die "no OpenSSL 3 or newer (set OPENSSL=/path/to/openssl; macOS's own is LibreSSL)"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

size_of() {
  wc -c <"$1" | tr -d ' '
}

# `<platform> <format>` of the archive named $1 when it is a release archive of version $2 as script/package names
# it (devtab-<version>-<os>-<arch>.<ext>); returns 1 for any other name.
archive_platform() {
  local rest="${1#"devtab-$2-"}"
  [[ $rest != "$1" ]] || return 1
  case "$rest" in
    macos-arm64.tar.gz) echo 'macos-aarch64 tar.gz' ;;
    macos-x86_64.tar.gz) echo 'macos-x64 tar.gz' ;;
    linux-arm64.tar.gz) echo 'linux-aarch64 tar.gz' ;;
    linux-x86_64.tar.gz) echo 'linux-x64 tar.gz' ;;
    windows-x86_64.zip) echo 'windows-x64 zip' ;;
    *) return 1 ;;
  esac
}

# The archive's name of platform $1 for version $2; returns 1 for an unknown platform.
platform_archive() {
  case "$1" in
    macos-aarch64) echo "devtab-$2-macos-arm64.tar.gz" ;;
    macos-x64) echo "devtab-$2-macos-x86_64.tar.gz" ;;
    linux-aarch64) echo "devtab-$2-linux-arm64.tar.gz" ;;
    linux-x64) echo "devtab-$2-linux-x86_64.tar.gz" ;;
    windows-x64) echo "devtab-$2-windows-x86_64.zip" ;;
    *) return 1 ;;
  esac
}

# The statement's rules for its fields (`Statement::text`). A file name is held to printable ASCII, a little
# stricter than the crate, which also takes other characters: every release archive's name is ASCII.
is_token() { [[ -n $1 && $1 =~ ^[[:graph:]]+$ ]]; }
is_version() {
  local n='(0|[1-9][0-9]*)' pre='(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)' build='[0-9A-Za-z-]+'
  local re="^$n\\.$n\\.$n(-$pre(\\.$pre)*)?(\\+$build(\\.$build)*)?\$"
  [[ $1 =~ $re ]]
}
is_base_name() { [[ $1 =~ ^[[:graph:]]+$ && $1 != *[/\\]* && $1 != . && $1 != .. ]]; }
is_size() { [[ $1 =~ ^(0|[1-9][0-9]*)$ ]] && { ((${#1} < 20)) || [[ ${#1} -eq 20 && ! $1 > 18446744073709551615 ]]; }; }
is_sha256() { [[ $1 =~ ^[0-9a-f]{64}$ ]]; }
is_sig() { [[ $1 =~ ^dtc1:[0-9a-f]{16}:[A-Za-z0-9+/]{86}==$ ]]; }

# Reads the statement in file $1 into st_channel, st_version, st_platform, st_format, st_file, st_size, st_sha256 and
# returns 1 unless the file is byte for byte the statement statement.sh writes for those fields.
read_statement() {
  local file="$1" header='' line name value
  local -a fields=()
  {
    IFS= read -r header || true
    for name in channel version platform format file size sha256; do
      IFS= read -r line || return 1
      [[ $line == "$name "* ]] || return 1
      value="${line#"$name "}"
      fields+=("$value")
    done
  } <"$file"
  [[ $header == "$update_header" ]] || return 1
  st_channel="${fields[0]}" st_version="${fields[1]}" st_platform="${fields[2]}" st_format="${fields[3]}"
  st_file="${fields[4]}" st_size="${fields[5]}" st_sha256="${fields[6]}"
  "$BASH" "$update_root/scripts/release/update/statement.sh" "$st_channel" "$st_version" "$st_platform" \
    "$st_format" "$st_file" "$st_size" "$st_sha256" 2>/dev/null | cmp -s - "$file"
}

# Reads the `.update` file $1: writes its eight lines to $2, sets update_sig to its signature and the st_* fields to
# its statement's; returns 1 unless it is the statement, `sig <signature>` and a final \n, nothing else.
read_update() {
  local file="$1" out="$2" lines last
  lines="$(wc -l <"$file" | tr -d ' ')"
  last="$(tail -c 1 "$file" | od -An -tx1 | tr -d ' \n')"
  [[ $lines -eq 9 && $last == 0a ]] || return 1
  head -n 8 "$file" >"$out"
  update_sig="$(tail -n 1 "$file")"
  [[ $update_sig == 'sig '* ]] || return 1
  update_sig="${update_sig#sig }"
  is_sig "$update_sig" || return 1
  read_statement "$out" || return 1
  { cat "$out"; printf 'sig %s\n' "$update_sig"; } | cmp -s - "$file"
}

# The DER of an Ed25519 public key in lowercase hex (88 digits: the 12 of its prefix, then the 32 bytes), from the
# key in file $1: a private key (`private`, its password in the variable named $3 when set) or a public one
# (`public`). Returns 1 when it is not an Ed25519 key.
key_der_hex() {
  local file="$1" kind="$2" variable="${3:-}" der
  local -a pass=()
  if [[ $kind == private ]]; then
    if [[ -n $variable && -n "${!variable:-}" ]]; then pass=(-passin "env:$variable"); else pass=(-passin pass:); fi
    der="$(ossl pkey -in "$file" "${pass[@]}" -pubout -outform DER 2>/dev/null | od -An -tx1 | tr -d ' \n')"
  else
    der="$(ossl pkey -pubin -in "$file" -outform DER 2>/dev/null | od -An -tx1 | tr -d ' \n')"
  fi
  [[ ${#der} -eq 88 && $der == 302a300506032b6570032100* ]] || return 1
  echo "$der"
}

# The key id of a public key's DER hex: the first 8 bytes of the sha256 of its raw 32 bytes, in hex (`KeyId`).
key_id_of() {
  local raw="${1:24}" bytes='' i
  for ((i = 0; i < 64; i += 2)); do bytes="$bytes\\x${raw:i:2}"; done
  # shellcheck disable=SC2059 # the escapes are the bytes
  printf "$bytes" | "$openssl" dgst -sha256 -binary | head -c 8 | od -An -tx1 | tr -d ' \n'
}

# The committed public key with id $1 (keys/<role>-<id>.pem), or return 1.
committed_key() {
  local pem
  for pem in "$update_keys"/*-"$1".pem; do
    if [[ -f $pem ]]; then
      echo "$pem"
      return 0
    fi
  done
  return 1
}

# The release service's base from DEVTAB_UPDATE_SERVICE_URL, without a final `/`: `https://<host>[:<port>]` as the
# build takes it (crates/devtab-update/src/build_input.rs), or plain http on the loopback address with a port, which
# only a stand-in answers (selftest.sh). Empty when the variable is not set; exits on a value that is not one.
service_base() {
  local value="${DEVTAB_UPDATE_SERVICE_URL:-}"
  value="${value%/}"
  [[ -z $value ]] && return 0
  if [[ $value =~ ^https://[a-z0-9]([a-z0-9.-]*[a-z0-9])?(:[0-9]{1,5})?$ && $value == *.* ]] ||
    [[ $value =~ ^http://(127\.0\.0\.1|localhost):[0-9]{1,5}$ ]]; then
    echo "$value"
  else
    die "DEVTAB_UPDATE_SERVICE_URL is not https://<host>[:<port>] (no path, query or credentials)"
  fi
}

# A scratch folder of the script's own, removed when it exits.
make_scratch() {
  scratch="$(mktemp -d "${TMPDIR:-/tmp}/devtab-update.XXXXXX")"
  # shellcheck disable=SC2064 # the folder is known now
  trap "rm -rf '$scratch'" EXIT
}
