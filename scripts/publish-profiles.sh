#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Publikuje pakiety presetów producentów w repozytorium presetów (domyślnie damian5602/plyline-profiles):
# kopiuje profiles/ do jego klonu, commit + tag, buduje podpisane archiwa, katalog drukarek
# (printer-catalog.json – kreator małego instalatora) i indeks (`plyline-cli presets bundle`)
# i tworzy wydanie z tymi plikami. Klucz podpisu nie opuszcza komputera.
#
#   PLYLINE_UPDATE_KEY_FILE=~/.plyline-keys/plyline-update.key scripts/publish-profiles.sh profiles-2026.12.20
#   scripts/publish-profiles.sh --dry-run profiles-test     # tylko lokalnie: kopia, archiwa w dist/, bez push i wydania
#
# Zmienne: PLYLINE_PROFILES_DIR (klon repozytorium presetów, domyślnie ../plyline-profiles),
# PLYLINE_PROFILES_REPO (owner/nazwa na GitHubie), PLYLINE_UPDATE_KEY_FILE (klucz z `presets keygen`).
set -euo pipefail

DRY=0
if [ "${1:-}" = "--dry-run" ]; then DRY=1; shift; fi
TAG=${1:?usage: scripts/publish-profiles.sh [--dry-run] <tag, e.g. profiles-2026.12.20>}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REPO_DIR=$(cd "${PLYLINE_PROFILES_DIR:-$ROOT/../plyline-profiles}" && pwd)
GH_REPO=${PLYLINE_PROFILES_REPO:-damian5602/plyline-profiles}
DIST="$REPO_DIR/dist"

case "$TAG" in *[!A-Za-z0-9._-]*) echo "Invalid tag: $TAG" >&2; exit 1 ;; esac
if [ "$DRY" = 0 ]; then
  : "${PLYLINE_UPDATE_KEY_FILE:?set PLYLINE_UPDATE_KEY_FILE to the signing key (plyline-update.key)}"
  [ -f "$PLYLINE_UPDATE_KEY_FILE" ] || { echo "Key file not found: $PLYLINE_UPDATE_KEY_FILE" >&2; exit 1; }
  if gh release view "$TAG" --repo "$GH_REPO" >/dev/null 2>&1; then
    echo "Release $TAG already exists in $GH_REPO – published files are never replaced" >&2; exit 1
  fi
fi
if [ -n "$(git -C "$REPO_DIR" status --porcelain)" ]; then
  echo "$REPO_DIR has uncommitted changes – commit or discard them first" >&2; exit 1
fi

echo "== Validating presets"
(cd "$ROOT" && cargo run -q --release -p cli -- presets validate --strict)

echo "== Copying profiles/ to $REPO_DIR/profiles"
rm -rf "$REPO_DIR/profiles"
mkdir -p "$REPO_DIR/profiles"
for d in "$ROOT"/profiles/*/; do cp -r "$d" "$REPO_DIR/profiles/"; done
git -C "$REPO_DIR" add -A
if git -C "$REPO_DIR" diff --cached --quiet; then
  echo "No preset changes since the last commit"
else
  git -C "$REPO_DIR" commit -q -m "Vendor presets $TAG"
fi

# Czas indeksu = czas commita (rośnie z wydaniami; aplikacja odrzuca starszy indeks).
export SOURCE_DATE_EPOCH
SOURCE_DATE_EPOCH=$(git -C "$REPO_DIR" log -1 --format=%ct)
rm -rf "$DIST"
SIGN=()
[ "$DRY" = 0 ] && SIGN=(--sign-key "$PLYLINE_UPDATE_KEY_FILE")
echo "== Building archives and index"
(cd "$ROOT" && cargo run -q --release -p cli -- --profiles "$REPO_DIR/profiles" presets bundle --out "$DIST" \
  --base-url "https://github.com/$GH_REPO/releases/download/$TAG" "${SIGN[@]}")

if [ "$DRY" = 1 ]; then
  echo "Dry run: files in $DIST (unsigned), nothing pushed. Undo the local commit with: git -C \"$REPO_DIR\" reset --hard HEAD~1"
  exit 0
fi
[ -f "$DIST/profiles-index.json.sig" ] || { echo "Index was not signed" >&2; exit 1; }
[ -f "$DIST/printer-catalog.json" ] || { echo "Printer catalog was not built" >&2; exit 1; }

echo "== Pushing and creating release $TAG in $GH_REPO"
git -C "$REPO_DIR" tag -a "$TAG" -m "Vendor presets $TAG"
git -C "$REPO_DIR" push -q origin HEAD "$TAG"
gh release create "$TAG" --repo "$GH_REPO" --draft --verify-tag --title "$TAG" \
  --notes "Vendor preset packages for Plyline Slicer. Installed and updated from inside the app."
gh release upload "$TAG" --repo "$GH_REPO" "$DIST"/*
gh release edit "$TAG" --repo "$GH_REPO" --draft=false
echo "Published: https://github.com/$GH_REPO/releases/tag/$TAG"
