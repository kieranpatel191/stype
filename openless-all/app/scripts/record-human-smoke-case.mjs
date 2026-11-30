import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const args = process.argv.slice(2);
const resultsPath = path.resolve(
  repoRoot,
  valueFor('--results=') ??
    'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md',
);
const dryRun = args.includes('--dry-run');
const caseLetter = requiredValue('--case=').toUpperCase();
const status = requiredValue('--status=').toUpperCase();
const failureLevel = valueFor('--failure-level=')?.toUpperCase() ?? (status === 'FAIL' ? '' : '-');
const evidence = valueFor('--evidence=') ?? '';
const notes = valueFor('--notes=') ?? '';

const allowedCases = new Set('ABCDEFGHI'.split(''));
const allowedStatuses = new Set(['PASS', 'FAIL', 'ENV', 'PENDING']);
const allowedFailureLevels = new Set(['-', 'P0', 'P1', 'P2', 'NON_BLOCKING']);

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

function requiredValue(prefix) {
  const value = valueFor(prefix)?.trim() ?? '';
  if (!value) {
    fail(`${prefix.slice(2, -1)} is required`);
  }
  return value;
}

function fail(message) {
  console.error(`record human smoke case failed: ${message}`);
  console.error(
    'example: npm run record:human-smoke-case -- --case=A --status=PASS --evidence="TextEdit inserted final text; no copy fallback"',
  );
  process.exit(1);
}

function isBlank(value) {
  const normalized = String(value ?? '').trim();
  return normalized === '' || normalized === '-' || /^(PENDING|N\/A|待填|未填)$/i.test(normalized);
}

function assertTableSafe(label, value) {
  if (String(value).includes('|') || String(value).includes('\n')) {
    fail(`${label} cannot contain "|" or newlines because it is written into a Markdown table`);
  }
}

if (!allowedCases.has(caseLetter)) fail('case must be one of A-I');
if (!allowedStatuses.has(status)) fail('status must be PASS, FAIL, ENV, or PENDING');
if (status === 'FAIL' && failureLevel === '-') fail('failure-level is required when status is FAIL');
if (status === 'FAIL' && !failureLevel) fail('failure-level is required when status is FAIL');
if (!allowedFailureLevels.has(failureLevel)) fail('failure-level must be -, P0, P1, P2, or NON_BLOCKING');
if (status !== 'FAIL' && failureLevel !== '-') {
  fail('failure-level is only valid when status is FAIL');
}
if (status !== 'PENDING' && isBlank(evidence)) fail('evidence is required when status is not PENDING');
if ((status === 'ENV' || status === 'FAIL') && isBlank(notes)) {
  fail('notes are required when status is ENV or FAIL');
}
if (caseLetter === 'D' && status === 'ENV' && !/History|历史|原记录|旧文本|未破坏|不破坏/.test(notes)) {
  fail('Case D ENV notes must mention History/original record safety');
}

assertTableSafe('evidence', evidence);
assertTableSafe('notes', notes);

if (!fs.existsSync(resultsPath)) {
  fail(`results file missing: ${resultsPath}`);
}

const before = fs.readFileSync(resultsPath, 'utf8');
const after = updateCaseRow(before);

if (before === after) {
  console.log('human smoke case already up to date');
} else if (dryRun) {
  console.log(after);
} else {
  fs.writeFileSync(resultsPath, after, 'utf8');
  runStructureCheck();
  console.log(`updated=${resultsPath}`);
}

console.log(`case=${caseLetter}`);
console.log(`status=${status}`);
console.log(`failureLevel=${failureLevel}`);
console.log(`evidence=${evidence || '-'}`);
console.log(`notes=${notes || '-'}`);
console.log('topStatusUnchanged=true');

function updateCaseRow(markdown) {
  let found = false;
  const updated = markdown
    .split('\n')
    .map(line => {
      if (!line.startsWith(`| ${caseLetter} |`)) return line;
      const columns = line
        .split('|')
        .slice(1, -1)
        .map(column => column.trim());
      if (columns.length < 6) fail(`case ${caseLetter} row is malformed`);
      found = true;
      const [, name] = columns;
      if (!name) fail(`case ${caseLetter} name is missing`);
      if (status === 'PENDING') return `| ${caseLetter} | ${name} | PENDING | - |  | ${notes} |`;
      return `| ${caseLetter} | ${name} | ${status} | ${failureLevel} | ${evidence.trim()} | ${notes.trim()} |`;
    })
    .join('\n');
  if (!found) fail(`case ${caseLetter} row missing`);
  return updated;
}

function runStructureCheck() {
  const result = spawnSync(process.execPath, ['scripts/check-human-smoke-results.mjs', `--results=${resultsPath}`], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.status !== 0) {
    if (result.stdout) process.stdout.write(result.stdout);
    if (result.stderr) process.stderr.write(result.stderr);
    fail('updated results did not pass structure check');
  }
}
