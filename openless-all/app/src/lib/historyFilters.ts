import type { DictationSession, PolishMode } from './types';

export interface HistoryFilterOptions {
  mode: 'all' | PolishMode;
  query: string;
  changedOnly: boolean;
}

export function filterHistorySessions(
  sessions: DictationSession[],
  options: HistoryFilterOptions,
): DictationSession[] {
  return sessions.filter(session => {
    if (options.mode !== 'all' && session.mode !== options.mode) return false;
    if (options.changedOnly && !hasAgentRewrite(session)) return false;
    return historyMatchesQuery(session, options.query);
  });
}

export function historyMatchesQuery(session: DictationSession, query: string): boolean {
  const normalizedQuery = normalizeSearchText(query);
  if (!normalizedQuery) return true;
  return searchableHistoryText(session).includes(normalizedQuery);
}

export function hasAgentRewrite(session: DictationSession): boolean {
  return normalizeSearchText(session.rawTranscript) !== normalizeSearchText(session.finalText);
}

function searchableHistoryText(session: DictationSession): string {
  return normalizeSearchText([
    session.rawTranscript,
    session.finalText,
    session.appName,
    session.appBundleId,
    session.windowTitle,
    session.appProfileLabel,
    session.mode,
  ].filter(Boolean).join(' '));
}

function normalizeSearchText(value: string): string {
  return value.trim().toLowerCase().replace(/\s+/g, ' ');
}
