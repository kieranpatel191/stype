import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const args = process.argv.slice(2);

const runbookPath = path.resolve(
  repoRoot,
  valueFor('--runbook=') ??
    'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md',
);
const localApp = path.resolve(
  appDir,
  valueFor('--local=') ?? 'src-tauri/target/release/local-bundle/macos/Stype.app',
);
const installedApp = path.resolve(valueFor('--installed=') ?? '/Applications/Stype.app');
const backupZip = path.resolve(
  repoRoot,
  valueFor('--backup-zip=') ?? 'stype-app-backups/Stype.app-20260607-021510/Stype.app-before.zip',
);

const runbookText = fs.existsSync(runbookPath) ? fs.readFileSync(runbookPath, 'utf8') : '';
const expectedHash = valueFor('--expected-hash=') ?? runbookText.match(/hash `([a-f0-9]{64})`/)?.[1] ?? null;

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

function run(command, commandArgs, options = {}) {
  const result = spawnSync(command, commandArgs, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    ...options,
  });
  return {
    ok: result.status === 0,
    stdout: result.stdout ?? '',
    stderr: result.stderr ?? result.error?.message ?? '',
  };
}

function plistValue(appPath, key) {
  const infoPlist = path.join(appPath, 'Contents', 'Info.plist');
  if (!fs.existsSync(infoPlist)) return null;
  const result = run('plutil', ['-extract', key, 'raw', '-o', '-', infoPlist]);
  return result.ok ? result.stdout.trim() || null : null;
}

function appInfo(appPath) {
  const executableName = plistValue(appPath, 'CFBundleExecutable') ?? 'Stype';
  const binaryPath = path.join(appPath, 'Contents', 'MacOS', executableName);
  const fallbackBinaryPath = path.join(appPath, 'Contents', 'MacOS', 'Stype');
  const resolvedBinaryPath = fs.existsSync(binaryPath) ? binaryPath : fallbackBinaryPath;
  const codesign = run('codesign', ['--verify', '--deep', '--strict', '--verbose=2', appPath]);
  return {
    appPath,
    exists: fs.existsSync(appPath),
    bundleIdentifier: plistValue(appPath, 'CFBundleIdentifier'),
    shortVersion: plistValue(appPath, 'CFBundleShortVersionString'),
    bundleVersion: plistValue(appPath, 'CFBundleVersion'),
    executableName,
    binaryPath: resolvedBinaryPath,
    binaryExists: fs.existsSync(resolvedBinaryPath),
    binarySha256: sha256(resolvedBinaryPath),
    codesignVerified: codesign.ok,
    codesignError: codesign.ok ? null : (codesign.stderr || codesign.stdout).trim(),
  };
}

function sha256(filePath) {
  if (!fs.existsSync(filePath)) return null;
  const hash = createHash('sha256');
  hash.update(fs.readFileSync(filePath));
  return hash.digest('hex');
}

function runningProcesses() {
  const result = run('pgrep', ['-fl', 'Stype']);
  if (!result.ok) return [];
  return result.stdout
    .split('\n')
    .map(line => line.trim())
    .filter(line => line && !line.includes('pgrep -fl Stype'));
}

function runningAppBinary(processes) {
  for (const processLine of processes) {
    const match = processLine.match(/(\/.*?Stype\.app\/Contents\/MacOS\/Stype)(?:\s|$)/);
    if (match) return match[1];
  }
  return null;
}

function zipContainsAppBinary(zipPath) {
  if (!fs.existsSync(zipPath)) return false;
  const result = run('unzip', ['-l', zipPath]);
  return result.ok && /\bStype\.app\/Contents\/MacOS\/Stype\b/.test(result.stdout);
}

