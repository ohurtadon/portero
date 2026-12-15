#!/usr/bin/env bash
# Validates the repository by area, with the same commands CI runs.
#
# Usage: scripts/verify.sh [--list] [--all] [area...]
#   no area: picks the areas from what changed against origin/main (plus uncommitted and untracked files).
#   --all    every area.
#   --list   prints what would run, without running anything.
#   Areas: rust, app, site, cask, licenses, harness.
#
# An area whose files do not exist yet (no Cargo.toml, no app/) is reported as SKIPPED, not as a failure.
# An area whose files exist but whose tool is missing (cargo, node) is a FAIL: it could not be checked.
# Output: one line per check (OK / FAIL / SKIPPED); the output of a failing check is printed in full.
# Exit code: 1 if anything failed, 2 on incorrect usage.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ALL_AREAS="rust app site cask licenses harness"

LIST=0
ALL=0
REQUESTED=""
for arg in "$@"; do
  case "$arg" in
    --list) LIST=1 ;;
    --all) ALL=1 ;;
    -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "Unknown option: $arg" >&2; exit 2 ;;
    *) REQUESTED="$REQUESTED $arg" ;;
  esac
done

# --- Pick the areas ----------------------------------------------------------------------------------
AREAS=""
add() { case " $AREAS " in *" $1 "*) ;; *) AREAS="$AREAS $1" ;; esac; }

