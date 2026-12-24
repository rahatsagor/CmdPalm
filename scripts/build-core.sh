#!/bin/bash
# Builds the Rust core as a static library and regenerates the Swift bindings
# in apple/Generated. Xcode runs this before compiling; it is also safe to run
# by hand.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
TARGET=aarch64-apple-darwin
OUT="$ROOT/apple/Generated"

STATIC="$ROOT/target/$TARGET/release/libcmdpalm_core.a"
if [[ "${1:-}" == --check ]]; then
  for file in "$STATIC" "$OUT/cmdpalm_core.swift" "$OUT/cmdpalm_coreFFI.h" "$OUT/cmdpalm_coreFFI.modulemap"; do
    if [[ ! -s "$file" ]]; then
      echo "Missing prepared core output: $file" >&2
      exit 1
    fi
  done
  exit 0
fi

source "$ROOT/scripts/remap-paths.sh"

# Xcode runs build phases with a minimal PATH.
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
# Cargo reports paths through ~/.cargo's real location; when it is a symlink
# uniffi-bindgen cannot match crate sources without this.
CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
if [[ -d "$CARGO_HOME" ]]; then
  CARGO_HOME="$(cd "$CARGO_HOME" && pwd -P)"
fi
export CARGO_HOME

if ! command -v cargo >/dev/null; then
  echo "error: cargo not found. Install Rust from https://rustup.rs" >&2
  exit 1
fi

# Xcode sets these for its own toolchain; they confuse rustc's linker.
unset SDKROOT MACOSX_DEPLOYMENT_TARGET IPHONEOS_DEPLOYMENT_TARGET LD LDFLAGS CC CXX
export MACOSX_DEPLOYMENT_TARGET=15.0
# Xcode also puts its toolchain's clang first on PATH. That clang has no
# default SDK, so C code in dependencies such as AWS-LC can't find the system
# headers on a fresh build. The /usr/bin shims find the SDK through xcrun.
export CC=/usr/bin/cc CXX=/usr/bin/c++

# Panic messages embed source paths; keep the builder's home directory out of
# the shipped app.
SYSROOT="$(rustc --print sysroot 2>/dev/null || true)"
REMAPPINGS=("$CARGO_HOME=/cargo")
if [[ -n "$SYSROOT" ]]; then REMAPPINGS+=("$SYSROOT=/rust"); fi
REMAPPINGS+=("$ROOT=/cmdpalm")

cd "$ROOT"
cargo_remapped "${REMAPPINGS[@]}" -- build --locked --release --target "$TARGET" -p cmdpalm-core

# Spaces or target-specific Rust flags can skip the remaps; warn instead of failing.
if [[ -f "$STATIC" ]]; then
  for mapping in "${REMAPPINGS[@]}"; do
    from="${mapping%%=*}"
    if LC_ALL=C grep -qF "$from/" "$STATIC"; then
      echo "warning: the core still contains this computer's folder names ($from). Either the path contains a space, or Rust flags set for this target in a Cargo config or CARGO_TARGET_*_RUSTFLAGS replace build.rustflags; add the --remap-path-prefix flags there to remove them." >&2
      break
    fi
  done
fi

LIB="$ROOT/target/$TARGET/release/libcmdpalm_core.dylib"
STAMP="$OUT/.stamp"
# Only rewrite the bindings when the library changed, so Xcode does not
# recompile the Swift target on every build.
if [[ ! -f "$STAMP" || "$LIB" -nt "$STAMP" || ! -s "$OUT/cmdpalm_core.swift" || ! -s "$OUT/cmdpalm_coreFFI.h" || ! -s "$OUT/cmdpalm_coreFFI.modulemap" ]]; then
  TMP="$(mktemp -d)"
  trap 'rm -rf "$TMP"' EXIT
  cargo run --locked --quiet --release -p uniffi-bindgen -- \
    generate --library "$LIB" --language swift --out-dir "$TMP" --no-format
  mkdir -p "$OUT"
  for file in cmdpalm_core.swift cmdpalm_coreFFI.h cmdpalm_coreFFI.modulemap; do
    if ! cmp -s "$TMP/$file" "$OUT/$file"; then
      cp "$TMP/$file" "$OUT/$file"
    fi
  done
  touch "$STAMP"
fi
