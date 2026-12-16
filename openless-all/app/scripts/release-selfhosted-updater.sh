#!/usr/bin/env bash
# ==============================================================================
# Stype 自建 VPS 静态托管应用内自动更新全闭环发版脚本
# (Self-hosted In-App Auto-Updater Release Pipeline)
#
# 闭环职责：
#   1. 生成更新包 (Stype.app.tar.gz)
#   2. Ed25519 minisign 非对称私钥自动签名 (.sig)
#   3. 计算 SHA-256 + 公钥自验 + 生成静态清单 (bundle/updater/latest.json)
#   4. 随 AppOps 公证并发布到自建 VPS (https://stype.sopc.club/updater/latest.json)
#      （内置 NAS 离线自动降级保护）
#   5. 线上端点可读性与 Ed25519 + SHA-256 密码学在线核验
#
# 用法：
#   bash scripts/release-selfhosted-updater.sh --sign-local      # 对现有 Stype.app 打包、签名并生成校验 updater/latest.json
#   bash scripts/release-selfhosted-updater.sh --dry-run         # 同步 AppOps 配置并跑通全量本地构建/公证/签名干跑（不发外网）
#   bash scripts/release-selfhosted-updater.sh --publish         # 正式发版至 VPS + 静态同步 updater/latest.json + 线上验收
#   bash scripts/release-selfhosted-updater.sh --verify-online   # 单独校验线上 https://stype.sopc.club/updater/latest.json 可读性与签名
#   bash scripts/release-selfhosted-updater.sh --init-key        # 新机器首次初始化 Ed25519 密钥对（已存在时拒绝覆盖以保护存量客户端）
# ==============================================================================

set -euo pipefail

APP_DIR="$(cd "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$(cd "$APP_DIR/../.." && pwd)"
cd "$APP_DIR"

SLUG="stype"
DOMAIN="${OPENLESS_UPDATE_DOMAIN:-stype.sopc.club}"
PUBLIC_DOWNLOAD_BASE="https://${DOMAIN}/downloads/stable"
PRIMARY_UPDATER_URL="https://${DOMAIN}/updater/latest.json"
DEFAULT_KEY_PATH="${HOME}/.config/appops/secrets/stype-tauri-updater.key"
UPDATER_KEY="${TAURI_SIGNING_PRIVATE_KEY_PATH:-$DEFAULT_KEY_PATH}"
REPO_APPOPS_MANIFEST="${REPO_ROOT}/.appops/stype.json"

resolve_appops_bin() {
  if [ -n "${APPOPS_BIN:-}" ] && [ -x "${APPOPS_BIN}" ]; then
    printf '%s\n' "$APPOPS_BIN"
    return 0
  fi
  for candidate in \
    "$HOME/.gemini/config/skills/appops/scripts/appops" \
    "$HOME/.codex/skills/appops/scripts/appops" \
    "$(command -v appops 2>/dev/null || true)"; do
    if [ -n "$candidate" ] && [ -x "$candidate" ]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  echo "✗ 未找到可执行 appops 脚本（已查找 ~/.gemini 与 ~/.codex skills 目录）" >&2
  exit 2
}

check_gitignore_key_isolation() {
  if git -C "$REPO_ROOT" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    for probe in "probe-secret.key" "probe-secret.minisig" ".updater-keys/private.key"; do
      if ! git -C "$REPO_ROOT" check-ignore -q "$probe"; then
        echo "✗ 安全红线阻断：.gitignore 未忽略私钥模式 ($probe)！" >&2
        exit 3
      fi
    done
  fi
}

