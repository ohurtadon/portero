#!/usr/bin/env bash
# Build the universal Rust static library and matching Swift bindings for macOS.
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

export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --locked -p portero-ffi --lib --target-dir "$TARGET_DIR" \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

ARM="$TARGET_DIR/aarch64-apple-darwin/debug/libportero_ffi.a"
INTEL="$TARGET_DIR/x86_64-apple-darwin/debug/libportero_ffi.a"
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
