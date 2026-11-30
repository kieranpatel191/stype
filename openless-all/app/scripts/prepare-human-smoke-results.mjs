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
const targetApp = requiredValue('--target-app=');
const micPermission = requiredValue('--mic=');
const accessibilityPermission = requiredValue('--accessibility=');
const testDate = valueFor('--date=') ?? todayLocal();
const dryRun = args.includes('--dry-run');

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

function requiredValue(prefix) {
  const value = valueFor(prefix)?.trim() ?? '';
  if (!value) {
    console.error(`prepare human smoke results failed: ${prefix.slice(2, -1)} is required`);
    console.error('example: npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted');
    process.exit(1);
  }
  return value;
}

function todayLocal() {
  const now = new Date();
  const year = now.getFullYear();
  const month = String(now.getMonth() + 1).padStart(2, '0');
  const day = String(now.getDate()).padStart(2, '0');
  return `${year}-${month}-${day}`;
}

function runReadiness() {
  const result = spawnSync(process.execPath, ['scripts/check-human-smoke-readiness.mjs'], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.status !== 0) {
    console.error(result.stdout);
    console.error(result.stderr);
    console.error('prepare human smoke results failed: readiness gate did not pass');
    process.exit(1);
  }
  const output = `${result.stdout}\n${result.stderr}`;
  if (!output.includes('humanSmokeReadiness=true')) {
    console.error(output);
    console.error('prepare human smoke results failed: readiness output did not contain humanSmokeReadiness=true');
    process.exit(1);
  }
  const expectedHash = output.match(/expectedHash=([a-f0-9]{64})/)?.[1] ?? null;
  const installedHash = output.match(/installedBinarySha256=([a-f0-9]{64})/)?.[1] ?? null;
  if (!expectedHash || !installedHash || expectedHash !== installedHash) {
    console.error(output);
    console.error('prepare human smoke results failed: readiness hash evidence is incomplete or mismatched');
    process.exit(1);
  }
  return { expectedHash, installedHash };
}

function fail(message) {
  console.error(`prepare human smoke results failed: ${message}`);
  process.exit(1);
}

function assertTableSafe(label, value) {
  if (String(value).includes('|') || String(value).includes('\n')) {
    fail(`${label} cannot contain "|" or newlines because it is written into a Markdown table`);
  }
}

function updatePreflight(markdown, hash) {
  const replacements = new Map([
    ['readiness gate', 'PASS'],
    ['Stype hash', hash],
    ['测试日期', testDate],
    ['测试目标 App', targetApp],
    ['麦克风权限', micPermission],
    ['辅助功能权限', accessibilityPermission],
  ]);
  const seen = new Set();

  let inPreflight = false;
  const updatedLines = markdown.split('\n').map(line => {
    if (line.startsWith('## 1. ')) {
      inPreflight = true;
      return line;
    }
    if (line.startsWith('## 2. ')) inPreflight = false;
    if (!inPreflight || !line.startsWith('|')) return line;
    const columns = line.split('|').slice(1, -1).map(column => column.trim());
    if (columns.length < 2) return line;
    const [key] = columns;
    if (!replacements.has(key)) return line;
    seen.add(key);
    return `| ${key} | ${replacements.get(key)} |`;
  });
  const missing = [...replacements.keys()].filter(key => !seen.has(key));
  if (missing.length > 0) {
    fail(`preflight rows missing: ${missing.join(', ')}`);
  }
  return updatedLines.join('\n');
}

function runStructureCheck(candidate) {
  const tempPath = path.join(appDir, `human-smoke-preflight-candidate-${process.pid}.md`);
  fs.writeFileSync(tempPath, candidate, 'utf8');
  const result = spawnSync(process.execPath, ['scripts/check-human-smoke-results.mjs', `--results=${tempPath}`], {
    cwd: appDir,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  fs.rmSync(tempPath, { force: true });
  if (result.status !== 0) {
    const output = `${result.stdout ?? ''}${result.stderr ?? ''}`.trim();
    if (output) console.error(output);
    fail('candidate preflight results did not pass structure check');
  }
}

if (!fs.existsSync(resultsPath)) {
  console.error(`prepare human smoke results failed: results file missing: ${resultsPath}`);
  process.exit(1);
}

assertTableSafe('target-app', targetApp);
assertTableSafe('mic', micPermission);
assertTableSafe('accessibility', accessibilityPermission);
assertTableSafe('date', testDate);

const { installedHash } = runReadiness();
const before = fs.readFileSync(resultsPath, 'utf8');
const after = updatePreflight(before, installedHash);
runStructureCheck(after);

if (before === after) {
  console.log('human smoke preflight already up to date');
} else if (dryRun) {
  console.log(after);
} else {
  fs.writeFileSync(resultsPath, after, 'utf8');
  console.log(`updated=${resultsPath}`);
}

console.log(`readiness gate=PASS`);
console.log(`Stype hash=${installedHash}`);
console.log(`测试日期=${testDate}`);
console.log(`测试目标 App=${targetApp}`);
console.log(`麦克风权限=${micPermission}`);
console.log(`辅助功能权限=${accessibilityPermission}`);