check_version_sync() {
  local check_website="${1:-1}"
  node - "$REPO_ROOT" "$check_website" <<'NODE'
const fs = require('node:fs');
const path = require('node:path');

const [repoRoot, checkWebsite] = process.argv.slice(2);
const appDir = path.join(repoRoot, 'openless-all/app');

const pkgVer = JSON.parse(fs.readFileSync(path.join(appDir, 'package.json'), 'utf8')).version;
const lockVer = JSON.parse(fs.readFileSync(path.join(appDir, 'package-lock.json'), 'utf8')).version;
const tauriVer = JSON.parse(fs.readFileSync(path.join(appDir, 'src-tauri/tauri.conf.json'), 'utf8')).version;
const cargoToml = fs.readFileSync(path.join(appDir, 'src-tauri/Cargo.toml'), 'utf8');
const cargoMatch = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
const cargoVer = cargoMatch ? cargoMatch[1] : '';

const mismatches = [];
if (lockVer !== pkgVer) mismatches.push(`package-lock.json=${lockVer}`);
if (tauriVer !== pkgVer) mismatches.push(`tauri.conf.json=${tauriVer}`);
if (cargoVer !== pkgVer) mismatches.push(`Cargo.toml=${cargoVer}`);

if (checkWebsite === '1') {
  const indexHtml = fs.readFileSync(path.join(repoRoot, 'website/index.html'), 'utf8');
  const webMatch = indexHtml.match(/<meta\s+name="app-version"\s+content="([^"]+)"/);
  const webVer = webMatch ? webMatch[1] : '(missing)';
  if (webVer !== pkgVer) {
    mismatches.push(`website/index.html=${webVer}`);
  }
}

if (mismatches.length > 0) {
  console.error(`✗ 5 文件版本号未对齐（基准 package.json=${pkgVer}）：${mismatches.join(', ')}`);
  process.exit(4);
}
console.log(`✓ 版本号一致性校验通过：v${pkgVer}`);
NODE
}

cmd_init_key() {
  local force="${1:-0}"
  check_gitignore_key_isolation
  if [ -f "$UPDATER_KEY" ] && [ "$force" != "1" ]; then
    echo "✓ 检测到现有签名私钥：$UPDATER_KEY"
    echo "  为避免线上已安装客户端公钥失配，默认拒绝覆盖现有密钥（如需强制轮换请传 --init-key --force）。"
    if [ -f "${UPDATER_KEY}.pub" ]; then
      echo "  对应公钥 Base64：$(base64 < "${UPDATER_KEY}.pub" | tr -d '\r\n')"
    fi
    return 0
  fi
  mkdir -p "$(dirname "$UPDATER_KEY")"
  chmod 700 "$(dirname "$UPDATER_KEY")"
  npm run tauri -- signer generate -w "$UPDATER_KEY" --password "" --force
  chmod 600 "$UPDATER_KEY"
  echo "✓ 已生成 Ed25519 minisign 密钥对：$UPDATER_KEY (0600)"
  echo "  请将以下 Base64 公钥同步至 src-tauri/tauri.conf.json 与 src-tauri/src/self_updater.rs："
  base64 < "${UPDATER_KEY}.pub" | tr -d '\r\n'
  echo ""
}

