#!/usr/bin/env node
/**
 * 生成并密码学自检 Tauri v2 应用内自动更新清单：
 * 1. 计算更新包 SHA-256 摘要；
 * 2. 使用 tauri.conf.json 中硬编码的 Ed25519 公钥（RFC 8410 SPKI + minisign Ed/ED）
 *    在打包机本地强制校验证书签名，密钥错配或包体损坏立即阻断发布；
 * 3. 同时输出：
 *    - `bundle/updater/latest.json` 与 `bundle/updater/updater-latest.json`（供 https://stype.sopc.club/updater/latest.json 静态托管）
 *    - `bundle/latest-<target>-<arch>-public.json`（兼容旧版客户端端点）
 */
import crypto from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const target = process.env.OPENLESS_UPDATE_TARGET;
const arch = process.env.OPENLESS_UPDATE_ARCH;
const repo = process.env.OPENLESS_UPDATE_REPO || 'appergb/openless';
const mirrorBaseUrl = process.env.OPENLESS_UPDATE_MIRROR_BASE_URL || 'https://fastgit.cc/https://github.com';
const lanBaseUrl = process.env.OPENLESS_UPDATE_LAN_BASE_URL || '';
const publicBaseUrl = process.env.OPENLESS_UPDATE_PUBLIC_BASE_URL || '';

const rawChannel = (process.env.OPENLESS_RELEASE_CHANNEL || 'stable').toLowerCase();
if (rawChannel !== 'stable' && rawChannel !== 'beta') {
  throw new Error(`Invalid OPENLESS_RELEASE_CHANNEL: "${rawChannel}" (expected "stable" or "beta")`);
}
const channelSuffix = rawChannel === 'beta' ? '-beta' : '';
const releaseTag = process.env.OPENLESS_RELEASE_TAG || '';
if (rawChannel === 'beta' && !releaseTag) {
  throw new Error('OPENLESS_RELEASE_TAG is required when OPENLESS_RELEASE_CHANNEL=beta');
}

if (!target || !arch) {
  throw new Error('OPENLESS_UPDATE_TARGET and OPENLESS_UPDATE_ARCH are required');
}

const packageJson = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
const tauriConf = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
const bundleDir = fileURLToPath(new URL('../src-tauri/target/release/bundle/', import.meta.url));

const DEFAULT_RELEASE_NOTES =
  '1. 全栈识别与语境判断闭环：打通宿主领域词表、活跃工程符号雷达与光标上下文 52 词声学偏置，升级中英音译与口语数字自纠真值锁协同，并支持上屏后 8 秒光标原位改字自动沉淀至个人词库。\n' +
  '2. 署名级零丢字与极速定稿：新增听写 1.4s 首包 / 2.2s 定稿硬看门狗、流式中间稿无损兜底、停录按 Esc 保稿直出与火山 WS 活跃窗口无感保活。\n' +
  '3. 超轻常驻与隐私保护：182MB 本地朗读按需懒加载（常驻内存直降 73% 至 ~120MB），密码管理器隐私气隙默认开启。';

function resolveReleaseNotes() {
  if (process.env.OPENLESS_RELEASE_NOTES && process.env.OPENLESS_RELEASE_NOTES.trim()) {
    return process.env.OPENLESS_RELEASE_NOTES.trim();
  }
  if (process.env.OPENLESS_RELEASE_NOTES_FILE && existsSync(process.env.OPENLESS_RELEASE_NOTES_FILE)) {
    const content = readFileSync(process.env.OPENLESS_RELEASE_NOTES_FILE, 'utf8').trim();
    if (content) return content;
  }
  return DEFAULT_RELEASE_NOTES;
}

const candidatesByTarget = {
  darwin: [
    `macos/Stype_${arch}.app.tar.gz`,
    'macos/Stype.app.tar.gz',
    `macos/OpenLess_${arch}.app.tar.gz`,
    'macos/OpenLess.app.tar.gz',
  ],
  windows: ['nsis/Stype_*_x64-setup.exe', 'nsis/OpenLess_*_x64-setup.exe', 'nsis/OpenLess*_x64-setup.exe'],
  linux: ['appimage/Stype_*.AppImage', 'appimage/OpenLess_*.AppImage', 'appimage/OpenLess*.AppImage'],
};

