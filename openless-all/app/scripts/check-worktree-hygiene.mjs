import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');

const textExtensions = new Set([
  '.css',
  '.html',
  '.js',
  '.json',
  '.md',
  '.mjs',
  '.rs',
  '.sh',
  '.toml',
  '.ts',
  '.tsx',
  '.txt',
  '.yaml',
  '.yml',
]);

const excludedPrefixes = [
  'stype-app-backups/',
  'work/',
];

function runGit(args) {
  return spawnSync('git', args, {
    cwd: repoRoot,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function splitNul(value) {
  return value.split('\0').filter(Boolean);
}

function isScannable(relativePath) {
  const normalized = relativePath.replaceAll('\\', '/');
  if (excludedPrefixes.some(prefix => normalized.startsWith(prefix))) return false;
  return textExtensions.has(path.extname(normalized));
}

function untrackedTextFiles() {
  const untracked = runGit(['ls-files', '--others', '--exclude-standard', '-z']);
  const files = new Set(splitNul(untracked.stdout ?? ''));
  return [...files].filter(isScannable).sort();
}

const diffCheck = runGit(['diff', '--check']);
if (diffCheck.stdout) process.stdout.write(diffCheck.stdout);
if (diffCheck.stderr) process.stderr.write(diffCheck.stderr);

const errors = [];
if (diffCheck.status !== 0) {
  errors.push(`git diff --check exited ${diffCheck.status ?? 'unknown'}`);
}

const scanned = [];
for (const relativePath of untrackedTextFiles()) {
  const absolutePath = path.join(repoRoot, relativePath);
  if (!fs.existsSync(absolutePath)) continue;
  const text = fs.readFileSync(absolutePath, 'utf8');
  scanned.push(relativePath);
  const lines = text.split('\n');
  lines.forEach((line, index) => {
    if (/[ \t]+$/.test(line)) {
      errors.push(`${relativePath}:${index + 1}: trailing whitespace`);
    }
  });
  if (text.length > 0 && !text.endsWith('\n')) {
    errors.push(`${relativePath}: missing final newline`);
  }
  if (/^(<{7}|={7}|>{7})/m.test(text)) {
    errors.push(`${relativePath}: merge conflict marker found`);
  }
}

console.log(`worktreeHygieneScanned=${scanned.length}`);
for (const file of scanned) console.log(`worktreeHygieneFile=${file}`);

if (errors.length > 0) {
  for (const error of errors) console.error(`worktree hygiene failed: ${error}`);
  process.exit(1);
}

console.log('worktreeHygiene=true');
