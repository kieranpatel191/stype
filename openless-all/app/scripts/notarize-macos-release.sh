#!/usr/bin/env bash
# Notarize both distributed app bundles, then rebuild every artifact from the stapled apps.

set -euo pipefail

cd "$(dirname "$0")/.."

VERSION="$(node -p "require('./package.json').version")"
PROFILE="${APPLE_NOTARY_PROFILE:-skyapp}"
IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application: feng yang (42M7GZT4B7)}"
UPDATER_KEY="${TAURI_SIGNING_PRIVATE_KEY_PATH:-${HOME}/.config/appops/secrets/stype-tauri-updater.key}"

BUNDLE_ROOT="src-tauri/target/release/bundle"
TAURI_APP="${BUNDLE_ROOT}/macos/Stype.app"
LOCAL_APP="src-tauri/target/release/local-bundle/macos/Stype.app"
LOCAL_ZIP="src-tauri/target/release/local-bundle/macos/Stype-${VERSION}-aarch64.zip"
UPDATER="${BUNDLE_ROOT}/macos/Stype.app.tar.gz"
DMG="${BUNDLE_ROOT}/dmg/Stype_${VERSION}_aarch64.dmg"
DMG_SCRIPT="${BUNDLE_ROOT}/dmg/bundle_dmg.sh"
NOTARY_DIR="${BUNDLE_ROOT}/notary"

for required in "$TAURI_APP" "$LOCAL_APP" "$DMG_SCRIPT" "$UPDATER_KEY"; do
  if [ ! -e "$required" ]; then
    echo "required release input missing: $required" >&2
    exit 2
  fi
done

mkdir -p "$NOTARY_DIR"

notarize_app() {
  local label="$1"
  local app_path="$2"
  local upload="${NOTARY_DIR}/${label}-notary-upload.zip"
  local receipt="${NOTARY_DIR}/${label}-notary-result.json"
  local status

  rm -f "$upload" "$receipt"
  ditto -c -k --keepParent "$app_path" "$upload"
  xcrun notarytool submit "$upload" \
    --keychain-profile "$PROFILE" \
    --wait \
    --output-format json > "$receipt"

  status="$(jq -r '.status // empty' "$receipt")"
  if [ "$status" != "Accepted" ]; then
    echo "Apple notarization rejected ${label}: ${status:-unknown}" >&2
    cat "$receipt" >&2
    exit 3
  fi

  xcrun stapler staple "$app_path"
  xcrun stapler validate "$app_path"
  spctl --assess --type execute --verbose=4 "$app_path"
}

codesign --verify --deep --strict --verbose=2 "$TAURI_APP"
codesign --verify --deep --strict --verbose=2 "$LOCAL_APP"
notarize_app "tauri-app" "$TAURI_APP"
notarize_app "local-app" "$LOCAL_APP"

rm -f "$UPDATER" "${UPDATER}.sig" "$LOCAL_ZIP" "$DMG"
COPYFILE_DISABLE=1 tar -C "${BUNDLE_ROOT}/macos" -czf "$UPDATER" Stype.app
TAURI_SIGNING_PRIVATE_KEY_PATH="$UPDATER_KEY" \
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" \
  npm run tauri -- signer sign "$UPDATER"
ditto -c -k --keepParent "$LOCAL_APP" "$LOCAL_ZIP"

DMG_SOURCE="$(mktemp -d -t stype-dmg.XXXXXX)"
cleanup() {
  rm -rf "$DMG_SOURCE"
}
trap cleanup EXIT
ditto "$TAURI_APP" "${DMG_SOURCE}/Stype.app"
"$DMG_SCRIPT" \
  --volname "Stype" \
  --window-size 500 350 \
  --icon-size 128 \
  --icon "Stype.app" 150 170 \
  --hide-extension "Stype.app" \
  --app-drop-link 350 170 \
  --codesign "$IDENTITY" \
  --notarize "$PROFILE" \
  "$DMG" "$DMG_SOURCE"

xcrun stapler validate "$DMG"
spctl --assess --type open --context context:primary-signature --verbose=4 "$DMG"
echo "notarized release artifacts ready: Stype ${VERSION}"