function findFirst(patterns) {
  for (const pattern of patterns) {
    if (!pattern.includes('*')) {
      const path = join(bundleDir, pattern);
      if (existsSync(path)) return path;
      continue;
    }
    const [dir, namePattern] = pattern.split('/');
    const dirPath = join(bundleDir, dir);
    if (!existsSync(dirPath)) continue;
    const prefix = namePattern.split('*')[0];
    const suffix = namePattern.split('*').at(-1);
    const match = readdirSync(dirPath)
      .filter(name => name.startsWith(prefix) && name.endsWith(suffix))
      .sort()[0];
    if (match) return join(dirPath, match);
  }
}

function decodeMinisignBox(rawOrBase64, label) {
  const trimmed = rawOrBase64.trim();
  const text = trimmed.startsWith('untrusted comment:')
    ? trimmed
    : Buffer.from(trimmed, 'base64').toString('utf8').trim();
  const lines = text.split(/\r?\n/);
  if (lines.length < 2 || !lines[0].startsWith('untrusted comment:')) {
    throw new Error(`Invalid minisign ${label} format`);
  }
  return Buffer.from(lines[1].trim(), 'base64');
}

function verifyEd25519Minisign(artifactBytes, signatureText, pubkeyB64) {
  const pubRaw = decodeMinisignBox(pubkeyB64, 'public key');
  if (pubRaw.length !== 42 || pubRaw.subarray(0, 2).toString('ascii') !== 'Ed') {
    throw new Error(`Unexpected minisign public key header (len=${pubRaw.length})`);
  }
  const pubKeyId = pubRaw.subarray(2, 10);
  const rawEd25519Pub32 = pubRaw.subarray(10, 42);

  const sigRaw = decodeMinisignBox(signatureText, 'signature');
  if (sigRaw.length !== 74) {
    throw new Error(`Unexpected minisign signature length: ${sigRaw.length}`);
  }
  const sigAlg = sigRaw.subarray(0, 2).toString('ascii');
  const sigKeyId = sigRaw.subarray(2, 10);
  const rawSig64 = sigRaw.subarray(10, 74);

  if (!pubKeyId.equals(sigKeyId)) {
    throw new Error(
      `Updater key ID mismatch: signature=${sigKeyId.toString('hex')} vs tauri.conf.json=${pubKeyId.toString('hex')}`,
    );
  }

  let payloadToVerify;
  if (sigAlg === 'ED') {
    payloadToVerify = crypto.createHash('blake2b512').update(artifactBytes).digest();
  } else if (sigAlg === 'Ed') {
    payloadToVerify = artifactBytes;
  } else {
    throw new Error(`Unsupported minisign signature algorithm tag: ${sigAlg}`);
  }

  // RFC 8410 Ed25519 SubjectPublicKeyInfo ASN.1 prefix + 32-byte public key
  const spkiDer = Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), rawEd25519Pub32]);
  const publicKey = crypto.createPublicKey({ key: spkiDer, format: 'der', type: 'spki' });
  const ok = crypto.verify(null, payloadToVerify, publicKey, rawSig64);
  if (!ok) {
    throw new Error('Cryptographic Ed25519 signature verification FAILED against tauri.conf.json pubkey!');
  }
  return pubKeyId.toString('hex').toUpperCase();
}

const artifact = findFirst(candidatesByTarget[target] || []);
if (!artifact) {
  throw new Error(`No updater artifact found for ${target} in ${bundleDir}`);
}

const signaturePath = `${artifact}.sig`;
if (!existsSync(signaturePath)) {
  throw new Error(`Missing updater signature: ${signaturePath}`);
}

const artifactBytes = readFileSync(artifact);
const sha256 = crypto.createHash('sha256').update(artifactBytes).digest('hex');
const rawSigFileText = readFileSync(signaturePath, 'utf8').trim();
// tauri-plugin-updater 客户端要求清单中的 signature 字段为 Base64 编码的 minisign 文本
const signature = rawSigFileText.startsWith('untrusted comment:')
  ? Buffer.from(rawSigFileText, 'utf8').toString('base64')
  : rawSigFileText;
const configuredPubkey = tauriConf?.plugins?.updater?.pubkey;
if (!configuredPubkey) {
  throw new Error('Missing plugins.updater.pubkey in src-tauri/tauri.conf.json');
}
const verifiedKeyId = verifyEd25519Minisign(artifactBytes, signature, configuredPubkey);

const assetName = basename(artifact);
const version = packageJson.version;
const notes = resolveReleaseNotes();
const pubDate = new Date().toISOString();
const platformKey = `${target}-${arch}`;
const manifestName = `latest-${target}-${arch}${channelSuffix}.json`;
const mirrorManifestName = `latest-${target}-${arch}${channelSuffix}-mirror.json`;

