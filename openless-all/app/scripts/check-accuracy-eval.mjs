import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const fixturePath = path.join(appDir, 'evals', 'personal-accuracy-v0.json');
const fixture = JSON.parse(readFileSync(fixturePath, 'utf8'));

assert.equal(fixture.version, '0.1', 'accuracy eval version should be explicit');
assert.ok(Array.isArray(fixture.cases), 'accuracy eval cases should be an array');
assert.ok(fixture.cases.length >= 10, 'accuracy eval should contain at least 10 cases');

const seenIds = new Set();
let totalMatches = 0;

for (const testCase of fixture.cases) {
  assert.equal(typeof testCase.id, 'string', 'case id should be a string');
  assert.ok(testCase.id.trim(), 'case id should not be empty');
  assert.equal(seenIds.has(testCase.id), false, `duplicate case id: ${testCase.id}`);
  seenIds.add(testCase.id);

  assert.equal(typeof testCase.reason, 'string', `${testCase.id}: reason should explain intent`);
  assert.ok(testCase.reason.trim(), `${testCase.id}: reason should not be empty`);
  assert.equal(typeof testCase.rawTranscript, 'string', `${testCase.id}: rawTranscript should be a string`);
  assert.equal(typeof testCase.expectedText, 'string', `${testCase.id}: expectedText should be a string`);
  assert.ok(Array.isArray(testCase.entries), `${testCase.id}: entries should be an array`);

  const resolved = resolvePersonalTerms(
    testCase.rawTranscript,
    testCase.entries,
    testCase.appName ?? null,
    testCase.appBundleId ?? null,
  );
  assert.equal(
    resolved.text,
    testCase.expectedText,
    `${testCase.id}: resolved text should match the expected final text`,
  );
  if (typeof testCase.expectedMatchCount === 'number') {
    assert.equal(
      resolved.matches.length,
      testCase.expectedMatchCount,
      `${testCase.id}: match count should stay stable`,
    );
  }
  totalMatches += resolved.matches.length;
}

assert.ok(totalMatches >= 8, 'accuracy eval should exercise real corrections, not only no-op cases');
console.log(`accuracy eval ok: ${fixture.cases.length} cases, ${totalMatches} corrections`);

function resolvePersonalTerms(input, entries, appName, appBundleId) {
  const conflicts = conflictingSources(entries, appName, appBundleId);
  const candidates = [];

  entries.forEach((entry, order) => {
    if (entry.enabled === false || !String(entry.phrase ?? '').trim()) return;
    if (!matchesApp(entry.appMatchers ?? [], appName, appBundleId)) return;

    for (const source of sourcesFor(entry)) {
      if (!String(source ?? '').trim() || source === entry.phrase) continue;
      if (conflicts.has(normalizeSource(source))) continue;
      candidates.push({
        from: source,
        to: entry.phrase,
        phrase: entry.phrase,
        priority: effectivePriority(entry),
        appMatchers: entry.appMatchers ?? [],
        sourceLen: Array.from(source).length,
        order,
      });
    }
  });

  candidates.sort((a, b) => (
    priorityRank(b.priority) - priorityRank(a.priority)
    || b.sourceLen - a.sourceLen
    || a.order - b.order
  ));

  let text = input;
  const matches = [];
  for (const candidate of candidates) {
    const { text: nextText, count } = replaceCandidateSource(text, candidate.from, candidate.to);
    if (count === 0) continue;
    for (let i = 0; i < count; i += 1) {
      matches.push({
        from: candidate.from,
        to: candidate.to,
        phrase: candidate.phrase,
        appMatchers: candidate.appMatchers,
      });
    }
    text = nextText;
  }

  return { text, matches };
}

function conflictingSources(entries, appName, appBundleId) {
  const bySource = new Map();
  for (const entry of entries) {
    if (entry.enabled === false || !String(entry.phrase ?? '').trim()) continue;
    if (!matchesApp(entry.appMatchers ?? [], appName, appBundleId)) continue;

    for (const source of sourcesFor(entry)) {
      const normalized = normalizeSource(source);
      if (!normalized || normalized === normalizeSource(entry.phrase)) continue;
      const phrases = bySource.get(normalized) ?? new Set();
      phrases.add(normalizeSource(entry.phrase));
      bySource.set(normalized, phrases);
    }
  }

  const conflicts = new Set();
  for (const [source, phrases] of bySource.entries()) {
    if (phrases.size > 1) conflicts.add(source);
  }
  return conflicts;
}

function sourcesFor(entry) {
  return [
    ...(entry.wrongTranscripts ?? []),
    ...(entry.pronunciationAliases ?? []),
  ];
}

function matchesApp(matchers, appName, appBundleId) {
  const normalized = matchers
    .map(matcher => String(matcher).trim().toLowerCase())
    .filter(Boolean);
  if (normalized.length === 0) return true;
  if (normalized.some(matcher => matcher === '*' || matcher === 'global' || matcher === '全局')) return true;

  const appNameText = String(appName ?? '').toLowerCase();
  const bundleText = String(appBundleId ?? '').toLowerCase();
  return normalized.some(matcher => appNameText.includes(matcher) || bundleText.includes(matcher));
}

function effectivePriority(entry) {
  if (entry.priority === 'high' && (entry.appMatchers ?? []).length === 0) {
    return 'normal';
  }
  return entry.priority ?? 'normal';
}

function priorityRank(priority) {
  return priority === 'high' ? 1 : 0;
}

function normalizeSource(value) {
  return String(value ?? '').trim().toLowerCase();
}

function countOccurrences(text, source) {
  if (!source) return 0;
  return text.split(source).length - 1;
}

function replaceCandidateSource(text, source, replacement) {
  if (!source) return { text, count: 0 };
  if (!/[A-Za-z]/.test(source)) {
    const count = countOccurrences(text, source);
    return { text: text.split(source).join(replacement), count };
  }

  const pattern = new RegExp(escapeRegExp(source), 'gi');
  let count = 0;
  const nextText = text.replace(pattern, () => {
    count += 1;
    return replacement;
  });
  return { text: nextText, count };
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}