function printInfo(prefix, info) {
  console.log(`${prefix}App=${info.appPath}`);
  console.log(`${prefix}Exists=${info.exists}`);
  console.log(`${prefix}BundleIdentifier=${info.bundleIdentifier ?? '-'}`);
  console.log(`${prefix}ShortVersion=${info.shortVersion ?? '-'}`);
  console.log(`${prefix}BundleVersion=${info.bundleVersion ?? '-'}`);
  console.log(`${prefix}Binary=${info.binaryPath}`);
  console.log(`${prefix}BinaryExists=${info.binaryExists}`);
  console.log(`${prefix}BinarySha256=${info.binarySha256 ?? '-'}`);
  console.log(`${prefix}CodesignVerified=${info.codesignVerified}`);
  if (info.codesignError) console.log(`${prefix}CodesignError=${info.codesignError.replace(/\s+/g, ' ')}`);
}

const local = appInfo(localApp);
const installed = appInfo(installedApp);
const processes = runningProcesses();
const runningBinary = runningAppBinary(processes);
const runbookCases = 'ABCDEFGHI'.split('').filter(letter => runbookText.includes(`### Case ${letter}:`));

const hashesMatch =
  local.binarySha256 != null &&
  installed.binarySha256 != null &&
  local.binarySha256 === installed.binarySha256;
const expectedMatches = expectedHash == null || installed.binarySha256 === expectedHash;
const runningMatchesInstalled =
  runningBinary != null &&
  path.resolve(runningBinary) === path.join(installedApp, 'Contents', 'MacOS', installed.executableName);
const bundleIdentifiersMatch =
  local.bundleIdentifier != null &&
  installed.bundleIdentifier != null &&
  local.bundleIdentifier === installed.bundleIdentifier;
const versionsMatch =
  local.shortVersion != null &&
  installed.shortVersion != null &&
  local.shortVersion === installed.shortVersion;

console.log(`runbook=${runbookPath}`);
console.log(`runbookExists=${fs.existsSync(runbookPath)}`);
console.log(`runbookCases=${runbookCases.join('') || '-'}`);
console.log(`expectedHash=${expectedHash ?? '-'}`);
console.log('');
printInfo('local', local);
console.log('');
printInfo('installed', installed);
console.log('');
console.log(`installedMatchesLocal=${hashesMatch}`);
console.log(`installedMatchesExpected=${expectedMatches}`);
console.log(`bundleIdentifiersMatch=${bundleIdentifiersMatch}`);
console.log(`versionsMatch=${versionsMatch}`);
console.log(`runningBinary=${runningBinary ?? '-'}`);
console.log(`runningMatchesInstalled=${runningMatchesInstalled}`);
console.log(`runningProcesses=${JSON.stringify(processes)}`);
console.log(`backupZip=${backupZip}`);
console.log(`backupZipExists=${fs.existsSync(backupZip)}`);
console.log(`backupZipContainsStypeBinary=${zipContainsAppBinary(backupZip)}`);
console.log('manualChecks=macOS microphone/accessibility permissions, target app focus, real speech insertion');

const errors = [];
if (!fs.existsSync(runbookPath)) errors.push(`runbook missing: ${runbookPath}`);
if (runbookCases.length !== 9) errors.push(`runbook case coverage incomplete: ${runbookCases.join('') || '-'}`);
if (!local.exists) errors.push(`local app missing: ${local.appPath}`);
if (!installed.exists) errors.push(`installed app missing: ${installed.appPath}`);
if (!local.binaryExists) errors.push(`local binary missing: ${local.binaryPath}`);
if (!installed.binaryExists) errors.push(`installed binary missing: ${installed.binaryPath}`);
if (!hashesMatch) errors.push('installed binary hash does not match local bundle');
if (!expectedMatches) errors.push('installed binary hash does not match runbook expected hash');
if (!bundleIdentifiersMatch) errors.push('bundle identifier does not match');
if (!versionsMatch) errors.push('version does not match');
if (!installed.codesignVerified) errors.push('installed app codesign verification failed');
if (!runningMatchesInstalled) errors.push('Stype is not running from /Applications/Stype.app');
if (!zipContainsAppBinary(backupZip)) errors.push(`rollback backup zip is missing or invalid: ${backupZip}`);

if (errors.length > 0) {
  for (const error of errors) console.error(`human smoke readiness failed: ${error}`);
  process.exit(1);
}

console.log('humanSmokeReadiness=true');
