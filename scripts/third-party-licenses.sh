#!/usr/bin/env bash
# Generates THIRD-PARTY-LICENSES.txt: the notices and license texts of the Rust crates that ship in Portinel.
#
# Usage: scripts/third-party-licenses.sh [--check]
#   no option  rewrites THIRD-PARTY-LICENSES.txt.
#   --check    fails if the committed file is out of date (run it after changing Cargo.lock).
#
# Needs cargo-about (`brew install cargo-about`, or `cargo install --locked cargo-about`). The configuration is
# about.toml and the template is about.hbs. Portinel's own crates are left out: LICENSE-MIT and LICENSE-APACHE cover them.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUTPUT_FILE="$ROOT/THIRD-PARTY-LICENSES.txt"

CHECK=0
for arg in "$@"; do
  case "$arg" in
    --check) CHECK=1 ;;
    -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
if ! command -v cargo-about >/dev/null 2>&1; then
  echo 'cargo-about is required: brew install cargo-about (or: cargo install --locked cargo-about).' >&2
  exit 1
fi

RAW="$(mktemp)"
GENERATED="$(mktemp)"
trap 'rm -f "$RAW" "$GENERATED"' EXIT

cd "$ROOT"
cargo about generate --locked --config about.toml about.hbs >"$RAW"
# cargo-about lists the workspace crates too, because they declare no `publish = false`.
grep -v -E '^- portinel-[a-z-]+ ' "$RAW" >"$GENERATED"

if [ "$CHECK" -eq 1 ]; then
  if [ ! -f "$OUTPUT_FILE" ] || ! diff -u "$OUTPUT_FILE" "$GENERATED" >/dev/null; then
    echo "THIRD-PARTY-LICENSES.txt is out of date: run scripts/third-party-licenses.sh and commit the result." >&2
    exit 1
  fi
  echo "THIRD-PARTY-LICENSES.txt is up to date."
else
  cp "$GENERATED" "$OUTPUT_FILE"
  echo "Wrote $OUTPUT_FILE"
fi
