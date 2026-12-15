#!/usr/bin/env bash
# Generates the Homebrew cask for one release from the checksum the release pipeline wrote.
#
# Usage: scripts/make-cask.sh <version X.Y.Z> <path to SHA256SUMS>   prints the cask on stdout
#        scripts/make-cask.sh --check                                self-test with sample values
#
# The cask lives in the tap repository (ohurtadon/homebrew-tap, Casks/portinel.rb), not here; this repository keeps
# only the template (packaging/homebrew/portinel.rb.in) and this generator. docs/RELEASING.md says how a release
# reaches the tap. Needs ruby only for --check, to confirm the output is valid Ruby.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TEMPLATE="$ROOT/packaging/homebrew/portinel.rb.in"
VERSION_RE='^[0-9]+\.[0-9]+\.[0-9]+$'
SHA_RE='^[0-9a-f]{64}$'

render() { # version sha256
  sed -e "s/@VERSION@/$1/g" -e "s/@SHA256@/$2/g" "$TEMPLATE"
}

# Prints the checksum of Portinel-<version>.dmg in a `shasum -a 256` file, or fails.
checksum_of() { # version sums-file
  local name="Portinel-$1.dmg" sha count
  [ -f "$2" ] || { echo "make-cask: $2 does not exist" >&2; return 1; }
  count="$(awk -v n="$name" '$2 == n || $2 == "*" n' "$2" | wc -l | tr -d ' ')"
  [ "$count" = "1" ] || { echo "make-cask: expected one line for $name in $2, found $count" >&2; return 1; }
  sha="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1 }' "$2")"
  [[ "$sha" =~ $SHA_RE ]] || { echo "make-cask: the checksum of $name is not 64 lowercase hex digits" >&2; return 1; }
  printf '%s\n' "$sha"
}

generate() { # version sums-file
  [[ "$1" =~ $VERSION_RE ]] || { echo "make-cask: '$1' is not a version X.Y.Z" >&2; return 1; }
  local sha
  sha="$(checksum_of "$1" "$2")" || return 1
  render "$1" "$sha"
}

check() {
  local fail=0
  tmp="$(mktemp -d)" # global on purpose: the EXIT trap runs after this function has returned
  trap 'rm -rf "$tmp"' EXIT
  problem() { echo "make-cask --check: $*" >&2; fail=1; }

  local sha
  sha="$(printf 'a%.0s' $(seq 1 64))"
  printf '%s  Portinel-1.2.3.dmg\n' "$sha" > "$tmp/SHA256SUMS"
  generate 1.2.3 "$tmp/SHA256SUMS" > "$tmp/portinel.rb" || problem "could not generate with sample values"

  if command -v ruby >/dev/null 2>&1; then
    ruby -c "$tmp/portinel.rb" >/dev/null 2>&1 || problem "the generated cask is not valid Ruby"
  else
    problem "ruby is not on PATH"
  fi
  grep -q '^  version "1.2.3"$' "$tmp/portinel.rb" || problem "version was not filled in"
  grep -q "^  sha256 \"$sha\"\$" "$tmp/portinel.rb" || problem "sha256 was not filled in"
  if grep -qE '@[A-Z0-9_]+@' "$tmp/portinel.rb"; then problem "an unfilled placeholder is left"; fi

  # The cask must agree with what the packaging script produces.
  grep -q 'APP_NAME="Portinel"' "$ROOT/scripts/package-release.sh" && grep -q '^  app "Portinel.app"$' "$tmp/portinel.rb" \
    || problem "the app name in the cask does not match scripts/package-release.sh"
  grep -q 'DMG_NAME="$APP_NAME-$VERSION.dmg"' "$ROOT/scripts/package-release.sh" \
    && grep -q 'releases/download/v#{version}/Portinel-#{version}.dmg' "$tmp/portinel.rb" \
    || problem "the DMG name in the cask does not match scripts/package-release.sh"
  grep -q 'Contents/Helpers/portinel' "$ROOT/scripts/package-release.sh" \
    && grep -q 'Portinel.app/Contents/Helpers/portinel"$' "$tmp/portinel.rb" \
    || problem "the CLI path in the cask does not match scripts/package-release.sh"
  grep -q 'MACOSX_DEPLOYMENT_TARGET = 14.0' "$ROOT/app/Portinel.xcodeproj/project.pbxproj" \
    && grep -q '^  depends_on macos: :sonoma$' "$tmp/portinel.rb" \
    || problem "the minimum macOS in the cask does not match the app's deployment target (macOS 14)"
  grep -q 'PRODUCT_BUNDLE_IDENTIFIER = io.github.ohurtadon.portinel;' "$ROOT/app/Portinel.xcodeproj/project.pbxproj" \
    && grep -q 'quit: "io.github.ohurtadon.portinel"' "$tmp/portinel.rb" \
    || problem "the bundle identifier in the cask does not match the app's"

  # Bad input must be refused, never turned into a cask.
  generate 1.2 "$tmp/SHA256SUMS" >/dev/null 2>&1 && problem "accepted a version that is not X.Y.Z"
  generate 9.9.9 "$tmp/SHA256SUMS" >/dev/null 2>&1 && problem "accepted a version with no checksum line"
  printf 'abc123  Portinel-1.2.3.dmg\n' > "$tmp/short"
  generate 1.2.3 "$tmp/short" >/dev/null 2>&1 && problem "accepted a checksum that is not 64 hex digits"
  printf '%s  Portinel-1.2.3.dmg\n%s  Portinel-1.2.3.dmg\n' "$sha" "$sha" > "$tmp/twice"
  generate 1.2.3 "$tmp/twice" >/dev/null 2>&1 && problem "accepted two checksum lines for one DMG"

  [ "$fail" -eq 0 ] || return 1
  echo "make-cask: template and generator checked"
}

case "${1:-}" in
  --check) check ;;
  "" | -*) echo "Usage: scripts/make-cask.sh <version X.Y.Z> <SHA256SUMS> | --check" >&2; exit 2 ;;
  *)
    [ "$#" -eq 2 ] || { echo "Usage: scripts/make-cask.sh <version X.Y.Z> <SHA256SUMS> | --check" >&2; exit 2; }
    generate "$1" "$2"
    ;;
esac
