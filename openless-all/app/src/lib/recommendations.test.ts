import {
  buildReusableInputRecommendations,
  dismissRecommendation,
  filterRecommendations,
  ignoreRecommendationKind,
  type RecommendationPrefs,
} from './recommendations';
import type {
  DictationSession,
  RecommendationCandidate,
  RecommendationKind,
  Snippet,
  UserPreferences,
} from './types';

function assert(condition: boolean, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

function session(id: string, overrides: Partial<DictationSession> = {}): DictationSession {
  return {
    id,
    createdAt: new Date().toISOString(),
    rawTranscript: '目标：做一个功能 背景：用户需要 验收：能通过测试 PRIVATE_SECRET_RECOMMENDATION_RAW',
    finalText: '目标：做一个功能\n背景：用户需要\n验收：能通过测试',
    mode: 'structured',
    appBundleId: 'com.apple.Notes',
    appName: 'Notes',
    windowTitle: null,
    appProfileId: null,
    appProfileLabel: null,
    insertStatus: 'inserted',
    errorCode: null,
    durationMs: 1200,
    latency: null,
    dictionaryEntryCount: null,
    personalTermCorrectionCount: 0,
    personalTermCorrections: [],
    ...overrides,
  };
}

function snippet(overrides: Partial<Snippet> = {}): Snippet {
  return {
    id: 'snippet-1',
    name: '任务 Brief 模板',
    triggerPhrases: ['任务 brief'],
    body: '目标：\n背景：\n验收：',
    appMatchers: [],
    enabled: true,
    requiresConfirmation: true,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    ...overrides,
  };
}

function prefs(overrides: Partial<UserPreferences> = {}): UserPreferences {
  return {
    translationTargetLanguage: '',
    ...overrides,
  } as UserPreferences;
}

function byKind(candidates: RecommendationCandidate[], kind: RecommendationKind): RecommendationCandidate | undefined {
  return candidates.find(candidate => candidate.kind === kind);
}

const history = [
  session('a', { appName: 'Cursor' }),
  session('b', { appName: 'Cursor' }),
  session('c', { appName: 'Notes', mode: 'light' }),
];

const candidates = buildReusableInputRecommendations({
  history,
  snippets: [],
  prefs: prefs(),
});

for (const kind of ['createSnippet', 'reuseLastResult', 'translationTarget', 'styleMemory'] as RecommendationKind[]) {
  assert(byKind(candidates, kind) != null, `expected ${kind} recommendation`);
}

for (const candidate of candidates) {
  assert(candidate.id.trim().length > 0, 'candidate id must be present');
  assert(candidate.title.trim().length > 0, `${candidate.kind} title must be present`);
  assert(candidate.reasonSummary.trim().length > 0, `${candidate.kind} reason must be present`);
  assert(candidate.safetySummary.trim().length > 0, `${candidate.kind} safety must be present`);
  assert(candidate.suggestedAction.trim().length > 0, `${candidate.kind} action must be present`);
  assert(candidate.confidence >= 0 && candidate.confidence <= 100, `${candidate.kind} confidence must be 0-100`);
  assert(candidate.sourceEvidence.windowDays === 7, `${candidate.kind} should use the 7-day evidence window`);
}

const serialized = JSON.stringify(candidates);
assert(
  !serialized.includes('PRIVATE_SECRET_RECOMMENDATION_RAW'),
  'recommendations must not expose full raw transcript text',
);

const sortedConfidences = candidates.map(candidate => candidate.confidence);
assert(
  sortedConfidences.every((value, index) => index === 0 || sortedConfidences[index - 1] >= value),
  `recommendations should be sorted by confidence, got ${sortedConfidences.join(',')}`,
);

const initialPrefs: RecommendationPrefs = { dismissedIds: [], ignoredKinds: [] };
const reusable = byKind(candidates, 'reuseLastResult');
assert(reusable != null, 'reuse recommendation should exist before dismiss test');
const dismissedPrefs = dismissRecommendation(initialPrefs, reusable.id);
assert(
  filterRecommendations(candidates, dismissedPrefs).every(candidate => candidate.id !== reusable.id),
  'dismissed recommendation should be filtered out',
);

const ignoredPrefs = ignoreRecommendationKind(initialPrefs, 'styleMemory');
assert(
  filterRecommendations(candidates, ignoredPrefs).every(candidate => candidate.kind !== 'styleMemory'),
  'ignored recommendation kind should be filtered out',
);

const expired = {
  ...reusable,
  id: 'expired-reuse',
  expiresAt: new Date(Date.now() - 1000).toISOString(),
};
assert(
  filterRecommendations([expired], initialPrefs).length === 0,
  'expired recommendations should be filtered out',
);

const withExistingBriefSnippet = buildReusableInputRecommendations({
  history,
  snippets: [snippet()],
  prefs: prefs(),
});
assert(
  byKind(withExistingBriefSnippet, 'createSnippet') == null,
  'existing brief snippet should suppress duplicate createSnippet suggestion',
);

const withTranslationTarget = buildReusableInputRecommendations({
  history,
  snippets: [],
  prefs: prefs({ translationTargetLanguage: 'English' }),
});
assert(
  byKind(withTranslationTarget, 'translationTarget') == null,
  'configured translation target should suppress translationTarget suggestion',
);

console.log('recommendation behavior contracts ok');
