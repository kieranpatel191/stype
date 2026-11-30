#!/usr/bin/env bash
# Build signed DMG from Developer ID-signed Stype.app, notarize once via Apple Notary
# (which notarizes both the DMG container and the enclosed Stype.app + Mach-O binary),
# staple both DMG and Stype.app, sync local-bundle, and sign the Tauri updater archive.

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
NOTARY_DIR="${BUNDLE_ROOT}/notary"

for required in "$TAURI_APP" "$UPDATER_KEY"; do
  if [ ! -e "$required" ]; then
    echo "required release input missing: $required" >&2
    exit 2
  fi
done

mkdir -p "$NOTARY_DIR" "${BUNDLE_ROOT}/dmg" "$(dirname "$LOCAL_APP")"

xattr -cr "$TAURI_APP" 2>/dev/null || true
codesign --verify --deep --strict --verbose=2 "$TAURI_APP"

DMG_SOURCE="$(mktemp -d -t stype-dmg.XXXXXX)"
cleanup() {
  rm -rf "$DMG_SOURCE"
}
trap cleanup EXIT

rm -f "$DMG"
ditto "$TAURI_APP" "${DMG_SOURCE}/Stype.app"
ln -s /Applications "${DMG_SOURCE}/Applications"
hdiutil create -volname "Stype" -srcfolder "$DMG_SOURCE" -ov -format UDZO -imagekey zlib-level=9 "$DMG"
codesign --force --sign "$IDENTITY" --timestamp "$DMG"

DMG_SUBMIT="${NOTARY_DIR}/dmg-submit.json"
DMG_INFO="${NOTARY_DIR}/dmg-info.json"
SUBMISSION_ID=""

for attempt in 1 2 3 4 5 6; do
  S3_FLAG="--no-s3-acceleration"
  if [ "$attempt" -eq 6 ]; then
    S3_FLAG="--s3-acceleration"
  fi
  echo "[notarize] uploading $(basename "$DMG") (attempt ${attempt}/6, ${S3_FLAG})..." >&2
  rm -f "$DMG_SUBMIT"
  if xcrun notarytool submit "$DMG" \
    --keychain-profile "$PROFILE" \
    "$S3_FLAG" \
    --output-format json > "$DMG_SUBMIT"; then
    SUBMISSION_ID="$(jq -r '.id // empty' "$DMG_SUBMIT")"
    if [ -n "$SUBMISSION_ID" ]; then
      break
    fi
  fi
  echo "[notarize] upload attempt ${attempt} failed, retrying in 5s..." >&2
  sleep 5
done

if [ -z "$SUBMISSION_ID" ]; then
  echo "Apple notarization upload failed after 6 attempts" >&2
  [ -f "$DMG_SUBMIT" ] && cat "$DMG_SUBMIT" >&2 || true
  exit 3
fi

echo "[notarize] submitted $(basename "$DMG") (id=${SUBMISSION_ID}), polling Apple Notary..." >&2
POLL_FAILS=0
STATUS="In Progress"
while :; do
  if xcrun notarytool info "$SUBMISSION_ID" \
    --keychain-profile "$PROFILE" \
    --output-format json > "$DMG_INFO" 2>/dev/null; then
    POLL_FAILS=0
    STATUS="$(jq -r '.status // empty' "$DMG_INFO")"
    echo "[notarize] id=${SUBMISSION_ID} status=${STATUS}" >&2
    if [ "$STATUS" != "In Progress" ]; then
      break
    fi
  else
    POLL_FAILS=$((POLL_FAILS + 1))
    if [ "$POLL_FAILS" -ge 20 ]; then
      echo "Apple notarization polling failed repeatedly for ${SUBMISSION_ID}" >&2
      exit 3
    fi
  fi
  sleep 20
done

if [ "$STATUS" != "Accepted" ]; then
  echo "Apple notarization rejected dmg: ${STATUS:-unknown} (id=${SUBMISSION_ID})" >&2
  xcrun notarytool log "$SUBMISSION_ID" --keychain-profile "$PROFILE" "${NOTARY_DIR}/dmg-notary-log.json" >&2 || true
  [ -f "${NOTARY_DIR}/dmg-notary-log.json" ] && cat "${NOTARY_DIR}/dmg-notary-log.json" >&2 || true
  exit 3
fi

xcrun stapler staple "$DMG"
xcrun stapler validate "$DMG"
spctl --assess --type open --context context:primary-signature --verbose=4 "$DMG"

xcrun stapler staple "$TAURI_APP"
xcrun stapler validate "$TAURI_APP"
spctl --assess --type execute --verbose=4 "$TAURI_APP"

rm -rf "$LOCAL_APP" "$LOCAL_ZIP" "$UPDATER" "${UPDATER}.sig"
ditto "$TAURI_APP" "$LOCAL_APP"
xcrun stapler validate "$LOCAL_APP"
spctl --assess --type execute --verbose=4 "$LOCAL_APP"

COPYFILE_DISABLE=1 tar -C "${BUNDLE_ROOT}/macos" -czf "$UPDATER" Stype.app
TAURI_SIGNING_PRIVATE_KEY_PATH="$UPDATER_KEY" \
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" \
  npm run tauri -- signer sign "$UPDATER"

ditto -c -k --keepParent "$LOCAL_APP" "$LOCAL_ZIP"

echo "notarized release artifacts ready: Stype ${VERSION}"
