import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const args = process.argv.slice(2);
const full = args.includes('--full');
const requireHumanPass = args.includes('--require-human-pass');

const checks = [
  {
    name: 'frontend build',
    command: 'npm',
    args: ['run', 'build'],
    cwd: appDir,
  },
  {
    name: 'i18n visible copy',
    command: 'npm',
    args: ['run', 'check:i18n-visible-copy'],
    cwd: appDir,
  },
  {
    name: 'phase23 static contracts',
    command: 'npm',
    args: ['run', 'check:phase23-static-contracts'],
    cwd: appDir,
  },
  {
    name: 'recommendation behavior contracts',
    command: 'npm',
    args: ['run', 'check:recommendations'],
    cwd: appDir,
  },
  {
    name: 'style pack archive compatibility',
    command: 'npm',
    args: ['run', 'check:style-pack-archive-compat'],
    cwd: appDir,
  },
  {
    name: 'human smoke readiness',
    command: 'npm',
    args: ['run', 'check:human-smoke-readiness'],
    cwd: appDir,
  },
  {
    name: 'human smoke results contract tests',
    command: 'npm',
    args: ['run', 'check:human-smoke-results-contracts'],
    cwd: appDir,
  },
  {
    name: 'human smoke preflight prepare contract tests',
    command: 'npm',
    args: ['run', 'check:prepare-human-smoke-results'],
    cwd: appDir,
  },
  {
    name: 'human smoke case record contract tests',
    command: 'npm',
    args: ['run', 'check:record-human-smoke-case'],
    cwd: appDir,
  },
  {
    name: 'human smoke finalize contract tests',
    command: 'npm',
    args: ['run', 'check:finalize-human-smoke-results'],
    cwd: appDir,
  },
  {
    name: requireHumanPass ? 'human smoke results require pass' : 'human smoke results structure',
    command: 'npm',
    args: ['run', 'check:human-smoke-results', ...(requireHumanPass ? ['--', '--require-pass'] : [])],
    cwd: appDir,
  },
  {
    name: 'worktree hygiene',
    command: 'npm',
    args: ['run', 'check:worktree-hygiene'],
    cwd: appDir,
  },
];

if (full) {
  checks.push(
    {
      name: 'rust fmt check',
      command: 'cargo',
      args: ['fmt', '--manifest-path', 'openless-all/app/src-tauri/Cargo.toml', '--', '--check'],
      cwd: repoRoot,
    },
    {
      name: 'rust full test',
      command: 'cargo',
      args: ['test', '--manifest-path', 'openless-all/app/src-tauri/Cargo.toml'],
      cwd: repoRoot,
    },
  );
}

const failures = [];
const startedAt = Date.now();
console.log(`phase23GateFull=${full}`);
console.log(`phase23GateRequireHumanPass=${requireHumanPass}`);

for (const check of checks) {
  console.log(`\n[phase23-gate] start: ${check.name}`);
  console.log(`[phase23-gate] command: ${check.command} ${check.args.join(' ')}`);
  const result = spawnSync(check.command, check.args, {
    cwd: check.cwd,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.stdout) process.stdout.write(result.stdout);
  if (result.stderr) process.stderr.write(result.stderr);
  if (result.status === 0) {
    console.log(`[phase23-gate] ok: ${check.name}`);
  } else {
    failures.push(`${check.name} exited ${result.status ?? 'unknown'}${result.error ? ` (${result.error.message})` : ''}`);
    console.error(`[phase23-gate] failed: ${check.name}`);
  }
}

console.log(`\nphase23GateDurationMs=${Date.now() - startedAt}`);

if (failures.length > 0) {
  console.error('phase23Gate=false');
  for (const failure of failures) console.error(`phase23 gate failed: ${failure}`);
  if (requireHumanPass) {
    console.error('phase23 gate note: --require-human-pass requires completed真人 smoke results.');
  }
  process.exit(1);
}

console.log('phase23Gate=true');
if (!requireHumanPass) {
  console.log('phase23GateHumanSmoke=not-required');
  console.log('phase23 gate note: use --require-human-pass after真人 smoke results are filled.');
}