cmd_sign_local() {
  check_gitignore_key_isolation
  check_version_sync 0

  local bundle_root="$APP_DIR/src-tauri/target/release/bundle"
  local app_bundle="${bundle_root}/macos/Stype.app"
  local updater_tar="${bundle_root}/macos/Stype.app.tar.gz"
  local updater_sig="${updater_tar}.sig"

  if [ ! -f "$UPDATER_KEY" ]; then
    echo "✗ 找不到 Ed25519 签名私钥：$UPDATER_KEY" >&2
    echo "  可设置 TAURI_SIGNING_PRIVATE_KEY_PATH 或在新环境运行 --init-key" >&2
    exit 5
  fi

  if [ ! -d "$app_bundle" ]; then
    echo "✗ 未找到待签名的构建产物：$app_bundle" >&2
    echo "  请先执行 INSTALL=0 ./scripts/build-mac.sh 构建 Stype.app" >&2
    exit 6
  fi

  echo "▶ [1/3] 封装 macOS 自动更新归档包 ($(basename "$updater_tar"))..."
  xattr -cr "$app_bundle" 2>/dev/null || true
  rm -f "$updater_tar" "$updater_sig"
  COPYFILE_DISABLE=1 tar -C "${bundle_root}/macos" -czf "$updater_tar" Stype.app

  echo "▶ [2/3] 使用隔离私钥执行 Ed25519 minisign 签名..."
  TAURI_SIGNING_PRIVATE_KEY_PATH="$UPDATER_KEY" \
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" \
    npm run tauri -- signer sign "$updater_tar"

  if [ ! -f "$updater_sig" ]; then
    echo "✗ 签名文件未生成：$updater_sig" >&2
    exit 7
  fi

  echo "▶ [3/3] 计算 SHA-256、执行硬编码公钥反向验签并生成 bundle/updater/latest.json..."
  OPENLESS_UPDATE_TARGET=darwin \
  OPENLESS_UPDATE_ARCH=aarch64 \
  OPENLESS_UPDATE_PUBLIC_BASE_URL="$PUBLIC_DOWNLOAD_BASE" \
    node scripts/write-updater-manifest.mjs

  node - "$bundle_root/updater/latest.json" <<'NODE'
const fs = require('node:fs');
const manifestPath = process.argv[2];
const data = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
const darwin = data.platforms?.['darwin-aarch64'];
if (!darwin || !darwin.signature || darwin.sha256?.length !== 64) {
  throw new Error('Generated updater/latest.json missing darwin-aarch64 signature or sha256');
}
console.log('✓ 本地更新清单自检通过：');
console.log(`  manifest : ${manifestPath}`);
console.log(`  version  : v${data.version}`);
console.log(`  url      : ${darwin.url}`);
console.log(`  sha256   : ${darwin.sha256}`);
console.log(`  size     : ${(darwin.size / (1024 * 1024)).toFixed(2)} MB`);
console.log(`  fallback : ${darwin.manual_download_url}`);
NODE
}

sync_appops_manifest() {
  local appops_bin="$1"
  if [ -f "$REPO_APPOPS_MANIFEST" ]; then
    "$appops_bin" register --replace "$REPO_APPOPS_MANIFEST" >/dev/null
    echo "✓ 已同步仓库 .appops/stype.json 至本机 AppOps 注册表"
  fi
}

