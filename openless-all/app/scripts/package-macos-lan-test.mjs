import {
  existsSync,
  lstatSync,
  mkdirSync,
  cpSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import process from 'node:process';
import { homedir } from 'node:os';

const appRoot = resolve(fileURLToPath(new URL('..', import.meta.url)));
const tauriRoot = join(appRoot, 'src-tauri');
const releaseRoot = join(tauriRoot, 'target', 'release');
const lanRoot = join(releaseRoot, 'lan');
const appPath = join(releaseRoot, 'local-bundle', 'macos', 'Stype.app');
const packageJson = JSON.parse(readFileSync(join(appRoot, 'package.json'), 'utf8'));
const version = packageJson.version;
const arch = process.env.STYPE_DIST_ARCH || (process.arch === 'arm64' ? 'aarch64' : process.arch);
const distName = `Stype-${version}-${arch}-lan-test`;
const distDir = join(lanRoot, distName);
const latestLink = join(lanRoot, 'latest');
const zipName = `${distName}.app.zip`;
const zipPath = join(distDir, zipName);
const installerZipPath = join(lanRoot, `${distName}.zip`);
const targetMachine = arch === 'aarch64' ? 'arm64' : arch === 'x86_64' ? 'x86_64' : '';
const openLessDataDir = join(homedir(), 'Library', 'Application Support', 'OpenLess');
const profileDir = join(distDir, 'test-profile');
const keychainService = 'com.openless.app';
const includeSecrets = process.env.STYPE_LAN_INCLUDE_SECRETS === '1';
const seedPassphrase = process.env.STYPE_LAN_SEED_PASSPHRASE ?? '';

if (process.platform !== 'darwin') {
  throw new Error('package-macos-lan-test only supports macOS');
}

execFileSync(process.execPath, [join(appRoot, 'scripts', 'package-macos-local-app.mjs')], {
  stdio: 'inherit',
});

if (!existsSync(appPath)) {
  throw new Error(`Stype.app not found: ${appPath}`);
}

rmSync(distDir, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });

execFileSync('/usr/bin/ditto', ['-c', '-k', '--sequesterRsrc', '--keepParent', appPath, zipPath], {
  stdio: 'inherit',
});

const sha256 = execFileSync('/usr/bin/shasum', ['-a', '256', zipPath], {
  encoding: 'utf8',
}).trim();
const digest = sha256.split(/\s+/)[0];
writeFileSync(join(distDir, 'SHA256SUMS.txt'), `${digest}  ${zipName}\n`);

writeFileSync(
  join(distDir, 'install-stype.command'),
  `#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")"

ZIP_NAME="${zipName}"
BUNDLE_ID="com.openless.app"
INSTALL_PATH="/Applications/Stype.app"
TARGET_MACHINE="${targetMachine}"
WORK_DIR="$(mktemp -d "\${TMPDIR:-/tmp}/stype-lan-install.XXXXXX")"

cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

echo "Stype 测试版安装器"
echo "安装包: $ZIP_NAME"

if [ ! -f "$ZIP_NAME" ]; then
  echo "没有找到 $ZIP_NAME。请把 install-stype.command 和 $ZIP_NAME 放在同一个文件夹。"
  exit 1
fi

MACHINE="$(uname -m)"
if [ -n "$TARGET_MACHINE" ] && [ "$MACHINE" != "$TARGET_MACHINE" ]; then
  echo "这份安装包适用于 $TARGET_MACHINE，但当前电脑是 $MACHINE。"
  echo "请在对应架构的 Mac 上重新生成测试包。"
  exit 1
fi

osascript -e 'tell application id "com.openless.app" to quit' >/dev/null 2>&1 || true
sleep 1

/usr/bin/ditto -x -k "$ZIP_NAME" "$WORK_DIR"
if [ ! -d "$WORK_DIR/Stype.app" ]; then
  echo "安装包里没有 Stype.app，安装停止。"
  exit 1
fi

/usr/bin/xattr -cr "$WORK_DIR/Stype.app" >/dev/null 2>&1 || true
/usr/bin/codesign --verify --deep --strict --verbose=2 "$WORK_DIR/Stype.app"

rm -rf "$INSTALL_PATH"
cp -R "$WORK_DIR/Stype.app" "$INSTALL_PATH"
/usr/bin/xattr -cr "$INSTALL_PATH" >/dev/null 2>&1 || true
/usr/bin/codesign --verify --deep --strict --verbose=2 "$INSTALL_PATH"

# 本地测试版默认是 ad-hoc 签名。每次替换后重绑 TCC，避免“设置里已勾选但应用仍 Denied”。
tccutil reset Accessibility "$BUNDLE_ID" >/dev/null 2>&1 || true
tccutil reset Microphone "$BUNDLE_ID" >/dev/null 2>&1 || true

open -R "$INSTALL_PATH"
open -a "$INSTALL_PATH"
open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"

echo ""
echo "安装完成。下一步："
echo "1. 在系统设置 -> 隐私与安全性 -> 辅助功能里，打开 Stype。"
echo "2. 如果列表里没有 Stype，把 Finder 中显示的 Stype.app 拖进辅助功能列表。"
echo "3. 授权后完全退出 Stype，再重新打开一次。"
echo ""

if [ -t 0 ]; then
  read -r -p "按回车关闭窗口..."
fi
`,
);
execFileSync('/bin/chmod', ['+x', join(distDir, 'install-stype.command')]);

