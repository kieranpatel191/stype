import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const checker = path.join(appDir, 'scripts/check-human-smoke-results.mjs');
const tmp = await mkdtemp(path.join(tmpdir(), 'openless-human-smoke-results-'));

const hash = '51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee';

try {
  await expectPass('complete results with Case D ENV safety note', completeResults({
    caseDStatus: 'ENV',
    caseDNotes: 'LLM provider 临时失败；History 原记录未破坏，旧文本仍可重新插入。',
  }));

  await expectFail(
    'PASS statuses without evidence',
    completeResults({ blankEvidence: true }),
    'case A needs evidence before --require-pass',
  );

  await expectFail(
    'Case D ENV without History safety note',
    completeResults({
      caseDStatus: 'ENV',
      caseDNotes: 'LLM provider 临时失败。',
    }),
    'case D is ENV but notes do not mention History/original record safety',
  );

  await expectFail(
    'PASS status with P2 failure level',
    completeResults().replace(
      '| A | 普通听写基线 | PASS | - |',
      '| A | 普通听写基线 | PASS | P2 |',
    ),
    'case A is PASS but failure level must be -',
  );

  await expectPassIncludes(
    'incomplete pending results show next pending action',
    pendingResults(),
    [
      'nextPendingCase=A',
      'nextPendingName=普通听写基线',
      'TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底',
      'nextExpectedObservation=目标 App 出现听写结果；History 新增记录；Result Card 不把复制兜底误说成已真实插入',
    ],
  );

  await expectPassIncludes(
    'pending results after Case A show Case B action',
    pendingResultsAfterCaseA(),
    [
      'nextPendingCase=B',
      'nextPendingName=粘贴上次结果',
      'TextEdit 下一行插入上一条 final text；未启动录音',
      'nextExpectedObservation=目标 App 复用上一条 final text；录音状态没有启动；必要时只复制兜底并提示',
    ],
  );

  console.log('human smoke results contracts ok');
} finally {
  await rm(tmp, { recursive: true, force: true });
}

async function expectPass(name, markdown) {
  const result = await runFixture(name, markdown);
  if (result.status !== 0) {
    throw new Error(`${name} expected PASS but failed:\n${result.stderr}\n${result.stdout}`);
  }
}

async function expectFail(name, markdown, expectedError) {
  const result = await runFixture(name, markdown);
  if (result.status === 0) {
    throw new Error(`${name} expected FAIL but passed:\n${result.stdout}`);
  }
  const output = `${result.stderr}\n${result.stdout}`;
  if (!output.includes(expectedError)) {
    throw new Error(`${name} did not include expected error "${expectedError}":\n${output}`);
  }
}

async function expectPassIncludes(name, markdown, expectedTokens) {
  const result = await runFixture(name, markdown, []);
  if (result.status !== 0) {
    throw new Error(`${name} expected PASS but failed:\n${result.stderr}\n${result.stdout}`);
  }
  const output = `${result.stdout}\n${result.stderr}`;
  for (const token of expectedTokens) {
    if (!output.includes(token)) {
      throw new Error(`${name} did not include expected token "${token}":\n${output}`);
    }
  }
}

async function runFixture(name, markdown, extraArgs = ['--require-pass']) {
  const filePath = path.join(tmp, `${slug(name)}.md`);
  await writeFile(filePath, markdown, 'utf8');
  return spawnSync(process.execPath, [checker, `--results=${filePath}`, ...extraArgs], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function completeResults(options = {}) {
  const blankEvidence = options.blankEvidence === true;
  const caseDStatus = options.caseDStatus ?? 'PASS';
  const caseDNotes = options.caseDNotes ?? '重写并插入成功。';
  return `# Stype 可复用输入层真人 Smoke 结果记录

**日期:** 2026-06-06
**状态:** PASS
**适用版本:** \`/Applications/Stype.app\` 与本地 bundle hash \`${hash}\`
**Runbook:** \`docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md\`
**结论:** 真人输入验收通过。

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
${caseRow('A', '普通听写基线', 'PASS', blankEvidence)}
${caseRow('B', '粘贴上次结果', 'PASS', blankEvidence)}
${caseRow('C', 'History 重新插入', 'PASS', blankEvidence)}
${caseRow('D', 'History 重写并插入', caseDStatus, blankEvidence, caseDNotes)}
${caseRow('E', '独立翻译听写', 'PASS', blankEvidence)}
${caseRow('F', 'Snippets 页面手动插入', 'PASS', blankEvidence)}
${caseRow('G', '听写后 Snippets 检测关闭', 'PASS', blankEvidence)}
${caseRow('H', '听写后 Snippets 检测确认路径', 'PASS', blankEvidence)}
${caseRow('I', '风格记忆边界', 'PASS', blankEvidence)}

## 3. 通过标准
`;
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
| readiness gate | PASS |
| Stype hash | ${hash} |
| 测试日期 | 2026-06-06 |
| 测试目标 App | TextEdit |
| 麦克风权限 | Granted |
| 辅助功能权限 | Granted |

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

function pendingResultsAfterCaseA() {
  return pendingResults().replace(
    '| A | 普通听写基线 | PENDING | - |  |  |',
    '| A | 普通听写基线 | PASS | - | TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底 |  |',
  );
}

function caseRow(letter, name, status, blankEvidence, notes = 'TextEdit 可观察结果符合期望。') {
  const evidence = blankEvidence ? '' : `TextEdit 插入/反馈符合 Case ${letter} 期望`;
  const level = status === 'FAIL' ? 'P1' : '-';
  return `| ${letter} | ${name} | ${status} | ${level} | ${evidence} | ${notes} |`;
}

function slug(value) {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
}
