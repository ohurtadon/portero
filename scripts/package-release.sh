#!/usr/bin/env bash
# Build the universal release Portinel.app, bundle the CLI, sign and notarize it, and write the DMG and its checksums.
#
# Usage: scripts/package-release.sh <version> [output-dir]
#
#   <version>     X.Y.Z, written to the app's CFBundleShortVersionString and CFBundleVersion.
#   [output-dir]  Where Portinel-<version>.dmg and SHA256SUMS go (default: dist/).
#
# Environment:
#   PORTINEL_SIGN_IDENTITY  Name of a "Developer ID Application" identity. Unset: ad-hoc signature, for local
#                          testing only (Gatekeeper rejects the result).
#   PORTINEL_KEYCHAIN       Keychain that holds the identity (default: the search list).
#   NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER
#                          App Store Connect API key (.p8 file, key id, issuer id). All three: notarize and staple.
#                          Requires PORTINEL_SIGN_IDENTITY.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="${1:-}"
OUT="${2:-$ROOT/dist}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: $0 <version as X.Y.Z> [output-dir]" >&2
  exit 1
fi

IDENTITY="${PORTINEL_SIGN_IDENTITY:-}"
NOTARIZE=0
if [ -n "${NOTARY_KEY_PATH:-}${NOTARY_KEY_ID:-}${NOTARY_ISSUER:-}" ]; then
  if [ -z "${NOTARY_KEY_PATH:-}" ] || [ -z "${NOTARY_KEY_ID:-}" ] || [ -z "${NOTARY_ISSUER:-}" ]; then
    echo 'Notarization needs NOTARY_KEY_PATH, NOTARY_KEY_ID and NOTARY_ISSUER together.' >&2
    exit 1
  fi
  if [ -z "$IDENTITY" ]; then
    echo 'Notarization needs PORTINEL_SIGN_IDENTITY: Apple rejects ad-hoc signatures.' >&2
    exit 1
  fi
  NOTARIZE=1
fi

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo 'Cargo is required to package Portinel.' >&2
  exit 1
fi
if [ -z "${DEVELOPER_DIR:-}" ] && [[ "$(xcode-select -p 2>/dev/null)" == *CommandLineTools ]] && [ -d /Applications/Xcode.app ]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

TARGET_DIR="$ROOT/target"
APP_NAME="Portinel"
DMG_NAME="$APP_NAME-$VERSION.dmg"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/portinel-release.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

KEYCHAIN_ARGS=()
if [ -n "${PORTINEL_KEYCHAIN:-}" ]; then KEYCHAIN_ARGS=(--keychain "$PORTINEL_KEYCHAIN"); fi

# Sign one item. With an identity: Developer ID, hardened runtime and a secure timestamp (notarization needs all
# three). Without one: ad-hoc, so the arm64 binaries still launch on the machine that built them.
sign() {
  if [ -n "$IDENTITY" ]; then
    xcrun codesign --force --options runtime --timestamp --sign "$IDENTITY" \
      ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} "$@"
  else
    xcrun codesign --force --sign - "$@"
  fi
}

# Submit a file to Apple's notary service, wait for the verdict and fail with Apple's log unless it is Accepted.
notarize() {
  local file="$1" result status id rc
  result="$WORK/notary-result.plist"
  # The verdict is read from the plist, whatever the exit code: some Xcode versions exit 0 when Apple rejects the
  # submission and others do not, and a rejection must always reach Apple's log below.
  set +e
  xcrun notarytool submit "$file" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" \
    --issuer "$NOTARY_ISSUER" --wait --output-format plist >"$result"
  rc=$?
  set -e
  status="$(/usr/bin/plutil -extract status raw -o - "$result" 2>/dev/null || true)"
  id="$(/usr/bin/plutil -extract id raw -o - "$result" 2>/dev/null || true)"
  if [ "$status" != "Accepted" ]; then
    echo "Notarization of $(basename "$file") ended as '${status:-unknown}' (notarytool exit code $rc)." >&2
    if [ -n "$id" ]; then
      echo "Apple's log:" >&2
      xcrun notarytool log "$id" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" >&2 || true
    fi
    exit 1
  fi
}

# Staple a notarization ticket. Right after an "Accepted" verdict the ticket may not have reached Apple's CDN yet
# ("Record not found"), so retry instead of throwing away a notarization that took minutes.
staple() {
  local attempt
  for attempt in 1 2 3 4 5 6; do
    if xcrun stapler staple "$1"; then return 0; fi
    echo "Stapling failed (attempt $attempt of 6); retrying in 20 s." >&2
    sleep 20
  done
  echo "Could not staple $1." >&2
  exit 1
}