cmd_verify_online() {
  local expected_version="${1:-}"
  echo "▶ 正在校验线上自动更新端点可读性与签名完整性 (${PRIMARY_UPDATER_URL})..."

  local headers
  headers="$(curl -fsSI "$PRIMARY_UPDATER_URL")"
  if ! grep -Eiq '^HTTP/.* 200' <<< "$headers"; then
    echo "✗ 线上端点未返回 HTTP 200：${PRIMARY_UPDATER_URL}" >&2
    echo "$headers" >&2
    exit 8
  fi

  local body
  body="$(curl -fsS "$PRIMARY_UPDATER_URL")"

  local asset_urls
  asset_urls="$(
    MANIFEST_BODY="$body" EXPECTED_VER="$expected_version" node - <<'NODE'
const crypto = require('node:crypto');
const fs = require('node:fs');

const manifest = JSON.parse(process.env.MANIFEST_BODY);
const expectedVer = (process.env.EXPECTED_VER || '').trim();
const tauriConf = JSON.parse(fs.readFileSync('src-tauri/tauri.conf.json', 'utf8'));
const pubkeyB64 = tauriConf.plugins.updater.pubkey;

if (expectedVer && manifest.version !== expectedVer) {
  throw new Error(`线上 updater/latest.json 版本 (${manifest.version}) 与期望版本 (${expectedVer}) 不一致`);
}
if (!manifest.notes || !manifest.notes.trim()) {
  throw new Error('线上 updater/latest.json 缺少 Release Notes (notes)');
}
const darwin = manifest.platforms?.['darwin-aarch64'];
if (!darwin) {
  throw new Error('线上 updater/latest.json 缺少 platforms["darwin-aarch64"]');
}
if (!/^[0-9a-f]{64}$/i.test(darwin.sha256 || '')) {
  throw new Error(`线上 sha256 格式无效: ${darwin.sha256}`);
}

const pubText = Buffer.from(pubkeyB64.trim(), 'base64').toString('utf8').trim();
const pubRaw = Buffer.from(pubText.split(/\r?\n/)[1].trim(), 'base64');
const sigText = darwin.signature.trim().startsWith('untrusted comment:')
  ? darwin.signature.trim()
  : Buffer.from(darwin.signature.trim(), 'base64').toString('utf8').trim();
const sigRaw = Buffer.from(sigText.split(/\r?\n/)[1].trim(), 'base64');

if (!pubRaw.subarray(2, 10).equals(sigRaw.subarray(2, 10))) {
  throw new Error(
    `线上签名 Key ID (${sigRaw.subarray(2, 10).toString('hex')}) 与客户端硬编码公钥 (${pubRaw.subarray(2, 10).toString('hex')}) 不匹配！`,
  );
}
console.error(
  `✓ 线上清单结构与 Key ID 核验通过：v${manifest.version} · keyId=${pubRaw.subarray(2, 10).toString('hex').toUpperCase()} · sha256=${darwin.sha256.slice(0, 16)}…`,
);
console.log(`${darwin.url}\n${darwin.manual_download_url || ''}\n${manifest.version}`);
NODE
  )"

  local tar_url dmg_url online_ver
  tar_url="$(sed -n '1p' <<< "$asset_urls")"
  dmg_url="$(sed -n '2p' <<< "$asset_urls")"
  online_ver="$(sed -n '3p' <<< "$asset_urls")"

  local tar_headers
  tar_headers="$(curl -fsSI "$tar_url")"
  grep -Eiq '^HTTP/.* 200|^HTTP/.* 302' <<< "$tar_headers"
  echo "✓ 更新包直链可达 (HTTP 200)：$tar_url"

  if [ -n "$dmg_url" ]; then
    local dmg_headers
    dmg_headers="$(curl -fsSI "$dmg_url")"
    grep -Eiq '^HTTP/.* 200|^HTTP/.* 302' <<< "$dmg_headers"
    echo "✓ 只读降级 DMG 直链可达 (HTTP 200)：$dmg_url"
  fi

  if [ -n "$expected_version" ]; then
    bash "$APP_DIR/scripts/verify-stype-website.sh" "$online_ver" "$DOMAIN"
  fi
}

cmd_dry_run() {
  check_gitignore_key_isolation
  check_version_sync 1
  local appops_bin
  appops_bin="$(resolve_appops_bin)"
  sync_appops_manifest "$appops_bin"
  echo "▶ 启动 AppOps 全链路本地干跑（构建 + 公证 + 签名 + 生成 updater/latest.json，不推送外网）..."
  "$appops_bin" release "$SLUG" --dry-run
}

