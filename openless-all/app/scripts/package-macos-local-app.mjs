import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import process from 'node:process';

const appRoot = resolve(fileURLToPath(new URL('..', import.meta.url)));
const tauriRoot = join(appRoot, 'src-tauri');
const releaseRoot = join(tauriRoot, 'target', 'release');
const binaryPath = join(releaseRoot, 'openless');
// 与 tauri build 产出的 DMG / updater (.app.tar.gz) 保持相同可执行文件名，消除双包差异。
const bundleExecutableName = 'openless';
const iconPath = join(tauriRoot, 'icons', 'icon.icns');
const entitlementsPath = join(tauriRoot, 'Entitlements.plist');
const appPath = join(releaseRoot, 'local-bundle', 'macos', 'Stype.app');
const legacyAppPath = join(releaseRoot, 'local-bundle', 'macos', 'OpenLess.app');
const contentsPath = join(appPath, 'Contents');
const macosPath = join(contentsPath, 'MacOS');
const resourcesPath = join(contentsPath, 'Resources');
const plistPath = join(contentsPath, 'Info.plist');
const packageJson = JSON.parse(readFileSync(join(appRoot, 'package.json'), 'utf8'));

if (process.platform !== 'darwin') {
  throw new Error('package-macos-local-app only supports macOS');
}
if (!existsSync(binaryPath)) {
  throw new Error(`release binary not found: ${binaryPath}`);
}
if (!existsSync(iconPath)) {
  throw new Error(`icon not found: ${iconPath}`);
}

rmSync(appPath, { recursive: true, force: true });
rmSync(legacyAppPath, { recursive: true, force: true });
mkdirSync(macosPath, { recursive: true });
mkdirSync(resourcesPath, { recursive: true });

copyFileSync(binaryPath, join(macosPath, bundleExecutableName));
copyFileSync(iconPath, join(resourcesPath, 'icon.icns'));

// 本地 TTS 模型(MeloTTS zh_en,~196MB)整目录进 Resources;缺失则跳过并告警
// (朗读会自动降级系统音色,不阻塞打包)。
const ttsSrc = join(tauriRoot, 'resources', 'tts');
if (existsSync(join(ttsSrc, 'melo-zh-en', 'model.onnx'))) {
  cpSync(ttsSrc, join(resourcesPath, 'tts'), { recursive: true });
  console.log('bundled local TTS model (melo-zh-en)');
} else {
  console.warn('WARN: resources/tts/melo-zh-en missing — 长文朗读将走系统音色');
}

const plist = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>Stype</string>
  <key>CFBundleExecutable</key>
  <string>${bundleExecutableName}</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.openless.app</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Stype</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${packageJson.version}</string>
  <key>CFBundleVersion</key>
  <string>${packageJson.version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>Stype 需要发送按键事件，把识别结果粘贴到当前光标位置。</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>Stype 需要屏幕录制权限来截取屏幕并进行标注。</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>Stype 需要麦克风权限来听写你的语音。</string>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
  <key>NSAccessibilityUsageDescription</key>
  <string>Stype 需要辅助功能权限来监听全局快捷键并把识别结果粘贴到当前光标位置。</string>
</dict>
</plist>
`;
writeFileSync(plistPath, plist);

execFileSync('chmod', ['+x', join(macosPath, bundleExecutableName)]);
// 签名身份解析:环境变量优先;否则自动探测本机稳定证书(Developer ID > Apple
// Development);都没有才落回 ad-hoc。稳定身份 = designated requirement 不随
// 构建变化 → TCC 授权与钥匙串「始终允许」跨重装持久,不再反复弹窗。
function resolveSigningIdentity() {
  if (process.env.APPLE_SIGNING_IDENTITY) return process.env.APPLE_SIGNING_IDENTITY;
  try {
    const out = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' });
    for (const prefix of ['Developer ID Application:', 'Apple Development:']) {
      const line = out.split('\n').find(l => l.includes(prefix));
      const m = line?.match(/"([^"]+)"/);
      if (m) return m[1];
    }
  } catch {
    // security 不可用:走 ad-hoc
  }
  return '-';
}
const signingIdentity = resolveSigningIdentity();
console.log(`signing identity: ${signingIdentity}`);
const signArgs = ['--force', '--deep'];
if (signingIdentity !== '-') {
  signArgs.push('--options', 'runtime');
  if (existsSync(entitlementsPath)) {
    signArgs.push('--entitlements', entitlementsPath);
  }
}
signArgs.push('--sign', signingIdentity, appPath);

execFileSync('/usr/bin/codesign', signArgs, {
  stdio: 'inherit',
});
execFileSync('/usr/bin/xattr', ['-cr', appPath], { stdio: 'ignore' });
execFileSync('/usr/bin/codesign', ['--verify', '--deep', '--strict', '--verbose=2', appPath], {
  stdio: 'inherit',
});

console.log(appPath);