areas_of() {
  AREAS=""
  local path
  while IFS= read -r path; do
    [ -n "$path" ] || continue
    case "$path" in
      Cargo.toml|Cargo.lock|rust-toolchain.toml|clippy.toml|crates/*|schema/*) add rust ;;
    esac
    case "$path" in
      app/*|crates/portinel-ffi/*|scripts/build-xcframework.sh) add app ;;
    esac
    case "$path" in
      site/*|schema/*|scripts/build-site.sh) add site ;;
    esac
    case "$path" in
      packaging/*|scripts/make-cask.sh|scripts/package-release.sh|app/Portinel.xcodeproj/*) add cask ;;
    esac
    case "$path" in
      Cargo.toml|Cargo.lock|crates/*/Cargo.toml|deny.toml|about.toml|about.hbs|THIRD-PARTY-LICENSES.txt|scripts/third-party-licenses.sh) add licenses ;;
    esac
    case "$path" in
      .claude/*|scripts/verify.sh|.github/workflows/*) add harness ;;
    esac
  done <<<"$1"
}

changed_files() {
  if ! git -C "$ROOT" rev-parse --verify -q origin/main >/dev/null; then
    echo "origin/main not found: run 'git fetch origin main', or pass an area (scripts/verify.sh rust) or --all." >&2
    return 1
  fi
  local base
  base="$(git -C "$ROOT" merge-base HEAD origin/main 2>/dev/null)" || base="origin/main"
  {
    git -C "$ROOT" diff --name-only "$base"
    git -C "$ROOT" diff --name-only HEAD
    git -C "$ROOT" ls-files --others --exclude-standard
  } | sort -u
}

SELECTION=""
if [ "$ALL" -eq 1 ]; then
  SELECTION="$ALL_AREAS"
elif [ -n "${REQUESTED# }" ]; then
  for a in $REQUESTED; do
    case " $ALL_AREAS " in
      *" $a "*) SELECTION="$SELECTION $a" ;;
      *) echo "Unknown area: $a (areas: $ALL_AREAS)" >&2; exit 2 ;;
    esac
  done
else
  FILES="$(changed_files)" || exit 2
  areas_of "$FILES"
  SELECTION="$AREAS"
  if [ -z "${SELECTION# }" ]; then
    echo "No changed file falls in an area with checks. Nothing to verify."
    exit 0
  fi
fi

# --- Execution ---------------------------------------------------------------------------------------
OK=0; FAILED=0; SKIPPED=0
OUTPUT="$(mktemp)"
trap 'rm -f "$OUTPUT"' EXIT

skipped() { # area label reason
  SKIPPED=$((SKIPPED + 1))
  echo "SKIPPED $1 $2 - $3"
}

# A tool that the area needs but cannot be found is a failure, never a skip: a skipped check must mean
# "nothing to check yet", not "could not check", or a green summary would hide unverified code.
missing() { # area label reason
  FAILED=$((FAILED + 1))
  echo "FAIL    $1 $2 - $3"
}

# Non-interactive shells (agents, IDE tasks) often skip the profile that puts rustup's tools on PATH.
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi

step() { # area directory label command
  local area="$1" dir="$2" label="$3" cmd="$4"
  if [ "$LIST" -eq 1 ]; then
    printf '%-8s %s$ %s\n' "$area" "$dir" "$cmd"
    return
  fi
  local start=$SECONDS
  if (cd "$ROOT/$dir" && eval "$cmd") >"$OUTPUT" 2>&1; then
    OK=$((OK + 1))
    echo "OK      $area $label ($((SECONDS - start))s)"
  else
    FAILED=$((FAILED + 1))
    echo "FAIL    $area $label ($((SECONDS - start))s)"
    echo "--- output of: $cmd (in $dir)"
    cat "$OUTPUT"
    echo "---"
  fi
}

area_rust() {
  if [ ! -f "$ROOT/Cargo.toml" ]; then skipped rust "cargo checks" "no Cargo.toml yet (created in M0)"; return; fi
  if ! command -v cargo >/dev/null 2>&1 && [ "$LIST" -eq 0 ]; then missing rust "cargo checks" "Cargo.toml exists but cargo is not on PATH (see the onboarding skill)"; return; fi
  step rust . "fmt" "cargo fmt --all --check"
  step rust . "clippy" "cargo clippy --workspace --all-targets -- -D warnings"
  step rust . "tests" "cargo test --workspace"
}

area_app() {
  if [ ! -d "$ROOT/app" ]; then skipped app "xcodebuild" "no app/ directory yet (created in M2)"; return; fi
  # xcodebuild needs the full Xcode, not the Command Line Tools.
  if [ -z "${DEVELOPER_DIR:-}" ] && [[ "$(xcode-select -p 2>/dev/null)" == *CommandLineTools ]] && [ -d /Applications/Xcode.app ]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
  fi
  if [ "$LIST" -eq 0 ] && ! xcodebuild -version >/dev/null 2>&1; then missing app "xcodebuild" "full Xcode is not selected (see the onboarding skill)"; return; fi
  local prior_failures=$FAILED
  step app . "XCFramework" "scripts/build-xcframework.sh"
  if [ "$FAILED" -ne "$prior_failures" ]; then return; fi
  step app . "build" "xcodebuild -project app/Portinel.xcodeproj -scheme Portinel -configuration Debug -destination 'platform=macOS' -derivedDataPath app/.build/DerivedData CODE_SIGNING_ALLOWED=NO build"
}

area_site() {
  if [ ! -d "$ROOT/site" ]; then skipped site "build and checks" "no site/ directory yet"; return; fi
  if ! command -v python3 >/dev/null 2>&1 && [ "$LIST" -eq 0 ]; then missing site "build and checks" "site/ exists but python3 is not on PATH"; return; fi
  step site . "build and checks" "scripts/build-site.sh --check"
}

area_cask() {
  if [ ! -d "$ROOT/packaging/homebrew" ]; then skipped cask "template and generator" "no packaging/homebrew yet"; return; fi
  if ! command -v ruby >/dev/null 2>&1 && [ "$LIST" -eq 0 ]; then missing cask "template and generator" "packaging/homebrew exists but ruby is not on PATH"; return; fi
  step cask . "template and generator" "scripts/make-cask.sh --check"
}

area_licenses() {
  if [ ! -f "$ROOT/deny.toml" ]; then skipped licenses "license policy and notices" "no deny.toml yet"; return; fi
  if [ "$LIST" -eq 0 ]; then
    if ! command -v cargo >/dev/null 2>&1; then missing licenses "license policy and notices" "cargo is not on PATH (see the onboarding skill)"; return; fi
    if ! command -v cargo-deny >/dev/null 2>&1 || ! command -v cargo-about >/dev/null 2>&1; then
      missing licenses "license policy and notices" "cargo-deny and cargo-about are required: brew install cargo-deny cargo-about"
      return
    fi
  fi
  step licenses . "policy" "cargo deny --locked check licenses sources"
  step licenses . "third-party notices" "scripts/third-party-licenses.sh --check"
}

area_harness() {
  if ! ls "$ROOT"/.claude/hooks/*.test.mjs >/dev/null 2>&1; then skipped harness "hook tests" "no hook tests found"; return; fi
  if ! command -v node >/dev/null 2>&1 && [ "$LIST" -eq 0 ]; then missing harness "hook tests" "hook tests exist but node is not on PATH (see the onboarding skill)"; return; fi
  step harness . "hook tests" "node --test --test-reporter=dot .claude/hooks/*.test.mjs"
}

for a in $SELECTION; do
  "area_$a"
done

if [ "$LIST" -eq 1 ]; then exit 0; fi
echo "Summary: $OK OK, $FAILED failed, $SKIPPED skipped (areas:$SELECTION)"
[ "$FAILED" -eq 0 ] || exit 1
exit 0
