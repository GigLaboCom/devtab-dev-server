# shellcheck shell=bash
# Shared by the repository's scripts (script/check, script/golden, script/package, packaging/install-dev.sh);
# sourced, not run.
#
#   source "$root/script/lib.sh"
#   find_cargo <the calling script's name> || exit 2
#   menubar_build_deps <the calling script's name> [<its option that leaves the menu bar program out>] || exit 2
#   remap_build_paths <the calling script's name> <the repository's folder> || exit 2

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

# Linux: whether the system has the development packages the menu bar program's build needs (docs/linux.md,
# "Building"), asked before any cargo build: without them the build fails only when GPUI's crates are reached, minutes
# into it (`yeslogic-fontconfig-sys`: "Package fontconfig was not found in the pkg-config search path"), or at the
# program's link ("cannot find -lxkbcommon"). The modules: `fontconfig`, which yeslogic-fontconfig-sys's build script
# asks pkg-config for; `xcb`, `xkbcommon` and `xkbcommon-x11`, the libraries x11rb and xkbcommon link (`#[link]`),
# whose link names (libxcb.so, …) come with the same development packages as their .pc files. Not needed: Wayland
# (wayland-sys is loaded at run time, its `dlopen`), FreeType (libfontconfig-dev brings it; else freetype-sys builds
# its own copy), Vulkan and EGL (loaded at run time). Elsewhere than on Linux returns 0 at once. Says what is missing
# and what to install on stderr and returns 1.
menubar_build_deps() {
  local who="$1" skip="${2:-}" module missing=() what
  [[ "$(uname -s)" == Linux ]] || return 0
  if ! command -v pkg-config >/dev/null 2>&1; then
    what="the program pkg-config"
  else
    for module in fontconfig xcb xkbcommon xkbcommon-x11; do
      pkg-config --exists "$module" || missing+=("$module")
    done
    [[ ${#missing[@]} -eq 0 ]] && return 0
    what="$(printf '%s, ' "${missing[@]}")"
    what="pkg-config finds no ${what%, }"
  fi
  local apt="pkg-config libfontconfig-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev"
  local dnf="pkgconf-pkg-config fontconfig-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel"
  local pacman="pkgconf fontconfig libxcb libxkbcommon libxkbcommon-x11"
  {
    echo "$who: the menu bar program (devtab-menubar) cannot be built: the desktop's development packages are"
    echo "missing ($what). Install them (docs/linux.md, \"Building\"):"
    echo "  Debian, Ubuntu: sudo apt install $apt"
    echo "  Fedora:         sudo dnf install $dnf"
    echo "  Arch:           sudo pacman -S --needed $pacman"
    if [[ -n $skip ]]; then
      echo "Or leave the menu bar program out: $skip (the companion works without it)."
    fi
  } >&2
  return 1
}

# macOS: the build under neutral names. A program keeps the path of each source file that can panic or write a log line
# (`file!()`), `strip` or not: cargo's registry and git checkouts, the server's sources among them, and what build
# scripts wrote under target/. Built on a person's Mac that is their home folder, thousands of times. Sets the array
# `cargo_remap`, cargo's options that have rustc write these folders as
#   /companion  the repository (target/ is in it)    /cargo  $CARGO_HOME    /rustup  $RUSTUP_HOME
# and exports CFLAGS and CXXFLAGS with the same for C, C++, Objective-C and assembly built by build scripts. So the
# release workflow's Mac and any other give the same names. A panic, a log line and a crash report then name
# /cargo/registry/src/…/<crate>-<version>/src/<file>.rs:<line>: the crate, the file and the line as before, only the
# folder above them is gone. Nothing on Linux and Windows (cargo_remap is empty). Returns 1 when a folder cannot be
# named to the compilers.
remap_build_paths() {
  local who="$1" root="$2" pair from real rust='' c=''
  cargo_remap=()
  [[ "$(uname -s)" == Darwin ]] || return 0
  # RUSTFLAGS, set, would replace the options given to cargo here and in .cargo/config.toml.
  if [[ -n "${RUSTFLAGS+set}${CARGO_ENCODED_RUSTFLAGS+set}" ]]; then
    echo "$who: RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS must not be set: they replace the build's own flags" >&2
    return 1
  fi
  for pair in "${RUSTUP_HOME:-$HOME/.rustup}=/rustup" "${CARGO_HOME:-$HOME/.cargo}=/cargo" "$root=/companion"; do
    from="${pair%=*}"
    real="$(cd "$from" 2>/dev/null && pwd -P)" || real="$from"
    # The folder as it is given and as the system names it (/tmp is /private/tmp).
    for from in "$from" "$real"; do
      case "$from" in
        *[\"\\=]* | *[[:space:]]*)
          echo "$who: a release is not built in a folder whose path has a space, a quote, '=' or a backslash" >&2
          return 1
          ;;
      esac
      rust="$rust${rust:+, }\"--remap-path-prefix=$from=${pair##*=}\""
      c="$c -ffile-prefix-map=$from=${pair##*=}"
    done
  done
  # shellcheck disable=SC2034 # read by the script that calls this
  cargo_remap=(--config "target.'cfg(target_os = \"macos\")'.rustflags=[$rust]")
  export CFLAGS="${CFLAGS:-}$c" CXXFLAGS="${CXXFLAGS:-}$c"
}