writeLanTestProfile(profileDir);

writeFileSync(
  join(distDir, 'README.zh-CN.md'),
  `# Stype 局域网测试版安装包

这个文件夹用于在同一局域网内把当前 Stype 测试版装到另一台 Mac 上。

## 最简单安装方式

1. 在测试电脑上打开这个共享地址，下载整个文件夹，或至少下载：
   - \`${zipName}\`
   - \`install-stype.command\`
2. 确认两个文件在同一个文件夹。
3. 双击 \`install-stype.command\`。
4. 安装后按提示打开“系统设置 -> 隐私与安全性 -> 辅助功能”，给 Stype 授权。
5. 授权后完全退出 Stype，再重新打开一次。

## 终端安装方式

\`\`\`bash
cd 下载到的文件夹
sh install-stype.command
\`\`\`

## 签名说明

- 安装完成后，Stype 是测试电脑本机的普通 App；不依赖构建电脑继续运行，也不依赖局域网服务。
- 语音识别/润色仍需要在测试电脑的 Stype 设置里配置 Provider Key，或使用可用的本地/Raw 模式。
- 当前默认测试包使用 ad-hoc 签名，可以在局域网测试，但每台电脑都需要单独授权麦克风和辅助功能。
- ad-hoc 包通过浏览器下载后可能带 quarantine 属性，安装脚本会自动清理。
- 如果要复用正式签名，不是“复用旧签名文件”，而是用同一个 Developer ID Application 证书重新签当前构建：

\`\`\`bash
APPLE_SIGNING_IDENTITY="Developer ID Application: 你的团队名 (TEAMID)" npm run package:macos-lan
\`\`\`

正式对外分发仍建议走 Developer ID 签名 + Apple notarization；局域网小范围测试可以先用这个安装包。

## 校验

\`\`\`bash
shasum -a 256 ${zipName}
cat SHA256SUMS.txt
codesign --verify --deep --strict --verbose=2 /Applications/Stype.app
\`\`\`
`,
);

rmSync(installerZipPath, { force: true });
execFileSync('/usr/bin/ditto', ['-c', '-k', '--sequesterRsrc', '--keepParent', distDir, installerZipPath], {
  stdio: 'inherit',
});

rmSync(latestLink, { recursive: true, force: true });
symlinkSync(distDir, latestLink);
if (!lstatSync(latestLink).isSymbolicLink()) {
  throw new Error(`latest link was not created: ${latestLink}`);
}

console.log(`LAN package ready: ${distDir}`);
console.log(`Standalone installer archive: ${installerZipPath}`);
console.log(`Serve it with: python3 -m http.server 8765 --bind 0.0.0.0 --directory "${latestLink}"`);

