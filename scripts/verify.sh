#!/usr/bin/env bash
# Validates the repository by area, with the same commands CI runs.
#
# Usage: scripts/verify.sh [--list] [--all] [area...]
#   no area: picks the areas from what changed against origin/main (plus uncommitted and untracked files).
#   --all    every area.
#   --list   prints what would run, without running anything.
#   Areas: rust, app, harness.
#
# An area whose files do not exist yet (no Cargo.toml, no app/) is reported as SKIPPED, not as a failure.
# An area whose files exist but whose tool is missing (cargo, node) is a FAIL: it could not be checked.
# Output: one line per check (OK / FAIL / SKIPPED); the output of a failing check is printed in full.
# Exit code: 1 if anything failed, 2 on incorrect usage.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ALL_AREAS="rust app harness"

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
      Cargo.toml|Cargo.lock|rust-toolchain.toml|clippy.toml|crates/*) add rust ;;
    esac
    case "$path" in
      app/*|crates/portero-ffi/*|scripts/build-xcframework.sh) add app ;;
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
  if xcode-select -p 2>/dev/null | grep -q CommandLineTools && [ -d /Applications/Xcode.app ]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
  fi
  # TODO(M2): replace this placeholder with the real project and scheme once M2 defines them, and add the
  # app's unit tests. Until then the area is skipped when no Xcode project exists.
  local project
  project="$(find "$ROOT/app" -maxdepth 2 -name '*.xcodeproj' -print -quit 2>/dev/null || true)"
  if [ -z "$project" ]; then skipped app "xcodebuild" "no Xcode project in app/ yet (M2 defines it)"; return; fi
  if [ "$LIST" -eq 0 ] && ! xcodebuild -version >/dev/null 2>&1; then skipped app "xcodebuild" "full Xcode is not selected (see the onboarding skill)"; return; fi
  step app . "build" "xcodebuild -project '${project#"$ROOT"/}' -scheme Portero -configuration Debug -destination 'platform=macOS' build"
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
