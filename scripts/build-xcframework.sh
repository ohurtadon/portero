#!/usr/bin/env bash
# Build the universal Rust static library and matching Swift bindings for macOS.
# PORTINEL_PROFILE=release builds the optimized library used by release packaging; the default is debug.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo 'Cargo is required to build the Portinel XCFramework.' >&2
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

case "${PORTINEL_PROFILE:-debug}" in
  debug) PROFILE_DIR=debug; PROFILE_ARGS=() ;;
  release) PROFILE_DIR=release; PROFILE_ARGS=(--release) ;;
  *) echo "PORTINEL_PROFILE must be debug or release." >&2; exit 1 ;;
esac

export MACOSX_DEPLOYMENT_TARGET=14.0
# The empty-array expansion keeps macOS's bash 3.2 happy under `set -u`.
cargo build --locked -p portinel-ffi --lib --target-dir "$TARGET_DIR" ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

ARM="$TARGET_DIR/aarch64-apple-darwin/$PROFILE_DIR/libportinel_ffi.a"
INTEL="$TARGET_DIR/x86_64-apple-darwin/$PROFILE_DIR/libportinel_ffi.a"
xcrun lipo -create "$ARM" "$INTEL" -output "$STAGE/libportinel_ffi.a"

mkdir -p "$STAGE/bindings" "$STAGE/headers"
cargo run --locked -p portinel-ffi --target-dir "$TARGET_DIR" --features bindgen \
  --bin portinel-bindgen-swift -- "$ARM" "$STAGE/bindings" \
  --swift-sources --headers --modulemap --module-name portinel_ffiFFI \
  --modulemap-filename module.modulemap --metadata-no-deps
cp "$STAGE/bindings/portinel_ffiFFI.h" "$STAGE/bindings/module.modulemap" "$STAGE/headers/"

xcodebuild -create-xcframework -library "$STAGE/libportinel_ffi.a" \
  -headers "$STAGE/headers" -output "$STAGE/PortinelFFI.xcframework"

if [ -d "$OUTPUT/PortinelFFI.xcframework" ]; then
  mv "$OUTPUT/PortinelFFI.xcframework" "$STAGE/previous.xcframework"
fi
mv "$STAGE/PortinelFFI.xcframework" "$OUTPUT/PortinelFFI.xcframework"
mv "$STAGE/bindings/portinel_ffi.swift" "$OUTPUT/portinel_ffi.swift"