function writeLanTestProfile(targetDir) {
  rmSync(targetDir, { recursive: true, force: true });
  mkdirSync(join(targetDir, 'files'), { recursive: true });

  const syncFiles = [
    'preferences.json',
    'style-packs.json',
    'history.json',
    'dictionary.json',
    'correction-rules.json',
    'vocab-presets.json',
  ];
  const copied = [];
  for (const fileName of syncFiles) {
    const source = join(openLessDataDir, fileName);
    if (!existsSync(source)) continue;
    cpSync(source, join(targetDir, 'files', fileName), { preserveTimestamps: true });
    copied.push(fileName);
  }

  if (includeSecrets) {
    writeEncryptedKeychainSeed(targetDir);
  }

  writeFileSync(
    join(targetDir, 'install-stype-test-profile.command'),
    `#!/bin/bash
set -euo pipefail

PROFILE_DIR="$(cd "$(dirname "$0")" && pwd)"
FILES_DIR="$PROFILE_DIR/files"
APP_DATA_DIR="$HOME/Library/Application Support/OpenLess"
SERVICE="${keychainService}"
BACKUP_DIR="$APP_DATA_DIR.backup-$(date +%Y%m%d-%H%M%S)-lan-test-profile"
WORK_DIR="$(mktemp -d "\${TMPDIR:-/tmp}/stype-profile-import.XXXXXX")"

cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

osascript -e 'tell application id "com.openless.app" to quit' >/dev/null 2>&1 || true
sleep 1

mkdir -p "$APP_DATA_DIR"
mkdir -p "$BACKUP_DIR"

for name in preferences.json style-packs.json history.json dictionary.json correction-rules.json vocab-presets.json; do
  if [ ! -f "$FILES_DIR/$name" ]; then
    continue
  fi
  if [ -e "$APP_DATA_DIR/$name" ]; then
    cp -p "$APP_DATA_DIR/$name" "$BACKUP_DIR/$name"
  fi
  cp -p "$FILES_DIR/$name" "$APP_DATA_DIR/$name"
  echo "已同步 $name"
done

if [ -f "$PROFILE_DIR/keychain-entries.tsv.enc" ]; then
  if ! command -v openssl >/dev/null 2>&1; then
    echo "当前系统找不到 openssl，无法导入加密 Keychain 种子。"
    exit 1
  fi
  read -r -s -p "输入 Stype LAN Keychain 种子口令: " STYPE_LAN_SEED_PASSPHRASE
  echo ""
  export STYPE_LAN_SEED_PASSPHRASE
  openssl enc -d -aes-256-cbc -pbkdf2 -in "$PROFILE_DIR/keychain-entries.tsv.enc" -out "$WORK_DIR/keychain-entries.tsv" -pass env:STYPE_LAN_SEED_PASSPHRASE
  unset STYPE_LAN_SEED_PASSPHRASE

  TRUST_ARGS=()
  if [ -d "/Applications/Stype.app" ]; then
    TRUST_ARGS=(-T "/Applications/Stype.app")
  fi

  while IFS="$(printf '\\t')" read -r account64 password64; do
    if [ -z "$account64" ] || [ -z "$password64" ]; then
      continue
    fi
    account="$(printf '%s' "$account64" | /usr/bin/base64 -D)"
    password="$(printf '%s' "$password64" | /usr/bin/base64 -D)"
    /usr/bin/security add-generic-password -U -s "$SERVICE" -a "$account" -w "$password" "\${TRUST_ARGS[@]}" >/dev/null
    echo "已导入 Keychain: $account"
  done < "$WORK_DIR/keychain-entries.tsv"
else
  echo "本资料包不包含 Keychain 种子；请在 Stype 设置里手动配置 Provider Key。"
fi

open -a "/Applications/Stype.app" >/dev/null 2>&1 || true

echo ""
echo "测试资料同步完成。备份目录：$BACKUP_DIR"
echo "下一步：打开 Stype Doctor，确认 LLM/ASR、麦克风和辅助功能状态。"
echo ""

if [ -t 0 ]; then
  read -r -p "按回车关闭窗口..."
fi
`,
  );
  execFileSync('/bin/chmod', ['+x', join(targetDir, 'install-stype-test-profile.command')]);

  writeFileSync(
    join(targetDir, 'README.zh-CN.md'),
    `# Stype LAN 测试资料包

这个目录用于把构建电脑上的 Stype 测试状态同步到局域网测试电脑。

## 已包含

${copied.length ? copied.map(file => `- \`${file}\``).join('\n') : '- 未找到可同步的本地配置文件'}
${includeSecrets ? '- `keychain-entries.tsv.enc`：加密后的 Provider Keychain 种子' : '- 不包含 Provider Key；测试电脑需要手动配置，或重新生成带加密 Keychain 种子的 LAN 包'}

