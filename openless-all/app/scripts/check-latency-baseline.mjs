import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const historyPath =
  process.env.STYPE_HISTORY_PATH ||
  path.join(os.homedir(), 'Library', 'Application Support', 'OpenLess', 'history.json');

const latencyFields = [
  'micReadyMs',
  'asrFirstPartialMs',
  'firstVisiblePreviewMs',
  'asrReadyMs',
  'asrFinalMs',
  'sceneRouteMs',
  'correctionMs',
  'llmFirstTokenMs',
  'llmDoneMs',
  'firstInsertMs',
  'insertDoneMs',
  'totalMs',
];

const args = process.argv.slice(2);
const requireSamples = args.includes('--require-samples');
const minSamples = Number(
  args.find(arg => arg.startsWith('--min-samples='))?.slice('--min-samples='.length) ?? '1',
);
const recentLimit = Number(
  args.find(arg => arg.startsWith('--recent='))?.slice('--recent='.length) ?? '0',
);
const groupBy = args.find(arg => arg.startsWith('--group-by='))?.slice('--group-by='.length) ?? 'none';
const requiredFields = (
  args.find(arg => arg.startsWith('--require-fields='))?.slice('--require-fields='.length) ?? ''
)
  .split(',')
  .map(field => field.trim())
  .filter(Boolean);
const maxP50 = parseThresholds('--max-p50=');
const maxP95 = parseThresholds('--max-p95=');

function parseThresholds(prefix) {
  const result = [];
  for (const arg of args) {
    if (!arg.startsWith(prefix)) continue;
    const value = arg.slice(prefix.length);
    const [rawKey, rawLimit] = value.split(':');
    const limit = Number(rawLimit);
    if (!rawKey || !Number.isFinite(limit)) continue;
    const dotIndex = rawKey.indexOf('.');
    result.push(
      dotIndex > 0
        ? { group: rawKey.slice(0, dotIndex), field: rawKey.slice(dotIndex + 1), limit }
        : { group: null, field: rawKey, limit },
    );
  }
  return result;
}

function percentile(values, p) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const index = Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1));
  return sorted[index];
}

