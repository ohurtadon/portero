#!/usr/bin/env bash
# Builds the website: copies site/ and the manifest JSON Schema into _site/, then checks the result.
#
# Usage: scripts/build-site.sh [--check]
#   no option: builds into _site/ (git-ignored), which is what the Pages workflow uploads.
#   --check    builds into a temporary directory and removes it; used by scripts/verify.sh.
#
# The checks keep the site as private as the app: no external scripts, styles, fonts, images or requests, and no
# broken in-page or local links. Needs python3 only to confirm the schema is valid JSON.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SITE="$ROOT/site"

case "${1:-}" in
  "") OUT="$ROOT/_site"; rm -rf "$OUT" ;;
  --check) OUT="$(mktemp -d)"; trap 'rm -rf "$OUT"' EXIT ;;
  *) echo "Usage: scripts/build-site.sh [--check]" >&2; exit 2 ;;
esac

mkdir -p "$OUT/schema/v1"
cp -R "$SITE/." "$OUT/"
# The schema is published under a versioned path so a v2 manifest can get its own without breaking `$schema` URLs.
cp "$ROOT/schema/portinel.schema.json" "$OUT/schema/v1/portinel.schema.json"

fail=0
problem() { echo "site: $*" >&2; fail=1; }

for f in index.html styles.css main.js favicon.svg schema/v1/portinel.schema.json; do
  [ -f "$OUT/$f" ] || problem "missing $f"
done

python3 -I -m json.tool "$OUT/schema/v1/portinel.schema.json" >/dev/null 2>&1 || problem "the schema is not valid JSON"

# Nothing may load from, or talk to, another origin. Links to other pages (<a href>) are fine.
external='(https?:)?//'
if grep -REn --include='*.html' --include='*.css' --include='*.js' \
  -e "<script[^>]*src=[\"']?$external" \
  -e "<link[^>]*href=[\"']?$external" \
  -e "<(img|source|iframe|embed|object)[^>]*(src|data)=[\"']?$external" \
  -e "url\([\"']?$external" \
  -e "@import" \
  -e "fetch\(|XMLHttpRequest|WebSocket|sendBeacon|EventSource" \
  "$OUT"; then
  problem "external loads or network calls found (lines above)"
fi

# Every in-page link needs a matching id.
while IFS= read -r anchor; do
  [ -n "$anchor" ] || continue
  grep -q "id=\"$anchor\"" "$OUT/index.html" || problem "href=\"#$anchor\" has no matching id"
done < <(grep -oE 'href="#[^"]+"' "$OUT/index.html" | sed -E 's/href="#(.*)"/\1/' | sort -u)

# Every local file a page points at must exist.
while IFS= read -r target; do
  [ -n "$target" ] || continue
  [ -e "$OUT/$target" ] || problem "$target is referenced but does not exist"
done < <(grep -ohE '(href|src)="[^":#]+"' "$OUT/index.html" | sed -E 's/^(href|src)="(.*)"$/\2/' | grep -vE '^(https?:|mailto:|//)' | sort -u)

if [ "$fail" -ne 0 ]; then exit 1; fi
echo "site: built and checked ($(find "$OUT" -type f | wc -l | tr -d ' ') files)"
