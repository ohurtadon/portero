#!/usr/bin/env bash
# Build the universal Rust static library and matching Swift bindings for macOS.
# PORTERO_PROFILE=release builds the optimized library used by release packaging; the default is debug.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo 'Cargo is required to build the Portero XCFramework.' >&2
  exit 1
fi
if [ -z "${DEVELOPER_DIR:-}" ] && [[ "$(xcode-select -p 2>/dev/null)" == *CommandLineTools ]] && [ -d /Applications/Xcode.app ]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

TARGET_DIR="$ROOT/target"
OUTPUT="$ROOT/app/Generated"
mkdir -p "$OUTPUT"
STAGE="$(mktemp -d "$OUTPUT/.build.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT

case "${PORTERO_PROFILE:-debug}" in
  debug) PROFILE_DIR=debug; PROFILE_ARGS=() ;;
  release) PROFILE_DIR=release; PROFILE_ARGS=(--release) ;;
  *) echo "PORTERO_PROFILE must be debug or release." >&2; exit 1 ;;
esac

export MACOSX_DEPLOYMENT_TARGET=14.0
# The empty-array expansion keeps macOS's bash 3.2 happy under `set -u`.
cargo build --locked -p portero-ffi --lib --target-dir "$TARGET_DIR" ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

ARM="$TARGET_DIR/aarch64-apple-darwin/$PROFILE_DIR/libportero_ffi.a"
INTEL="$TARGET_DIR/x86_64-apple-darwin/$PROFILE_DIR/libportero_ffi.a"
xcrun lipo -create "$ARM" "$INTEL" -output "$STAGE/libportero_ffi.a"

mkdir -p "$STAGE/bindings" "$STAGE/headers"
cargo run --locked -p portero-ffi --target-dir "$TARGET_DIR" --features bindgen \
  --bin portero-bindgen-swift -- "$ARM" "$STAGE/bindings" \
  --swift-sources --headers --modulemap --module-name portero_ffiFFI \
  --modulemap-filename module.modulemap --metadata-no-deps
cp "$STAGE/bindings/portero_ffiFFI.h" "$STAGE/bindings/module.modulemap" "$STAGE/headers/"

xcodebuild -create-xcframework -library "$STAGE/libportero_ffi.a" \
  -headers "$STAGE/headers" -output "$STAGE/PorteroFFI.xcframework"

if [ -d "$OUTPUT/PorteroFFI.xcframework" ]; then
  mv "$OUTPUT/PorteroFFI.xcframework" "$STAGE/previous.xcframework"
fi
mv "$STAGE/PorteroFFI.xcframework" "$OUTPUT/PorteroFFI.xcframework"
mv "$STAGE/bindings/portero_ffi.swift" "$OUTPUT/portero_ffi.swift"
