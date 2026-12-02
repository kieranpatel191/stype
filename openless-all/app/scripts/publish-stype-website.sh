#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?usage: publish-stype-website.sh VERSION DOMAIN WEBSITE_DIR}"
DOMAIN="${2:?usage: publish-stype-website.sh VERSION DOMAIN WEBSITE_DIR}"
WEBSITE_DIR="${3:?usage: publish-stype-website.sh VERSION DOMAIN WEBSITE_DIR}"

SLUG="stype"
CHANNEL="${APPOPS_CHANNEL:-stable}"
HOST="${APPOPS_VPS_HOST:-my-vps}"
NAS_HOST="${APPOPS_NAS_HOST:-lc3-via-vps}"
SITE_ROOT="/var/www/appops-sites/${SLUG}"
REMOTE_RELEASE_ROOT="${APPOPS_VPS_RELEASES_ROOT:-/var/www/software-releases}"
NAS_RELEASE_ROOT="${APPOPS_NAS_RELEASES_ROOT:-/lzcsys/data/software-releases}"
REMOTE_RELEASE_JSON="${REMOTE_RELEASE_ROOT}/${SLUG}/${CHANNEL}/${VERSION}/release.json"

promote_updater_aliases() {
  local remote_host="$1"
  local releases_root="$2"
  ssh "$remote_host" bash -s -- "$releases_root" "$SLUG" "$CHANNEL" "$VERSION" <<'REMOTE_SCRIPT'
set -euo pipefail

releases_root="$1"
slug="$2"
channel="$3"
version="$4"
channel_dir="${releases_root}/${slug}/${channel}"
version_dir="${channel_dir}/${version}"

for file in Stype.app.tar.gz Stype.app.tar.gz.sig latest-darwin-aarch64-public.json updater-latest.json; do
  test -f "${version_dir}/${file}"
done

# Publish the payload first and the manifest last so clients never see a new
# version that still points at the previous package.
for file in Stype.app.tar.gz Stype.app.tar.gz.sig latest-darwin-aarch64-public.json updater-latest.json; do
  temp="${channel_dir}/.${file}.${version}.next"
  cp "${version_dir}/${file}" "$temp"
  mv -f "$temp" "${channel_dir}/${file}"
done
REMOTE_SCRIPT
}

if [ ! -d "$WEBSITE_DIR" ]; then
  echo "websiteDir not found: $WEBSITE_DIR" >&2
  exit 2
fi
WORK_DIR="$(mktemp -d -t stype-website.XXXXXX)"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

SITE_DIR="${WORK_DIR}/site"
RELEASE_JSON="${WORK_DIR}/release.json"
mkdir -p "$SITE_DIR"
ssh "$HOST" "cat $(printf '%q' "$REMOTE_RELEASE_JSON")" > "$RELEASE_JSON"
if ! jq -e --arg version "$VERSION" '.version == $version' "$RELEASE_JSON" >/dev/null; then
  echo "remote release.json does not match version ${VERSION}: ${REMOTE_RELEASE_JSON}" >&2
  exit 3
fi

rsync -az --delete \
  --exclude '.DS_Store' \
  --exclude '.gitignore' \
  --exclude '.workflow' \
  --exclude 'components-archive' \
  --exclude 'draft-*.html' \
  --exclude '*.md' \
  --exclude 'assets/dl' \
  "${WEBSITE_DIR}/" "$SITE_DIR/"

jq 'del(.jobId, .artifacts)' "$RELEASE_JSON" > "$SITE_DIR/latest.json"
cp "$RELEASE_JSON" "$SITE_DIR/release.json"
mkdir -p "$SITE_DIR/updater"
REMOTE_UPDATER_MANIFEST="${REMOTE_RELEASE_ROOT}/${SLUG}/${CHANNEL}/${VERSION}/updater-latest.json"
ssh "$HOST" "cat $(printf '%q' "$REMOTE_UPDATER_MANIFEST")" > "$SITE_DIR/updater/latest.json"
jq -e --arg version "$VERSION" '.version == $version and (.platforms["darwin-aarch64"].signature | length > 40) and (.platforms["darwin-aarch64"].sha256 | length == 64)' "$SITE_DIR/updater/latest.json" >/dev/null

if grep -R "assets/dl" "$SITE_DIR" >/dev/null; then
  echo "stale placeholder download path found in prepared site" >&2
  grep -R "assets/dl" "$SITE_DIR" >&2 || true
  exit 5
fi
if ! grep -Fq "<meta name=\"app-version\" content=\"${VERSION}\"" "$SITE_DIR/index.html"; then
  echo "index.html does not advertise version ${VERSION}" >&2
  exit 6
fi

promote_updater_aliases "$HOST" "$REMOTE_RELEASE_ROOT"
if [ "${APPOPS_REQUIRE_NAS:-0}" = "1" ]; then
  promote_updater_aliases "$NAS_HOST" "$NAS_RELEASE_ROOT"
else
  promote_updater_aliases "$NAS_HOST" "$NAS_RELEASE_ROOT" || echo "WARN: NAS ($NAS_HOST) offline or unreachable, skipped NAS updater alias sync" >&2
fi

if [[ "$DOMAIN" == *.sopc.club ]] && [ -f "$HOME/.skywebssh/bin/aliyun-dns.py" ]; then
  DNS_RR="${DOMAIN%.sopc.club}"
  VPS_IP="${APPOPS_VPS_IP:-8.217.100.146}"
  python3 "$HOME/.skywebssh/bin/aliyun-dns.py" --profile sopc-club upsert-a "$DNS_RR" "$VPS_IP"
fi

JOB_ID="website-${VERSION}-$(date -u +%Y%m%d-%H%M%S)"
REMOTE_STAGE="/tmp/appops-site-${JOB_ID}"
DEPLOYMENT="${SITE_ROOT}/deployments/${JOB_ID}"

ssh "$HOST" "rm -rf $(printf '%q' "$REMOTE_STAGE") && mkdir -p $(printf '%q' "$REMOTE_STAGE")"
rsync -az --delete --copy-dest="${SITE_ROOT}/current" "${SITE_DIR}/" "${HOST}:${REMOTE_STAGE}/"

ssh "$HOST" "set -euo pipefail; \
  mkdir -p $(printf '%q' "${SITE_ROOT}/deployments"); \
  rm -rf $(printf '%q' "$DEPLOYMENT"); \
  mv $(printf '%q' "$REMOTE_STAGE") $(printf '%q' "$DEPLOYMENT"); \
  ln -sfn $(printf '%q' "deployments/${JOB_ID}") $(printf '%q' "${SITE_ROOT}/current.next"); \
  mv -Tf $(printf '%q' "${SITE_ROOT}/current.next") $(printf '%q' "${SITE_ROOT}/current")"

echo "published https://${DOMAIN}/ from ${WEBSITE_DIR}"
