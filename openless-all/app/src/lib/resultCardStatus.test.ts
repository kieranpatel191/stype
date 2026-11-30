import { getResultCardStatusInfo } from './resultCardStatus.ts';
import type { InsertStatus } from './types';

function assert(condition: boolean, message: string) {
  if (!condition) throw new Error(message);
}

const expected: Record<InsertStatus, { titleKey: string; icon: string; tone: string }> = {
  inserted: { titleKey: 'resultCard.inserted', icon: 'check', tone: 'success' },
  pasteSent: { titleKey: 'resultCard.pasteSent', icon: 'check', tone: 'pending' },
  copiedFallback: { titleKey: 'resultCard.copiedFallback', icon: 'copy', tone: 'fallback' },
  failed: { titleKey: 'resultCard.failed', icon: 'info', tone: 'failed' },
};

for (const [status, info] of Object.entries(expected) as Array<[InsertStatus, typeof expected[InsertStatus]]>) {
  const actual = getResultCardStatusInfo(status);
  assert(actual.titleKey === info.titleKey, `${status} should use ${info.titleKey}`);
  assert(actual.icon === info.icon, `${status} should use ${info.icon} icon`);
  assert(actual.tone === info.tone, `${status} should use ${info.tone} tone`);
}

console.log('result card status helper ok');
