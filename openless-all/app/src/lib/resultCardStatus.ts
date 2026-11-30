import type { InsertStatus } from './types';

export type ResultCardTone = 'success' | 'pending' | 'fallback' | 'failed';

export interface ResultCardStatusInfo {
  titleKey: string;
  hintKey: string;
  icon: 'check' | 'copy' | 'info';
  tone: ResultCardTone;
}

const STATUS_INFO: Record<InsertStatus, ResultCardStatusInfo> = {
  inserted: {
    titleKey: 'resultCard.inserted',
    hintKey: 'resultCard.hintInserted',
    icon: 'check',
    tone: 'success',
  },
  pasteSent: {
    titleKey: 'resultCard.pasteSent',
    hintKey: 'resultCard.hintPasteSent',
    icon: 'check',
    tone: 'pending',
  },
  copiedFallback: {
    titleKey: 'resultCard.copiedFallback',
    hintKey: 'resultCard.hintCopiedFallback',
    icon: 'copy',
    tone: 'fallback',
  },
  failed: {
    titleKey: 'resultCard.failed',
    hintKey: 'resultCard.hintFailed',
    icon: 'info',
    tone: 'failed',
  },
};

export function getResultCardStatusInfo(status: InsertStatus): ResultCardStatusInfo {
  return STATUS_INFO[status] ?? STATUS_INFO.failed;
}