const downloadPath = rawChannel === 'beta'
  ? `releases/download/${releaseTag}/${assetName}`
  : `releases/latest/download/${assetName}`;
const githubAssetUrl = `https://github.com/${repo}/${downloadPath}`;
const mirrorAssetUrl = `${mirrorBaseUrl.replace(/\/$/, '')}/${repo}/${downloadPath}`;

function normalizeBaseUrl(value, name) {
  if (!value) return '';
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new Error(`${name} must be a valid http(s) URL: ${value}`);
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new Error(`${name} must use http or https: ${value}`);
  }
  return value.replace(/\/+$/, '');
}

function writeJsonFile(fullPath, body) {
  writeFileSync(fullPath, `${JSON.stringify(body, null, 2)}\n`);
}

const baseDynamicManifest = {
  version,
  notes,
  pub_date: pubDate,
  url: githubAssetUrl,
  signature,
  sha256,
};

const privateTargets = [
  ['lan', normalizeBaseUrl(lanBaseUrl, 'OPENLESS_UPDATE_LAN_BASE_URL')],
  ['public', normalizeBaseUrl(publicBaseUrl, 'OPENLESS_UPDATE_PUBLIC_BASE_URL')],
].filter(([, baseUrl]) => baseUrl);

if (privateTargets.length > 0) {
  for (const [lane, baseUrl] of privateTargets) {
    const immutableAssetUrl = lane === 'public'
      ? `${baseUrl}/${version}/${assetName}`
      : `${baseUrl}/${assetName}`;
    const manualDownloadUrl =
      target === 'darwin'
        ? `${baseUrl}/${version}/Stype_${version}_${arch}.dmg`
        : `${baseUrl}/${version}/${assetName}`;

    // 1. 兼容旧版单平台端点清单
    const privateManifestName = `latest-${target}-${arch}${channelSuffix}-${lane}.json`;
    writeJsonFile(join(bundleDir, privateManifestName), {
      ...baseDynamicManifest,
      url: `${baseUrl}/${assetName}`,
      manual_download_url: manualDownloadUrl,
    });
    console.log(
      `[updater-manifest] Wrote ${privateManifestName} (keyId=${verifiedKeyId}, sha256=${sha256.slice(0, 12)}…)`,
    );

    // 2. 生成标准静态托管多平台清单 updater/latest.json（对应 https://<slug>.sopc.club/updater/latest.json）
    if (lane === 'public') {
      const updaterDir = join(bundleDir, 'updater');
      mkdirSync(updaterDir, { recursive: true });
      const unifiedPath = join(updaterDir, `latest${channelSuffix}.json`);
      let existingPlatforms = {};
      if (existsSync(unifiedPath)) {
        try {
          const prev = JSON.parse(readFileSync(unifiedPath, 'utf8'));
          if (prev?.version === version && prev?.platforms && typeof prev.platforms === 'object') {
            existingPlatforms = prev.platforms;
          }
        } catch {
          existingPlatforms = {};
        }
      }
      const unifiedManifest = {
        version,
        notes,
        pub_date: pubDate,
        sha256,
        manual_download_url: manualDownloadUrl,
        platforms: {
          ...existingPlatforms,
          [platformKey]: {
            url: immutableAssetUrl,
            signature,
            sha256,
            size: artifactBytes.length,
            manual_download_url: manualDownloadUrl,
          },
        },
      };
      writeJsonFile(unifiedPath, unifiedManifest);
      // 同步输出独立命名的 updater-latest.json 供 appops 归档与原子提升，彻底避免与站点根 latest.json 同名冲突
      writeJsonFile(join(updaterDir, `updater-latest${channelSuffix}.json`), unifiedManifest);
      console.log(
        `[updater-manifest] Wrote updater/latest${channelSuffix}.json & updater-latest${channelSuffix}.json for ${platformKey}`,
      );
    }
  }
} else {
  writeJsonFile(join(bundleDir, manifestName), baseDynamicManifest);
  writeJsonFile(join(bundleDir, mirrorManifestName), {
    ...baseDynamicManifest,
    url: mirrorAssetUrl,
  });
  console.log(
    `[updater-manifest] Wrote ${manifestName} and ${mirrorManifestName} (keyId=${verifiedKeyId}, sha256=${sha256.slice(0, 12)}…)`,
  );
}