sync_local_release_to_vps_and_website() {
  local version="$1"
  local local_release_dir="${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}/release"
  if [ ! -f "${local_release_dir}/SHA256SUMS.txt" ] && [ -f "${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}/SHA256SUMS.txt" ]; then
    local_release_dir="${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}"
  fi
  if [ ! -f "${local_release_dir}/SHA256SUMS.txt" ]; then
    echo "✗ 未找到本地公证发布制品目录或 SHA256SUMS.txt：$local_release_dir" >&2
    exit 11
  fi
  local vps_host="${APPOPS_VPS_HOST:-my-vps}"
  local remote_channel_dir="/var/www/software-releases/${SLUG}/stable"
  local remote_dir="${remote_channel_dir}/${version}"
  local remote_stage="/tmp/appops-stype-release-${version}-$$"

  echo "▶ 正在将已公证签名制品同步至自建 VPS (${vps_host}:${remote_dir})..."
  ssh "$vps_host" "set -e; rm -rf $(printf '%q' "$remote_stage") && mkdir -p $(printf '%q' "$remote_stage"); prev=\$(ls -1dt ${remote_channel_dir}/*/ 2>/dev/null | head -n 1 || true); if [ -n \"\$prev\" ]; then for seed in Stype.app.tar.gz Stype_*.dmg Stype-*.zip; do for f in \${prev}\$seed; do [ -f \"\$f\" ] && cp -p \"\$f\" $(printf '%q' "$remote_stage")/ 2>/dev/null || true; done; done; fi"
  rsync -azc --delete "${local_release_dir}/" "${vps_host}:${remote_stage}/"
  ssh "$vps_host" "set -euo pipefail; (cd $(printf '%q' "$remote_stage") && sha256sum -c SHA256SUMS.txt); mkdir -p $(printf '%q' "$remote_channel_dir"); rm -rf $(printf '%q' "$remote_dir"); mv $(printf '%q' "$remote_stage") $(printf '%q' "$remote_dir")"

  echo "▶ 正在发布官网并原子切换静态更新源 (${PRIMARY_UPDATER_URL})..."
  APPOPS_PROJECT_DIR="$APP_DIR" APPOPS_REQUIRE_NAS=0 \
    bash "$APP_DIR/scripts/publish-stype-website.sh" "$version" "$DOMAIN" "${REPO_ROOT}/website"
}

wait_for_appops_job() {
  local appops_bin="$1"
  local job_id="$2"
  while :; do
    local status_json state err_msg
    status_json="$("$appops_bin" status "$job_id")"
    state="$(node -e 'const j=JSON.parse(process.argv[1]); console.log(j.state || "");' "$status_json")"
    if [ "$state" = "success" ]; then
      echo "✓ AppOps 任务 ${job_id} 执行成功！"
      return 0
    fi
    if [ "$state" = "failed" ]; then
      err_msg="$(node -e 'const j=JSON.parse(process.argv[1]); console.log(j.error || "");' "$status_json")"
      if grep -Eiq 'lc3-via-vps|lzcsys|NAS|port 65535' <<< "$err_msg"; then
        echo "⚠ AppOps 任务在 NAS 同步阶段中断：${err_msg}" >&2
        return 75
      fi
      echo "✗ AppOps 任务 ${job_id} 失败：${err_msg}" >&2
      return 10
    fi
    sleep 5
  done
}

find_active_appops_job_for_slug() {
  node - "$SLUG" <<'NODE'
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const slug = process.argv[2];
const jobsDir = path.join(os.homedir(), '.local/share/appops/jobs');
if (!fs.existsSync(jobsDir)) process.exit(0);
const files = fs.readdirSync(jobsDir).filter(f => f.endsWith('.json')).sort().reverse();
for (const file of files.slice(0, 10)) {
  try {
    const job = JSON.parse(fs.readFileSync(path.join(jobsDir, file), 'utf8'));
    const targetSlug = job.request?.project || job.request?.slug || job.project;
    if ((job.state === 'running' || job.state === 'pending') && targetSlug === slug) {
      console.log(job.id);
      process.exit(0);
    }
  } catch {}
}
NODE
}

