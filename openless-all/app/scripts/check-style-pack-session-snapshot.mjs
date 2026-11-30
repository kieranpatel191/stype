import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const historyPath =
  process.env.STYPE_HISTORY_PATH ||
  path.join(os.homedir(), 'Library', 'Application Support', 'OpenLess', 'history.json');

const forbiddenKeys = new Set([
  'prompt',
  'packPrompt',
  'toneInstruction',
  'formatInstruction',
  'examples',
  'singleTurnPrompt',
  'multiTurnPrompt',
]);

const args = process.argv.slice(2);
const requireSamples = args.includes('--require-samples');
const minSnapshots = Number(
  args.find(arg => arg.startsWith('--min-snapshots='))?.slice('--min-snapshots='.length) ?? '1',
);

function readHistory() {
  if (!fs.existsSync(historyPath)) return [];
  const raw = fs.readFileSync(historyPath, 'utf8');
  if (raw.trim() === '') return [];
  const parsed = JSON.parse(raw);
  return Array.isArray(parsed) ? parsed : [];
}

function containsForbiddenKey(value) {
  if (!value || typeof value !== 'object') return null;
  for (const key of Object.keys(value)) {
    if (forbiddenKeys.has(key)) return key;
    const nested = containsForbiddenKey(value[key]);
    if (nested) return nested;
  }
  return null;
}

const sessions = readHistory();
let snapshots = 0;
for (const session of sessions) {
  if (!session?.stylePack) continue;
  snapshots += 1;
  const forbidden = containsForbiddenKey(session.stylePack);
  if (forbidden) {
    console.error(`stylePack snapshot contains forbidden key: ${forbidden}`);
    process.exit(1);
  }
}

console.log(`historyPath=${historyPath}`);
console.log(`sessions=${sessions.length}`);
console.log(`stylePackSnapshots=${snapshots}`);
console.log('stylePackSnapshotSafe=true');

if (requireSamples && snapshots < minSnapshots) {
  console.error(`stylePack snapshot gate failed: need at least ${minSnapshots} snapshot(s), got ${snapshots}`);
  process.exit(1);
}
