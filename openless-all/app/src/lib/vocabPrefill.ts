import type { DictationSession, TermPriority } from './types';

export interface VocabPrefillDraft {
  phrase?: string;
  wrongTranscript?: string;
  appMatcher?: string;
  priority?: TermPriority;
  source?: 'history';
  extraction?: 'changedSegment' | 'fullText';
}

type HistoryLearningSource = Pick<
  DictationSession,
  'rawTranscript' | 'finalText' | 'appName' | 'appBundleId' | 'mode' | 'stylePack'
>;

interface ChangedSegment {
  raw: string;
  final: string;
}

export function buildVocabPrefillFromHistory(
  session: HistoryLearningSource,
): VocabPrefillDraft | null {
  const raw = session.rawTranscript.trim();
  const finalText = session.finalText.trim();
  if (!raw || !finalText || raw === finalText) return null;
  if (isExpertStyleExpansion(session, raw, finalText)) return null;

  const segment = extractChangedSegment(raw, finalText);
  return {
    phrase: segment?.final ?? finalText,
    wrongTranscript: segment?.raw ?? raw,
    appMatcher: (session.appName || session.appBundleId || '').trim(),
    priority: 'normal',
    source: 'history',
    extraction: segment ? 'changedSegment' : 'fullText',
  };
}

function isExpertStyleExpansion(
  session: HistoryLearningSource,
  raw: string,
  finalText: string,
): boolean {
  const stylePack = session.stylePack;
  if (!stylePack) return false;
  const tags = stylePack.tags ?? [];
  const expertPack =
    stylePack.id.startsWith('builtin.expert.') ||
    tags.some(tag => /agent brief|专家包|prompt 专家|visual prompt/i.test(tag));
  if (!expertPack) return false;
  const rawChars = Array.from(raw).length;
  const finalChars = Array.from(finalText).length;
  return finalChars > rawChars * 1.6 || finalChars - rawChars > 40;
}

export function extractChangedSegment(raw: string, finalText: string): ChangedSegment | null {
  const rawChars = Array.from(raw.trim());
  const finalChars = Array.from(finalText.trim());
  if (rawChars.length === 0 || finalChars.length === 0) return null;

  let prefix = 0;
  while (
    prefix < rawChars.length &&
    prefix < finalChars.length &&
    rawChars[prefix] === finalChars[prefix]
  ) {
    prefix += 1;
  }

  let rawEnd = rawChars.length;
  let finalEnd = finalChars.length;
  while (
    rawEnd > prefix &&
    finalEnd > prefix &&
    rawChars[rawEnd - 1] === finalChars[finalEnd - 1]
  ) {
    rawEnd -= 1;
    finalEnd -= 1;
  }

  while (
    prefix > 0 &&
    isAsciiTokenChar(rawChars[prefix - 1]) &&
    isAsciiTokenChar(finalChars[prefix - 1])
  ) {
    prefix -= 1;
  }
  while (rawEnd < rawChars.length && isAsciiTokenChar(rawChars[rawEnd])) {
    rawEnd += 1;
  }
  while (finalEnd < finalChars.length && isAsciiTokenChar(finalChars[finalEnd])) {
    finalEnd += 1;
  }

  const rawSegment = rawChars.slice(prefix, rawEnd).join('').trim();
  const finalSegment = finalChars.slice(prefix, finalEnd).join('').trim();
  if (!isUsefulLearningSegment(rawSegment) || !isUsefulLearningSegment(finalSegment)) {
    return null;
  }
  if (trimBoundaryPunctuation(rawSegment) === trimBoundaryPunctuation(finalSegment)) {
    return null;
  }
  return { raw: rawSegment, final: finalSegment };
}

function isUsefulLearningSegment(value: string): boolean {
  if (!value || value.length > 48 || value.includes('\n')) return false;
  return /[\p{Letter}\p{Number}]/u.test(value);
}

function isAsciiTokenChar(value: string | undefined): boolean {
  return Boolean(value && /[A-Za-z0-9_+-]/.test(value));
}

function trimBoundaryPunctuation(value: string): string {
  return value
    .replace(/^[^\p{Letter}\p{Number}]+/u, '')
    .replace(/[^\p{Letter}\p{Number}]+$/u, '')
    .trim();
}
