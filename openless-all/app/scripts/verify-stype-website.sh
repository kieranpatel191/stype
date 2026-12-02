#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?usage: verify-stype-website.sh VERSION DOMAIN}"
DOMAIN="${2:?usage: verify-stype-website.sh VERSION DOMAIN}"
BASE_URL="https://${DOMAIN}"
DMG_URL="${BASE_URL}/downloads/stable/${VERSION}/Stype_${VERSION}_aarch64.dmg"
UNIFIED_UPDATER_MANIFEST_URL="${BASE_URL}/updater/latest.json"
UPDATER_MANIFEST_URL="${BASE_URL}/downloads/stable/latest-darwin-aarch64-public.json"

INDEX="$(curl -fsS "${BASE_URL}/")"
grep -Fq '语言即世界' <<< "$INDEX"
grep -Fq "content=\"${VERSION}\"" <<< "$INDEX"
if grep -Fq 'assets/dl' <<< "$INDEX"; then
  echo "stale placeholder download path found online" >&2
  exit 10
fi
if ! grep -Fq "/downloads/stable/${VERSION}/Stype_${VERSION}_aarch64.dmg" <<< "$INDEX"; then
  echo "current DMG link missing online" >&2
  exit 11
fi

curl -fsS "${BASE_URL}/latest.json" | python3 -c "import json,sys; data=json.load(sys.stdin); assert data['version'] == '${VERSION}', data"
UNIFIED_ASSET_URL="$(curl -fsS "$UNIFIED_UPDATER_MANIFEST_URL" | python3 -c "import json,sys; data=json.load(sys.stdin); assert data['version'] == '${VERSION}', data; assert data.get('notes','').strip(), data; p=data['platforms']['darwin-aarch64']; assert len(p['sha256']) == 64, p; assert p['signature'], p; print(p['url'])")"
UPDATER_URL="$(curl -fsS "$UPDATER_MANIFEST_URL" | python3 -c "import json,sys; data=json.load(sys.stdin); assert data['version'] == '${VERSION}', data; assert data['signature'], data; print(data['url'])")"
DMG_HEADERS="$(curl -fsSI "$DMG_URL")"
UNIFIED_HEADERS="$(curl -fsSI "$UNIFIED_ASSET_URL")"
UPDATER_HEADERS="$(curl -fsSI "$UPDATER_URL")"
VIDEO_HEADERS="$(curl -fsSI "${BASE_URL}/assets/video/stype-promo.mp4")"
LOGO_HEADERS="$(curl -fsSI "${BASE_URL}/assets/stype-logo.png?v=2")"

grep -Eiq '^HTTP/.* 200|^HTTP/.* 302' <<< "$DMG_HEADERS"
grep -Eiq '^HTTP/.* 200|^HTTP/.* 302' <<< "$UNIFIED_HEADERS"
grep -Eiq '^HTTP/.* 200|^HTTP/.* 302' <<< "$UPDATER_HEADERS"
grep -Eiq '^HTTP/.* 200' <<< "$VIDEO_HEADERS"
grep -Eiq '^HTTP/.* 200' <<< "$LOGO_HEADERS"

echo "verified ${BASE_URL} ${VERSION}"
