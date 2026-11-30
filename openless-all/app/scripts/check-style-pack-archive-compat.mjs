import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tests = [
  'style_pack_v1_manifest_defaults_missing_expert_profile',
  'style_pack_v2_manifest_roundtrips_scene_rule',
  'style_pack_export_manifest_includes_matching_scene_rule',
  'imported_scene_rule_is_remapped_to_assigned_pack_id',
  'imported_legacy_expert_manifest_backfills_empty_role_card',
];

const failures = [];

for (const testName of tests) {
  console.log(`\n[style-pack-archive-compat] start: ${testName}`);
  const result = spawnSync(
    'cargo',
    ['test', '--manifest-path', 'src-tauri/Cargo.toml', testName],
    {
      cwd: appDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    },
  );
  if (result.stdout) process.stdout.write(result.stdout);
  if (result.stderr) process.stderr.write(result.stderr);
  const output = `${result.stdout}\n${result.stderr}`;
  const ranAtLeastOneTest = /test result: ok\. [1-9]\d* passed;/.test(output);
  if (result.status === 0 && ranAtLeastOneTest) {
    console.log(`[style-pack-archive-compat] ok: ${testName}`);
  } else {
    const reason = result.status === 0
      ? 'matched 0 tests'
      : `exited ${result.status ?? 'unknown'}${result.error ? ` (${result.error.message})` : ''}`;
    failures.push(`${testName} ${reason}`);
    console.error(`[style-pack-archive-compat] failed: ${testName}`);
  }
}

if (failures.length > 0) {
  console.error('stylePackArchiveCompat=false');
  for (const failure of failures) console.error(`style pack archive compat failed: ${failure}`);
  process.exit(1);
}

console.log('\nstylePackArchiveCompat=true');
