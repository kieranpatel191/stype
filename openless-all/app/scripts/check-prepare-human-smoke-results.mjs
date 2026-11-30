import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const preparer = path.join(appDir, 'scripts/prepare-human-smoke-results.mjs');
const tmp = await mkdtemp(path.join(tmpdir(), 'openless-prepare-human-smoke-'));
const hash = '51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee';

try {
  const resultsPath = path.join(tmp, 'results.md');
  await writeFile(resultsPath, pendingResults(), 'utf8');

  const prepared = runPrepare([
    `--results=${resultsPath}`,
    '--target-app=TextEdit',
    '--mic=Granted',
    '--accessibility=Granted',
    '--date=2026-06-06',
  ]);
  assert(prepared.status === 0, `prepare should pass:\n${prepared.stderr}\n${prepared.stdout}`);

  const text = fs.readFileSync(resultsPath, 'utf8');
  assert(text.includes('| readiness gate | PASS |'), 'readiness should be PASS');
  assert(text.includes(`| Stype hash | ${hash} |`), 'hash should be filled from readiness output');
  assert(text.includes('| 测试日期 | 2026-06-06 |'), 'test date should be filled');
  assert(text.includes('| 测试目标 App | TextEdit |'), 'target app should be filled');
  assert(text.includes('| 麦克风权限 | Granted |'), 'mic permission should be filled');
  assert(text.includes('| 辅助功能权限 | Granted |'), 'accessibility permission should be filled');
  for (const letter of 'ABCDEFGHI') {
    assert(new RegExp(`\\| ${letter} \\| .* \\| PENDING \\| - \\|\\s*\\|\\s*\\|`).test(text), `case ${letter} should remain pending`);
  }
  assert(text.includes('**状态:** PENDING'), 'top status should remain PENDING');

  const missingTarget = runPrepare([
    `--results=${resultsPath}`,
    '--mic=Granted',
    '--accessibility=Granted',
  ]);
  assert(missingTarget.status !== 0, 'missing target app should fail');
  assert(
    `${missingTarget.stderr}\n${missingTarget.stdout}`.includes('target-app is required'),
    'missing target app should explain the required argument',
  );

  const unsafeTarget = runPrepare([
    `--results=${resultsPath}`,
    '--target-app=TextEdit|Notes',
    '--mic=Granted',
    '--accessibility=Granted',
  ]);
  assert(unsafeTarget.status !== 0, 'unsafe target app should fail');
  assert(
    `${unsafeTarget.stderr}\n${unsafeTarget.stdout}`.includes('target-app cannot contain "|" or newlines'),
    'unsafe target app should explain Markdown table safety',
  );

  const missingPreflightPath = path.join(tmp, 'missing-preflight.md');
  await writeFile(missingPreflightPath, pendingResults().replace('| 麦克风权限 |  |\n', ''), 'utf8');
  const missingPreflight = runPrepare([
    `--results=${missingPreflightPath}`,
    '--target-app=TextEdit',
    '--mic=Granted',
    '--accessibility=Granted',
    '--date=2026-06-06',
  ]);
  assert(missingPreflight.status !== 0, 'missing preflight row should fail');
  assert(
    `${missingPreflight.stderr}\n${missingPreflight.stdout}`.includes('preflight rows missing: 麦克风权限'),
    'missing preflight row should be named',
  );

  console.log('prepare human smoke results contracts ok');
} finally {
  await rm(tmp, { recursive: true, force: true });
}

function runPrepare(args) {
  return spawnSync(process.execPath, [preparer, ...args], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function pendingResults() {
  return `# Stype 可复用输入层真人 Smoke 结果记录

**日期:** 2026-06-06
**状态:** PENDING
**适用版本:** \`/Applications/Stype.app\` 与本地 bundle hash \`${hash}\`
**Runbook:** \`docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md\`
**结论:** 尚未完成真人输入验收。

## 1. 测试前置检查

| 项目 | 结果 |
|---|---|
| readiness gate | PENDING |
| Stype hash | ${hash} |
| 测试日期 |  |
| 测试目标 App |  |
| 麦克风权限 |  |
| 辅助功能权限 |  |

## 2. Case 结果表

| Case | 名称 | Status | Failure Level | Evidence | Notes |
|---|---|---|---|---|---|
| A | 普通听写基线 | PENDING | - |  |  |
| B | 粘贴上次结果 | PENDING | - |  |  |
| C | History 重新插入 | PENDING | - |  |  |
| D | History 重写并插入 | PENDING | - |  |  |
| E | 独立翻译听写 | PENDING | - |  |  |
| F | Snippets 页面手动插入 | PENDING | - |  |  |
| G | 听写后 Snippets 检测关闭 | PENDING | - |  |  |
| H | 听写后 Snippets 检测确认路径 | PENDING | - |  |  |
| I | 风格记忆边界 | PENDING | - |  |  |

## 3. 通过标准
`;
}
