import type { OS } from '../components/WindowChrome';

export type CapsuleMessageKind = 'default' | 'processing' | 'error';

export interface CapsulePillMetrics {
  width: number;
  height: number;
  textWidth: number;
  boxSizing: 'border-box' | 'content-box';
}

export interface CapsuleHostMetrics {
  width: number;
  height: number;
  horizontalInset: number;
  bottomInset: number;
  badgeGap: number;
  boxSizing: 'border-box' | 'content-box';
}

export interface CapsuleMessageLayout {
  allowWrap: boolean;
  lineClamp: number;
}

export function getCapsulePillMetrics(os: OS): CapsulePillMetrics {
  if (os === 'win') {
    return { width: 196, height: 52, textWidth: 104, boxSizing: 'border-box' };
  }

  return { width: 236, height: 40, textWidth: 136, boxSizing: 'border-box' };
}

export function getCapsuleHostMetrics(
  os: OS,
  translationActive: boolean,
): CapsuleHostMetrics {
  if (os === 'win') {
    const horizontalInset = 12;
    const pill = getCapsulePillMetrics(os);
    return {
      width: pill.width + horizontalInset * 2,
      height: translationActive ? 118 : 84,
      horizontalInset,
      bottomInset: 12,
      badgeGap: 8,
      boxSizing: 'border-box',
    };
  }
  return {
    width: 560,
    height: 168,
    horizontalInset: 16,
    bottomInset: 26,
    badgeGap: 10,
    boxSizing: 'border-box',
  };
}

export function getCapsuleMessageLayout(
  os: OS,
  kind: CapsuleMessageKind,
): CapsuleMessageLayout {
  if (os === 'win' && (kind === 'error' || kind === 'processing')) {
    return { allowWrap: true, lineClamp: 2 };
  }

  return { allowWrap: false, lineClamp: 1 };
}
