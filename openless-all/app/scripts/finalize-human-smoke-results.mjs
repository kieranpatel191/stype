import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const args = process.argv.slice(2);
const dryRun = args.includes('--dry-run');
const resultsPath = path.resolve(
  repoRoot,
  valueFor('--results=') ??
    'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md',
);

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

function fail(message, output = '') {
  if (output) console.error(output.trim());
  console.error(`finalize human smoke results failed: ${message}`);
  process.exit(1);
}

if (!fs.existsSync(resultsPath)) {
  fail(`results file missing: ${resultsPath}`);
}

const before = fs.readFileSync(resultsPath, 'utf8');
if (!before.includes('**状态:**')) fail('top status missing');

const candidate = before
  .replace(/\*\*状态:\*\*\s*[A-Z_]+/, '**状态:** PASS')
  .replace(/\*\*结论:\*\*.*/, '**结论:** 真人输入验收通过；Phase 23 可进入最终关闭审查。');

const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'stype-human-smoke-finalize-'));
const candidatePath = path.join(tempDir, 'results-candidate.md');
fs.writeFileSync(candidatePath, candidate, 'utf8');

const result = spawnSync(
  process.execPath,
  ['scripts/check-human-smoke-results.mjs', `--results=${candidatePath}`, '--require-pass'],
  {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  },
);

const checkerOutput = `${result.stdout ?? ''}${result.stderr ?? ''}`;
fs.rmSync(tempDir, { recursive: true, force: true });

if (result.status !== 0) {
  fail('candidate results did not pass --require-pass; fill preflight, Case A-I, Evidence, and required Notes first', checkerOutput);
}

if (before === candidate) {
  console.log('human smoke results already finalized');
} else if (dryRun) {
  console.log(candidate);
} else {
  fs.writeFileSync(resultsPath, candidate, 'utf8');
  console.log(`updated=${resultsPath}`);
}

console.log('finalizeHumanSmokeResults=true');
console.log('topStatus=PASS');
console.log('requirePassVerified=true');
