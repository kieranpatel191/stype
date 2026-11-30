import {
  filterHistorySessions,
  hasAgentRewrite,
  historyMatchesQuery,
} from './historyFilters.ts';
import type { DictationSession } from './types';

function assert(condition: boolean, message: string) {
  if (!condition) throw new Error(message);
}

const base: DictationSession = {
  id: 'base',
  createdAt: '2026-05-17T00:00:00Z',
  rawTranscript: '测试一下这个语音输入',
  finalText: '测试一下这个语音输入',
  mode: 'raw',
  appBundleId: null,
  appName: '备忘录',
  windowTitle: null,
  appProfileId: null,
  appProfileLabel: null,
  insertStatus: 'inserted',
  errorCode: null,
  durationMs: 1000,
  latency: null,
  dictionaryEntryCount: null,
  personalTermCorrectionCount: 0,
  personalTermCorrections: [],
};

const sessions: DictationSession[] = [
  base,
  {
    ...base,
    id: 'agent',
    rawTranscript: '帮我做一个网页',
    finalText: '请为我设计一个高质感的网页方案',
    mode: 'structured',
    appName: 'Cursor',
    appProfileLabel: '代码/IDE',
  },
  {
    ...base,
    id: 'mail',
    rawTranscript: '明天同步一下',
    finalText: '明天同步一下',
    mode: 'formal',
    appName: 'Mail',
  },
];

assert(historyMatchesQuery(sessions[1], '网页方案'), 'search should match agent-adjusted text');
assert(historyMatchesQuery(sessions[1], 'cursor'), 'search should match app name case-insensitively');
assert(!historyMatchesQuery(sessions[0], '网页方案'), 'search should exclude unrelated entries');
assert(hasAgentRewrite(sessions[1]), 'changed raw/final text should count as agent rewrite');
assert(!hasAgentRewrite(sessions[0]), 'same raw/final text should not count as agent rewrite');

const filtered = filterHistorySessions(sessions, {
  mode: 'all',
  query: '网页',
  changedOnly: true,
});
assert(filtered.length === 1 && filtered[0].id === 'agent', 'query and rewrite filter should compose');

const formal = filterHistorySessions(sessions, {
  mode: 'formal',
  query: '',
  changedOnly: false,
});
assert(formal.length === 1 && formal[0].id === 'mail', 'mode filter should still work');
