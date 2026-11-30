import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const checker = path.join(appDir, 'scripts/check-human-smoke-results.mjs');
const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'stype-human-smoke-finalize-contracts-'));
const hash = '51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee';

try {
  const completePath = path.join(tempDir, 'complete.md');
  fs.writeFileSync(completePath, completeResults({ topStatus: 'PENDING' }), 'utf8');
  let result = runFinalize(completePath);
  assertOk('complete PENDING results finalize', result);
  let text = fs.readFileSync(completePath, 'utf8');
  if (!text.includes('**状态:** PASS')) throw new Error('top status should become PASS');
  if (!text.includes('**结论:** 真人输入验收通过；Phase 23 可进入最终关闭审查。')) {
    throw new Error('conclusion should become final pass wording');
  }
  result = runChecker(completePath);
  assertOk('finalized results require-pass', result);

  const incompletePath = path.join(tempDir, 'incomplete.md');
  fs.writeFileSync(incompletePath, completeResults({ topStatus: 'PENDING', blankEvidence: true }), 'utf8');
  result = runFinalize(incompletePath);
  assertFailIncludes('incomplete results cannot finalize', result, 'candidate results did not pass --require-pass');
  text = fs.readFileSync(incompletePath, 'utf8');
  if (!text.includes('**状态:** PENDING')) throw new Error('failed finalize should leave top status PENDING');

  console.log('finalize human smoke results contracts ok');
} finally {
  fs.rmSync(tempDir, { recursive: true, force: true });
}

function runFinalize(resultsPath) {
  return spawnSync(process.execPath, ['scripts/finalize-human-smoke-results.mjs', `--results=${resultsPath}`], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function runChecker(resultsPath) {
  return spawnSync(process.execPath, [checker, `--results=${resultsPath}`, '--require-pass'], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function assertOk(name, result) {
  if (result.status !== 0) {
    console.error(result.stdout);
    console.error(result.stderr);
    throw new Error(`${name} should pass`);
  }
}

function assertFailIncludes(name, result, token) {
  if (result.status === 0) throw new Error(`${name} should fail`);
  const output = `${result.stdout}\n${result.stderr}`;
  if (!output.includes(token)) {
    console.error(output);
    throw new Error(`${name} should include ${token}`);
  }
}

function completeResults(options = {}) {
  const topStatus = options.topStatus ?? 'PASS';
  const blankEvidence = options.blankEvidence === true;
  return `# Stype 可复用输入层真人 Smoke 结果记录

**日期:** 2026-06-06
**状态:** ${topStatus}
**适用版本:** \`/Applications/Stype.app\` 与本地 bundle hash \`${hash}\`
**Runbook:** \`docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md\`
**结论:** 尚未完成真人输入验收；不得把 Phase 23 标记为真人 smoke 通过。

## 1. 测试前置检查

| 项目 | 结果 |
|---|---|
| readiness gate | PASS |
| Stype hash | ${hash} |
| 测试日期 | 2026-06-06 |
| 测试目标 App | TextEdit |
| 麦克风权限 | Granted |
| 辅助功能权限 | Granted |

## 2. Case 结果表

| Case | 名称 | Status | Failure Level | Evidence | Notes |
|---|---|---|---|---|---|
${caseRow('A', '普通听写基线', blankEvidence)}
${caseRow('B', '粘贴上次结果', blankEvidence)}
${caseRow('C', 'History 重新插入', blankEvidence)}
${caseRow('D', 'History 重写并插入', blankEvidence, 'History 原记录未破坏，旧文本仍可重新插入。')}
${caseRow('E', '独立翻译听写', blankEvidence)}
${caseRow('F', 'Snippets 页面手动插入', blankEvidence)}
${caseRow('G', '听写后 Snippets 检测关闭', blankEvidence)}
${caseRow('H', '听写后 Snippets 检测确认路径', blankEvidence)}
${caseRow('I', '风格记忆边界', blankEvidence)}

## 3. 通过标准
`;
}

function caseRow(letter, name, blankEvidence, notes = 'TextEdit 可观察结果符合期望。') {
  const evidence = blankEvidence ? '' : `TextEdit 插入/反馈符合 Case ${letter} 期望`;
  return `| ${letter} | ${name} | PASS | - | ${evidence} | ${notes} |`;
}