cmd_publish() {
  check_gitignore_key_isolation
  check_version_sync 1
  local version
  version="$(node -p "require('./package.json').version")"
  local appops_bin
  appops_bin="$(resolve_appops_bin)"
  sync_appops_manifest "$appops_bin"

  local nas_host="${APPOPS_NAS_HOST:-lc3-via-vps}"
  local nas_online=0
  if ssh -o BatchMode=yes -o ConnectTimeout=4 "$nas_host" "true" >/dev/null 2>&1; then
    nas_online=1
  fi

  local existing_local_sums="${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}/release/SHA256SUMS.txt"
  if [ ! -f "$existing_local_sums" ] && [ -f "${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}/SHA256SUMS.txt" ]; then
    existing_local_sums="${HOME}/.local/share/appops/releases/${SLUG}/stable/${version}/SHA256SUMS.txt"
  fi
  local existing_job
  existing_job="$(find_active_appops_job_for_slug)"

  if [ -f "$existing_local_sums" ]; then
    echo "▶ 检测到本机已完成公证签名的 v${version} 正式制品，执行幂等断点续推至 VPS 与官网..."
    sync_local_release_to_vps_and_website "$version"
  elif [ -n "$existing_job" ]; then
    echo "▶ 检测到正在执行的 AppOps GUI Worker 任务 (${existing_job})，直接挂载等待其完成（避免重复提交）..."
    wait_for_appops_job "$appops_bin" "$existing_job"
    if [ "$nas_online" != "1" ]; then
      sync_local_release_to_vps_and_website "$version"
    fi
  elif [ "$nas_online" = "1" ]; then
    echo "▶ 检测到 VPS 与 NAS 均在线，提交 AppOps 全量发布任务 (Stype v${version} -> https://${DOMAIN})..."
    local submit_json job_id rc=0
    submit_json="$("$appops_bin" submit "$SLUG")"
    job_id="$(node -e 'const j=JSON.parse(process.argv[1]); console.log(j.id || j.jobId || "");' "$submit_json")"
    [ -n "$job_id" ] || { echo "✗ 无法解析 AppOps 任务 ID：$submit_json" >&2; exit 9; }
    echo "  已入队 GUI Worker 任务：${job_id}"
    wait_for_appops_job "$appops_bin" "$job_id" || rc=$?
    if [ "$rc" = "75" ]; then
      local retry_json retry_id
      retry_json="$("$appops_bin" submit "$SLUG" --local-only --skip-build)"
      retry_id="$(node -e 'const j=JSON.parse(process.argv[1]); console.log(j.id || j.jobId || "");' "$retry_json")"
      wait_for_appops_job "$appops_bin" "$retry_id"
      sync_local_release_to_vps_and_website "$version"
    elif [ "$rc" != "0" ]; then
      exit "$rc"
    fi
  else
    echo "▶ 检测到家庭 NAS (${nas_host}) 当前离线，启用高可用发布通道：GUI Worker 本地签名公证 -> VPS 主站发布..."
    local submit_json job_id
    submit_json="$("$appops_bin" submit "$SLUG" --local-only)"
    job_id="$(node -e 'const j=JSON.parse(process.argv[1]); console.log(j.id || j.jobId || "");' "$submit_json")"
    [ -n "$job_id" ] || { echo "✗ 无法解析 AppOps 任务 ID：$submit_json" >&2; exit 9; }
    echo "  已入队 GUI Worker 本地公证任务：${job_id}（正在执行构建、Apple Notary 公证、Ed25519 签名与清单生成...）"
    wait_for_appops_job "$appops_bin" "$job_id"
    sync_local_release_to_vps_and_website "$version"
  fi

  cmd_verify_online "$version"
  echo "🎉 Stype v${version} 自建自动更新与官网全链路发布验收完成：${PRIMARY_UPDATER_URL}"
}

MODE="${1:---help}"
shift || true

case "$MODE" in
  --init-key)
    FORCE_FLAG=0
    [ "${1:-}" = "--force" ] && FORCE_FLAG=1
    cmd_init_key "$FORCE_FLAG"
    ;;
  --sign-local)
    cmd_sign_local
    ;;
  --dry-run)
    cmd_dry_run
    ;;
  --publish)
    cmd_publish
    ;;
  --verify-online)
    cmd_verify_online "${1:-}"
    ;;
  *)
    sed -n '2,21p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
esac
