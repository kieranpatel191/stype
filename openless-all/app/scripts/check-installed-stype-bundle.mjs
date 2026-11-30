import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);

const localApp = path.resolve(
  appDir,
  valueFor('--local=') ?? 'src-tauri/target/release/local-bundle/macos/Stype.app',
);
const installedApp = path.resolve(valueFor('--installed=') ?? '/Applications/Stype.app');
const requireMatch = args.includes('--require-match');

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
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

function sha256(filePath) {
  if (!fs.existsSync(filePath)) return null;
  const hash = createHash('sha256');
  hash.update(fs.readFileSync(filePath));
  return hash.digest('hex');
}

function codesignDetails(appPath) {
  if (!fs.existsSync(appPath)) {
    return {
      verified: false,
      cdHash: null,
      signature: null,
      teamIdentifier: null,
      error: 'app missing',
    };
  }
  const verify = run('codesign', ['--verify', '--deep', '--strict', '--verbose=2', appPath]);
  const details = run('codesign', ['-dvvv', appPath]);
  const detailText = `${details.stdout}\n${details.stderr}`;
  return {
    verified: verify.ok,
    cdHash: matchDetail(detailText, /^CDHash=(.+)$/m),
    signature: matchDetail(detailText, /^Signature=(.+)$/m),
    teamIdentifier: matchDetail(detailText, /^TeamIdentifier=(.+)$/m),
    error: verify.ok ? null : (verify.stderr || verify.stdout).trim(),
  };
}

function matchDetail(text, pattern) {
  return text.match(pattern)?.[1]?.trim() ?? null;
}

function appInfo(appPath) {
  const executableName = plistValue(appPath, 'CFBundleExecutable') ?? 'openless';
  const binaryPath = path.join(appPath, 'Contents', 'MacOS', executableName);
  const fallbackBinaryPath = path.join(appPath, 'Contents', 'MacOS', 'openless');
  const resolvedBinaryPath = fs.existsSync(binaryPath) ? binaryPath : fallbackBinaryPath;
  const signing = codesignDetails(appPath);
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
    codesignVerified: signing.verified,
    cdHash: signing.cdHash,
    signature: signing.signature,
    teamIdentifier: signing.teamIdentifier,
    codesignError: signing.error,
  };
}

function runningProcesses() {
  const result = run('pgrep', ['-fl', 'Stype']);
  if (!result.ok) return [];
  return result.stdout
    .split('\n')
    .map(line => line.trim())
    .filter(Boolean);
}

function runningPath(processes) {
  for (const processLine of processes) {
    const match = processLine.match(/(\/.*?Stype\.app\/Contents\/MacOS\/(?:Stype|openless))(?:\s|$)/);
    if (match) return match[1];
  }
  return null;
}

function printInfo(prefix, info) {
  console.log(`${prefix}App=${info.appPath}`);
  console.log(`${prefix}Exists=${info.exists}`);
  console.log(`${prefix}BundleIdentifier=${info.bundleIdentifier ?? '-'}`);
  console.log(`${prefix}ShortVersion=${info.shortVersion ?? '-'}`);
  console.log(`${prefix}BundleVersion=${info.bundleVersion ?? '-'}`);
  console.log(`${prefix}Executable=${info.executableName}`);
  console.log(`${prefix}Binary=${info.binaryPath}`);
  console.log(`${prefix}BinaryExists=${info.binaryExists}`);
  console.log(`${prefix}BinarySha256=${info.binarySha256 ?? '-'}`);
  console.log(`${prefix}CodesignVerified=${info.codesignVerified}`);
  console.log(`${prefix}CDHash=${info.cdHash ?? '-'}`);
  console.log(`${prefix}Signature=${info.signature ?? '-'}`);
  console.log(`${prefix}TeamIdentifier=${info.teamIdentifier ?? '-'}`);
  if (info.codesignError) console.log(`${prefix}CodesignError=${info.codesignError.replace(/\s+/g, ' ')}`);
}

const local = appInfo(localApp);
const installed = appInfo(installedApp);
const hashesMatch =
  local.binarySha256 != null &&
  installed.binarySha256 != null &&
  local.binarySha256 === installed.binarySha256;
const bundleIdentifiersMatch =
  local.bundleIdentifier != null &&
  installed.bundleIdentifier != null &&
  local.bundleIdentifier === installed.bundleIdentifier;
const versionsMatch =
  local.shortVersion != null &&
  installed.shortVersion != null &&
  local.shortVersion === installed.shortVersion;

printInfo('local', local);
console.log('');
printInfo('installed', installed);
console.log('');
console.log(`installedMatchesLocal=${hashesMatch}`);
console.log(`bundleIdentifiersMatch=${bundleIdentifiersMatch}`);
console.log(`versionsMatch=${versionsMatch}`);
const processes = runningProcesses();
console.log(`runningPath=${runningPath(processes) ?? '-'}`);
console.log(`runningProcesses=${JSON.stringify(processes)}`);

const errors = [];
if (!local.exists) errors.push(`local app missing: ${local.appPath}`);
if (!installed.exists) errors.push(`installed app missing: ${installed.appPath}`);
if (!local.binaryExists) errors.push(`local binary missing: ${local.binaryPath}`);
if (!installed.binaryExists) errors.push(`installed binary missing: ${installed.binaryPath}`);
if (requireMatch && !hashesMatch) errors.push('installed binary hash does not match local bundle');
if (requireMatch && !bundleIdentifiersMatch) errors.push('bundle identifier does not match');
if (requireMatch && !installed.codesignVerified) errors.push('installed app codesign verification failed');

if (errors.length > 0) {
  for (const error of errors) console.error(`installed bundle gate failed: ${error}`);
  process.exit(1);
}
