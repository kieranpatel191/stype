import type { AppTab } from '../state/useAppState';

export const SIDEBAR_NAV_PREFS_KEY = 'stype.sidebar.navPrefs.v1';

export const ALL_SIDEBAR_TAB_IDS: readonly AppTab[] = [
  'overview',
  'history',
  'vocab',
  'style',
  'omniHub',
  'assistant',
  'styleMemory',
  'snippets',
  'translation',
  'selectionAsk',
  'readAloud',
  'screenshot',
  'localAsr',
];

export const DEFAULT_PINNED_TAB_IDS: readonly AppTab[] = [
  'overview',
  'history',
  'vocab',
  'style',
  'omniHub',
];

export interface SidebarNavPrefs {
  pinnedIds: AppTab[];
  secondaryExpanded: boolean;
}

const VALID_TAB_SET = new Set<string>(ALL_SIDEBAR_TAB_IDS);

export function sanitizePinnedIds(raw: unknown): AppTab[] {
  if (!Array.isArray(raw)) {
    return [...DEFAULT_PINNED_TAB_IDS];
  }
  const seen = new Set<AppTab>(['overview']);
  const out: AppTab[] = ['overview'];
  for (const item of raw) {
    if (typeof item === 'string' && VALID_TAB_SET.has(item)) {
      const tab = item as AppTab;
      if (!seen.has(tab)) {
        seen.add(tab);
        out.push(tab);
      }
    }
  }
  return out;
}

export function readSidebarNavPrefs(storage?: Pick<Storage, 'getItem'> | null): SidebarNavPrefs {
  const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : null);
  if (!store) {
    return { pinnedIds: [...DEFAULT_PINNED_TAB_IDS], secondaryExpanded: false };
  }
  try {
    const raw = store.getItem(SIDEBAR_NAV_PREFS_KEY);
    if (!raw) {
      return { pinnedIds: [...DEFAULT_PINNED_TAB_IDS], secondaryExpanded: false };
    }
    const parsed = JSON.parse(raw) as Partial<SidebarNavPrefs> | null;
    return {
      pinnedIds: sanitizePinnedIds(parsed?.pinnedIds),
      secondaryExpanded: Boolean(parsed?.secondaryExpanded),
    };
  } catch {
    return { pinnedIds: [...DEFAULT_PINNED_TAB_IDS], secondaryExpanded: false };
  }
}

export function saveSidebarNavPrefs(
  prefs: SidebarNavPrefs,
  storage?: Pick<Storage, 'setItem'> | null,
): void {
  const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : null);
  if (!store) return;
  try {
    store.setItem(
      SIDEBAR_NAV_PREFS_KEY,
      JSON.stringify({
        pinnedIds: sanitizePinnedIds(prefs.pinnedIds),
        secondaryExpanded: Boolean(prefs.secondaryExpanded),
      }),
    );
  } catch {
    // ignore storage quota errors
  }
}

export function splitSidebarNavItems<T extends { id: AppTab }>(
  items: readonly T[],
  pinnedIds: readonly AppTab[],
): { primary: T[]; secondary: T[] } {
  const byId = new Map<AppTab, T>();
  for (const item of items) {
    byId.set(item.id, item);
  }

  const normalizedPinned = sanitizePinnedIds(pinnedIds);
  const pinnedSet = new Set<AppTab>(normalizedPinned);
  const primary: T[] = [];
  for (const id of normalizedPinned) {
    const found = byId.get(id);
    if (found) primary.push(found);
  }

  const secondary: T[] = [];
  for (const id of ALL_SIDEBAR_TAB_IDS) {
    if (!pinnedSet.has(id)) {
      const found = byId.get(id);
      if (found) secondary.push(found);
    }
  }
  return { primary, secondary };
}

export function togglePinNavItem(prefs: SidebarNavPrefs, tabId: AppTab): SidebarNavPrefs {
  if (tabId === 'overview') return prefs;
  const current = sanitizePinnedIds(prefs.pinnedIds);
  const exists = current.includes(tabId);
  const nextPinned = exists ? current.filter(id => id !== tabId) : [...current, tabId];
  return {
    ...prefs,
    pinnedIds: nextPinned,
  };
}

export function movePinnedNavItem(
  prefs: SidebarNavPrefs,
  tabId: AppTab,
  direction: -1 | 1,
): SidebarNavPrefs {
  if (tabId === 'overview') return prefs;
  const current = sanitizePinnedIds(prefs.pinnedIds);
  const idx = current.indexOf(tabId);
  if (idx <= 0) return prefs;
  const targetIdx = idx + direction;
  // index 0 is reserved for 'overview'
  if (targetIdx < 1 || targetIdx >= current.length) return prefs;
  const next = [...current];
  const [moved] = next.splice(idx, 1);
  next.splice(targetIdx, 0, moved);
  return {
    ...prefs,
    pinnedIds: next,
  };
}

export function isDefaultPinnedLayout(pinnedIds: readonly AppTab[]): boolean {
  const normalized = sanitizePinnedIds(pinnedIds);
  if (normalized.length !== DEFAULT_PINNED_TAB_IDS.length) return false;
  return normalized.every((id, i) => id === DEFAULT_PINNED_TAB_IDS[i]);
}
