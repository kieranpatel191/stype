import {
  ALL_SIDEBAR_TAB_IDS,
  DEFAULT_PINNED_TAB_IDS,
  isDefaultPinnedLayout,
  movePinnedNavItem,
  sanitizePinnedIds,
  splitSidebarNavItems,
  togglePinNavItem,
} from './navPrefs.ts';

function assert(cond: boolean, message: string) {
  if (!cond) throw new Error(message);
}

const sanitized = sanitizePinnedIds(['vocab', 'invalid_tab', 'vocab']);
assert(sanitized[0] === 'overview', 'overview is always locked first');
assert(sanitized.length === 2 && sanitized[1] === 'vocab', 'duplicates and invalid tabs are stripped');

const mockItems = ALL_SIDEBAR_TAB_IDS.map(id => ({ id }));
const initial = { pinnedIds: [...DEFAULT_PINNED_TAB_IDS], secondaryExpanded: false };
const split1 = splitSidebarNavItems(mockItems, initial.pinnedIds);
assert(split1.primary.length === 5, 'default primary has 5 items');
assert(split1.secondary.length === 7, 'default secondary has 7 items');
assert(isDefaultPinnedLayout(initial.pinnedIds), 'recognizes default layout');

const pinnedAssistant = togglePinNavItem(initial, 'assistant');
assert(pinnedAssistant.pinnedIds.includes('assistant'), 'pins secondary item into primary');
assert(!isDefaultPinnedLayout(pinnedAssistant.pinnedIds), 'detects customized layout');

const movedUp = movePinnedNavItem(pinnedAssistant, 'assistant', -1);
assert(
  movedUp.pinnedIds.indexOf('assistant') === pinnedAssistant.pinnedIds.indexOf('assistant') - 1,
  'reorders pinned item upward',
);

const tryMoveOverview = movePinnedNavItem(movedUp, 'overview', 1);
assert(tryMoveOverview.pinnedIds[0] === 'overview', 'overview stays locked at index 0');

const unpinned = togglePinNavItem(movedUp, 'assistant');
assert(!unpinned.pinnedIds.includes('assistant'), 'unpins item back to secondary');