echo "==> Rust library (release, universal)"
PORTINEL_PROFILE=release scripts/build-xcframework.sh

echo "==> CLI (release, universal)"
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --locked --release -p portinel-cli --target-dir "$TARGET_DIR" \
  --target aarch64-apple-darwin --target x86_64-apple-darwin
mkdir -p "$WORK/cli"
xcrun lipo -create \
  "$TARGET_DIR/aarch64-apple-darwin/release/portinel" \
  "$TARGET_DIR/x86_64-apple-darwin/release/portinel" \
  -output "$WORK/cli/portinel"

echo "==> App (Release, universal)"
xcodebuild -project app/Portinel.xcodeproj -scheme "$APP_NAME" -configuration Release \
  -destination 'generic/platform=macOS' -derivedDataPath "$WORK/DerivedData" \
  ARCHS="arm64 x86_64" ONLY_ACTIVE_ARCH=NO CODE_SIGNING_ALLOWED=NO \
  MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$VERSION" build
BUILT_APP="$WORK/DerivedData/Build/Products/Release/$APP_NAME.app"
if [ ! -d "$BUILT_APP" ]; then
  echo "xcodebuild did not produce $BUILT_APP." >&2
  exit 1
fi

# Everything below runs on a copy so the build products stay as Xcode left them.
STAGE="$WORK/stage"
mkdir -p "$STAGE"
ditto "$BUILT_APP" "$STAGE/$APP_NAME.app"
APP="$STAGE/$APP_NAME.app"

# The CLI lives in the app (design, section 9), so the app's signature and notarization cover it.
mkdir -p "$APP/Contents/Helpers"
cp "$WORK/cli/portinel" "$APP/Contents/Helpers/portinel"

# The licenses travel with the app: MIT, Apache-2.0 and the other licenses of the bundled crates require their
# notices to ship with the binary. CI keeps THIRD-PARTY-LICENSES.txt in step with Cargo.lock.
mkdir -p "$APP/Contents/Resources"
for notice in LICENSE-MIT LICENSE-APACHE THIRD-PARTY-LICENSES.txt; do
  if [ ! -f "$ROOT/$notice" ]; then
    echo "$notice is missing: the release must ship the license notices." >&2
    exit 1
  fi
  cp "$ROOT/$notice" "$APP/Contents/Resources/$notice"
done

# A release must run on both Apple silicon and Intel Macs, so check both executables are universal.
for binary in "$APP/Contents/MacOS/$APP_NAME" "$APP/Contents/Helpers/portinel"; do
  archs="$(xcrun lipo -archs "$binary" | tr ' ' '\n' | sort | tr '\n' ' ')"
  if [ "$archs" != "arm64 x86_64 " ]; then
    echo "$binary is not universal (found: $archs)." >&2
    exit 1
  fi
done

echo "==> Signing ${IDENTITY:-ad-hoc}"
# Inside out, with no --deep: each nested executable is signed first, then the bundle.
sign "$APP/Contents/Helpers/portinel"
sign "$APP"
xcrun codesign --verify --deep --strict --verbose=2 "$APP"

if [ "$NOTARIZE" -eq 1 ]; then
  echo "==> Notarizing the app"
  ditto -c -k --keepParent "$APP" "$WORK/$APP_NAME.zip"
  notarize "$WORK/$APP_NAME.zip"
  staple "$APP"
fi

echo "==> DMG"
DMG_ROOT="$WORK/dmg"
mkdir -p "$DMG_ROOT"
ditto "$APP" "$DMG_ROOT/$APP_NAME.app"
ln -s /Applications "$DMG_ROOT/Applications"
rm -f "$OUT/$DMG_NAME"
hdiutil create -volname "$APP_NAME" -srcfolder "$DMG_ROOT" -fs HFS+ -format UDZO -ov "$OUT/$DMG_NAME" >/dev/null
sign "$OUT/$DMG_NAME"

if [ "$NOTARIZE" -eq 1 ]; then
  echo "==> Notarizing the DMG"
  notarize "$OUT/$DMG_NAME"
  staple "$OUT/$DMG_NAME"
  echo "==> Gatekeeper check"
  xcrun stapler validate "$OUT/$DMG_NAME"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$OUT/$DMG_NAME"
  spctl --assess --type execute --verbose=2 "$APP"
fi

(cd "$OUT" && shasum -a 256 "$DMG_NAME" >SHA256SUMS)

echo "==> Done"
cat "$OUT/SHA256SUMS"
if [ "$NOTARIZE" -eq 0 ]; then
  echo "Not notarized: this build is for local testing and Gatekeeper will reject it." >&2
fi