## 使用顺序

1. 先运行上一层目录的 \`install-stype.command\` 安装 App。
2. 再运行本目录的 \`install-stype-test-profile.command\` 同步测试资料。
3. 打开 Stype Doctor，确认麦克风、辅助功能、ASR、LLM 状态。

## 重新生成带 Key 的测试包

在构建电脑上设置口令后重新打包：

\`\`\`bash
STYPE_LAN_INCLUDE_SECRETS=1 \\
STYPE_LAN_SEED_PASSPHRASE='只通过私下渠道告诉测试者的强口令' \\
npm run package:macos-lan
\`\`\`

Keychain 种子只适合小范围内测。公开分发时不要带 Key，让每台电脑在设置页自行配置 Provider。
`,
  );

  writeFileSync(
    join(targetDir, 'MANIFEST.txt'),
    [
      `generated_at=${new Date().toISOString()}`,
      `app_version=${version}`,
      `source_data_dir=${openLessDataDir}`,
      `files=${copied.join(',')}`,
      `includes_keychain_seed=${includeSecrets ? 'true' : 'false'}`,
      '',
    ].join('\n'),
  );
}

function writeEncryptedKeychainSeed(targetDir) {
  if (!seedPassphrase) {
    throw new Error('STYPE_LAN_INCLUDE_SECRETS=1 requires STYPE_LAN_SEED_PASSPHRASE');
  }
  const entries = readKeychainSeedEntries();
  if (entries.length === 0) {
    throw new Error(`No ${keychainService} credentials.v1 keychain entries were found`);
  }
  const plainPath = join(targetDir, 'keychain-entries.tsv');
  const encryptedPath = join(targetDir, 'keychain-entries.tsv.enc');
  writeFileSync(
    plainPath,
    entries
      .map(({ account, password }) => {
        const account64 = Buffer.from(account, 'utf8').toString('base64');
        const password64 = Buffer.from(password, 'utf8').toString('base64');
        return `${account64}\t${password64}`;
      })
      .join('\n') + '\n',
  );
  execFileSync('/usr/bin/openssl', ['enc', '-aes-256-cbc', '-pbkdf2', '-salt', '-in', plainPath, '-out', encryptedPath, '-pass', 'env:STYPE_LAN_SEED_PASSPHRASE'], {
    env: { ...process.env, STYPE_LAN_SEED_PASSPHRASE: seedPassphrase },
    stdio: 'inherit',
  });
  rmSync(plainPath, { force: true });
}

function readKeychainSeedEntries() {
  const manifest = findKeychainPassword('credentials.v1');
  if (!manifest) return [];
  const parsed = JSON.parse(manifest);
  if (parsed.openless_credentials_storage !== 'chunked' || parsed.version !== 1) {
    throw new Error('Unsupported OpenLess credentials.v1 manifest');
  }
  const entries = [{ account: 'credentials.v1', password: manifest }];
  for (let i = 0; i < parsed.chunks; i += 1) {
    const account = parsed.generation
      ? `credentials.v1.chunk.${parsed.generation}.${i}`
      : `credentials.v1.chunk.${i}`;
    const password = findKeychainPassword(account);
    if (password == null) {
      throw new Error(`Missing keychain chunk: ${account}`);
    }
    entries.push({ account, password });
  }
  return entries;
}

function findKeychainPassword(account) {
  try {
    return execFileSync('/usr/bin/security', ['find-generic-password', '-s', keychainService, '-a', account, '-w'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    }).replace(/\n$/, '');
  } catch {
    return null;
  }
}
