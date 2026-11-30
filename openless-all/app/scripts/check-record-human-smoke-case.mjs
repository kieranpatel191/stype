import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const sourceResults = path.join(
  repoRoot,
  'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md',
);
const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'stype-human-smoke-case-'));
const resultsPath = path.join(tempDir, 'results.md');
fs.copyFileSync(sourceResults, resultsPath);

function run(args) {
  return spawnSync(process.execPath, ['scripts/record-human-smoke-case.mjs', `--results=${resultsPath}`, ...args], {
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

let result = run(['--case=A', '--status=PASS', '--evidence=TextEdit inserted final text; no copy fallback']);
assertOk('PASS case with evidence', result);
let text = fs.readFileSync(resultsPath, 'utf8');
if (!text.includes('| A | 普通听写基线 | PASS | - | TextEdit inserted final text; no copy fallback |  |')) {
  throw new Error('case A row should be updated with PASS evidence');
}
if (!text.includes('**状态:** PENDING')) throw new Error('top status should remain PENDING');

result = run(['--case=B', '--status=PASS']);
assertFailIncludes('PASS without evidence', result, 'evidence is required');

result = run(['--case=C', '--status=FAIL', '--evidence=TextEdit did not insert']);
assertFailIncludes('FAIL without failure level', result, 'failure-level is required');

result = run([
  '--case=C',
  '--status=PASS',
  '--failure-level=P2',
  '--evidence=TextEdit inserted final text',
]);
assertFailIncludes('PASS with failure level', result, 'failure-level is only valid when status is FAIL');

result = run([
  '--case=D',
  '--status=ENV',
  '--evidence=Provider unavailable during repolish',
  '--notes=Provider outage only',
]);
assertFailIncludes('Case D ENV without History safety note', result, 'Case D ENV notes must mention History/original record safety');

result = run([
  '--case=D',
  '--status=ENV',
  '--evidence=Provider unavailable during repolish',
  '--notes=History 原记录未破坏，旧文本仍可重新插入',
]);
assertOk('Case D ENV with History safety note', result);
text = fs.readFileSync(resultsPath, 'utf8');
if (!text.includes('| D | History 重写并插入 | ENV | - | Provider unavailable during repolish | History 原记录未破坏，旧文本仍可重新插入 |')) {
  throw new Error('case D row should be updated with ENV safety note');
}

console.log('record human smoke case contracts ok');