function numberOrNull(value) {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function readHistory() {
  if (!fs.existsSync(historyPath)) {
    return { status: 'missing', sessions: [] };
  }
  const raw = fs.readFileSync(historyPath, 'utf8');
  if (raw.trim() === '') {
    return { status: 'empty', sessions: [] };
  }
  const parsed = JSON.parse(raw);
  return { status: 'ok', sessions: Array.isArray(parsed) ? parsed : [] };
}

function isExpertStylePack(stylePack) {
  if (!stylePack || typeof stylePack !== 'object') return false;
  const id = typeof stylePack.id === 'string' ? stylePack.id : '';
  const tags = Array.isArray(stylePack.tags) ? stylePack.tags : [];
  return id.startsWith('builtin.expert.') || tags.includes('Agent Brief');
}

function laneForSession(session) {
  const stylePack = session && typeof session === 'object' ? session.stylePack : null;
  if (isExpertStylePack(stylePack)) return 'Expert';
  if (!stylePack && session?.mode === 'raw') return 'FastRaw';
  if (stylePack?.id === 'builtin.raw' || stylePack?.baseMode === 'raw') return 'FastRaw';
  return 'Light';
}

function groupKey(session) {
  if (groupBy === 'none') return 'All';
  if (groupBy === 'lane') return laneForSession(session);
  if (groupBy === 'stylePack') return session?.stylePack?.id ?? `mode:${session?.mode ?? 'unknown'}`;
  throw new Error(`unsupported --group-by value: ${groupBy}`);
}

function summarize(sessions) {
  const rows = {};
  for (const field of latencyFields) {
    const values = [];
    let missing = 0;
    for (const session of sessions) {
      const latency = session && typeof session === 'object' ? session.latency : null;
      const value = latency && typeof latency === 'object' ? numberOrNull(latency[field]) : null;
      if (value == null) {
        missing += 1;
      } else {
        values.push(value);
      }
    }
    rows[field] = {
      samples: values.length,
      missing,
      p50: percentile(values, 50),
      p95: percentile(values, 95),
      min: values.length ? Math.min(...values) : null,
      max: values.length ? Math.max(...values) : null,
    };
  }
  return rows;
}

function groupedSummaries(sessions) {
  const groups = new Map();
  for (const session of sessions) {
    const key = groupKey(session);
    const group = groups.get(key) ?? [];
    group.push(session);
    groups.set(key, group);
  }
  return [...groups.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([key, groupSessions]) => ({
      key,
      sessions: groupSessions,
      rows: summarize(groupSessions),
    }));
}

function printSummary(status, allSessions, sessions, groups) {
  console.log(`historyPath=${historyPath}`);
  console.log(`status=${status}`);
  console.log(`sessions=${allSessions.length}`);
  console.log(`sampledSessions=${sessions.length}`);
  console.log(`recent=${recentLimit > 0 ? recentLimit : 'all'}`);
  console.log(`groupBy=${groupBy}`);
  for (const group of groups) {
    console.log('');
    console.log(`group=${group.key}`);
    console.log(`groupSessions=${group.sessions.length}`);
    console.log('| field | samples | missing | p50Ms | p95Ms | minMs | maxMs |');
    console.log('|---|---:|---:|---:|---:|---:|---:|');
    for (const field of latencyFields) {
      const row = group.rows[field];
      const cell = value => (value == null ? '-' : String(value));
      console.log(
        `| ${field} | ${row.samples} | ${row.missing} | ${cell(row.p50)} | ${cell(row.p95)} | ${cell(row.min)} | ${cell(row.max)} |`,
      );
    }
  }
}

function rowsForThreshold(groups, threshold) {
  if (!latencyFields.includes(threshold.field)) {
    return { error: `未知 latency 字段: ${threshold.field}`, rows: [] };
  }
  if (!threshold.group) return { error: null, rows: groups.map(group => ({ group, row: group.rows[threshold.field] })) };
  const group = groups.find(item => item.key === threshold.group);
  if (!group) return { error: `找不到 threshold 指定分组: ${threshold.group}`, rows: [] };
  return { error: null, rows: [{ group, row: group.rows[threshold.field] }] };
}

function enforceGate(sessions, groups) {
  const errors = [];
  if (requireSamples && sessions.length < minSamples) {
    errors.push(`需要至少 ${minSamples} 条历史样本，当前 ${sessions.length} 条`);
  }
  for (const field of requiredFields) {
    if (!latencyFields.includes(field)) {
      errors.push(`未知必填 latency 字段: ${field}`);
      continue;
    }
    for (const group of groups) {
      if (group.rows[field].samples === 0 || group.rows[field].missing > 0) {
        errors.push(
          `分组 ${group.key} 的必填 latency 字段不完整: ${field} samples=${group.rows[field].samples} missing=${group.rows[field].missing}`,
        );
      }
    }
  }
  for (const threshold of maxP50) {
    const { error, rows } = rowsForThreshold(groups, threshold);
    if (error) {
      errors.push(error);
      continue;
    }
    for (const { group, row } of rows) {
      if (row.p50 == null || row.p50 > threshold.limit) {
        errors.push(`${group.key}.${threshold.field} p50=${row.p50 ?? 'missing'} 超过阈值 ${threshold.limit}`);
      }
    }
  }
  for (const threshold of maxP95) {
    const { error, rows } = rowsForThreshold(groups, threshold);
    if (error) {
      errors.push(error);
      continue;
    }
    for (const { group, row } of rows) {
      if (row.p95 == null || row.p95 > threshold.limit) {
        errors.push(`${group.key}.${threshold.field} p95=${row.p95 ?? 'missing'} 超过阈值 ${threshold.limit}`);
      }
    }
  }
  if (errors.length > 0) {
    for (const error of errors) console.error(`latency gate failed: ${error}`);
    process.exit(1);
  }
}

try {
  const { status, sessions: allSessions } = readHistory();
  const sessions = recentLimit > 0 ? allSessions.slice(-recentLimit) : allSessions;
  const groups = groupedSummaries(sessions);
  printSummary(status, allSessions, sessions, groups);
  enforceGate(sessions, groups);
} catch (error) {
  console.error(`check-latency-baseline failed: ${error instanceof Error ? error.message : String(error)}`);
  process.exit(1);
}
