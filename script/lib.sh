# shellcheck shell=bash
# Shared by the repository's scripts (script/check, script/golden, packaging/install-dev.sh); sourced, not run.
#
#   source "$root/script/lib.sh"
#   find_cargo <the calling script's name> || exit 2

# Finds cargo: on PATH, then in $CARGO_HOME/bin, then in ~/.cargo/bin (rustup's default). A shell started without the
# profile (from an editor, by ssh, by another program) often lacks rustup's folder on PATH. The folder found outside
# PATH is put first on PATH, so cargo's subcommands (cargo deny, cargo clippy) and the toolchain's programs come from
# the same place. Sets `cargo` to cargo's path and `cargo_source` to where it was found (path, cargo-home, home).
# Without cargo, says what to do on stderr and returns 1.
find_cargo() {
  local who="$1" found dir
  if found="$(command -v cargo 2>/dev/null)" && [[ -n "$found" ]]; then
    cargo="$found"
    cargo_source=path
    return 0
  fi
  if [[ -n "${CARGO_HOME:-}" && -x "$CARGO_HOME/bin/cargo" ]]; then
    dir="$CARGO_HOME/bin"
    cargo_source=cargo-home
  elif [[ -n "${HOME:-}" && -x "$HOME/.cargo/bin/cargo" ]]; then
    dir="$HOME/.cargo/bin"
    cargo_source=home
  else
    {
      echo "$who: cargo not found: not on PATH, ${CARGO_HOME:+not in $CARGO_HOME/bin, }not in ~/.cargo/bin."
      echo "Install Rust with rustup (https://rustup.rs) — the version this repository builds with is in"
      echo "rust-toolchain.toml, rustup takes it by itself. If cargo is installed elsewhere, put its folder on PATH or"
      echo "set CARGO_HOME to the folder that holds bin/cargo; after a rustup install, \`. \"\$HOME/.cargo/env\"\` puts it"
      echo "on PATH in this shell."
    } >&2
    return 1
  fi
  cargo="$dir/cargo"
  PATH="$dir${PATH:+:$PATH}"
  export PATH
  echo "$who: cargo is not on PATH; using $cargo" >&2
  return 0
}
