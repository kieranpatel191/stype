// FloatingShell.tsx — frosted outer frame + raised inner console.
// Sidebar lives INSIDE the console card. Footer icons sit on the frosted outer.
// Settings is no longer a sidebar tab — it opens as a centered modal sheet.
//
// Ported verbatim from design_handoff_openless/variants.jsx::FloatingShell.

import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, type ElementType } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from './Icon';
import { WindowChrome, detectOS, type OS } from './WindowChrome';
import { Overview } from '../pages/Overview';
import { GlobalUpdaterModals, useAutoUpdate } from './AutoUpdate';
import { ResultCard } from './ResultCard';
import type { VocabPrefillDraft } from '../lib/vocabPrefill';
// LocalAsr 不再作为主 nav tab——本地 ASR 模型管理已合并到 Settings → Advanced 中
// 通过 <LocalAsr embedded /> 渲染。这里之前的 import 与 NAV_BASE 条目都已移除。
import { APP_VERSION_LABEL, IS_BETA_BUILD } from '../lib/appVersion';
import {
  HOTKEY_MODE_MIGRATION_ACK_KEY,
  HOTKEY_MODE_MIGRATION_DEFERRED_KEY,
  shouldShowHotkeyModeMigrationPrompt,
} from '../lib/hotkeyMigration';
import { applyFontScale, readFontScale } from '../lib/fontScale';
import {
  confirmPendingSnippet,
  dismissPendingSnippet,
  getCredentials,
  inspectHotkeyConflicts,
  isTauri,
  listenDictationResultCard,
  listenSnippetConfirmation,
  listenSnippetConfirmationResolved,
  resolveHotkeyConflict,
} from '../lib/ipc';
import type {
  DictationResultCardPayload,
  HotkeyConflictItem,
  InsertStatus,
  SnippetConfirmationPayload,
  SnippetDraft,
} from '../lib/types';
import {
  PROVIDER_SETUP_PROMPT_DEFERRED_KEY,
  shouldShowProviderSetupPrompt,
} from '../lib/providerSetup';
import {
  DEFAULT_PINNED_TAB_IDS,
  isDefaultPinnedLayout,
  movePinnedNavItem,
  readSidebarNavPrefs,
  saveSidebarNavPrefs,
  splitSidebarNavItems,
  togglePinNavItem,
  type SidebarNavPrefs,
} from '../lib/navPrefs';
import { type SettingsSectionId } from '../pages/Settings';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { useAppState, type AppTab } from '../state/useAppState';

const SettingsModal = lazy(() => import('./SettingsModal').then(module => ({ default: module.SettingsModal })));
const OmniCommandHub = lazy(() => import('../pages/OmniCommandHub').then(module => ({ default: module.OmniCommandHub })));
const History = lazy(() => import('../pages/History').then(module => ({ default: module.History })));
const Snippets = lazy(() => import('../pages/Snippets').then(module => ({ default: module.Snippets })));
const Vocab = lazy(() => import('../pages/Vocab').then(module => ({ default: module.Vocab })));
const Style = lazy(() => import('../pages/Style').then(module => ({ default: module.Style })));
const StyleMemory = lazy(() => import('../pages/StyleMemory').then(module => ({ default: module.StyleMemory })));
const Translation = lazy(() => import('../pages/Translation').then(module => ({ default: module.Translation })));
const SelectionAsk = lazy(() => import('../pages/SelectionAsk').then(module => ({ default: module.SelectionAsk })));
const ReadAloud = lazy(() => import('../pages/ReadAloud').then(module => ({ default: module.ReadAloud })));
const Screenshot = lazy(() => import('../pages/Screenshot').then(module => ({ default: module.Screenshot })));
const LocalAsr = lazy(() => import('../pages/LocalAsr').then(module => ({ default: module.LocalAsr })));
const AssistantHub = lazy(() => import('../pages/AssistantHub').then(module => ({ default: module.AssistantHub })));
const NAVIGATE_OVERVIEW_EVENT = 'openless:navigate-overview';
const NAVIGATE_ASSISTANT_EVENT = 'openless:navigate-assistant';

interface NavItem {
  id: AppTab;
  name: string;
  icon: string;
  cmp: ElementType;
}

const NAV_BASE: Array<Omit<NavItem, 'name'>> = [
  { id: 'overview', icon: 'overview', cmp: Overview },
  { id: 'omniHub', icon: 'bolt', cmp: OmniCommandHub },
  { id: 'assistant', icon: 'assistant', cmp: AssistantHub },
  { id: 'history', icon: 'history', cmp: History },
  { id: 'snippets', icon: 'doc', cmp: Snippets },
  { id: 'vocab', icon: 'vocab', cmp: Vocab },
  { id: 'style', icon: 'style', cmp: Style },
  { id: 'styleMemory', icon: 'user', cmp: StyleMemory },
  { id: 'translation', icon: 'translate', cmp: Translation },
  { id: 'selectionAsk', icon: 'selectionAsk', cmp: SelectionAsk },
  { id: 'readAloud', icon: 'readAloud', cmp: ReadAloud },
  { id: 'screenshot', icon: 'screenshot', cmp: Screenshot },
  { id: 'localAsr', icon: 'mac', cmp: LocalAsr },
];

interface FloatingShellProps {
  os?: OS;
  initialTab?: AppTab;
  initialSettings?: boolean;
}

export function FloatingShell({ os: osProp, initialTab = 'overview', initialSettings = false }: FloatingShellProps) {
  const os = osProp ?? detectOS();
  return (
    <WindowChrome os={os} title="Stype" height="100%">
      <FloatingShellBody os={os} initialTab={initialTab} initialSettings={initialSettings} />
    </WindowChrome>
  );
}

function FloatingShellBody({ os, initialTab, initialSettings }: { os: OS; initialTab: AppTab; initialSettings: boolean }) {
  const { t } = useTranslation();
  const { prefs, refresh: refreshHotkeySettings } = useHotkeySettings();
  const autoUpdater = useAutoUpdate();
  const { currentTab, setCurrentTab, settingsOpen, setSettingsOpen } = useAppState(initialTab, initialSettings);
  const [settingsInitialSection, setSettingsInitialSection] = useState<SettingsSectionId | undefined>();
  const [providerPromptOpen, setProviderPromptOpen] = useState(false);
  const [hotkeyModePromptOpen, setHotkeyModePromptOpen] = useState(false);
  const [activeConflict, setActiveConflict] = useState<HotkeyConflictItem | null>(null);
  const [conflictBannerDismissed, setConflictBannerDismissed] = useState(false);
  const [conflictBusy, setConflictBusy] = useState(false);
  const [vocabPrefillDraft, setVocabPrefillDraft] = useState<VocabPrefillDraft | null>(null);
  const [snippetPrefillDraft, setSnippetPrefillDraft] = useState<SnippetDraft | null>(null);
  const [resultCard, setResultCard] = useState<DictationResultCardPayload | null>(null);
  const [snippetConfirmation, setSnippetConfirmation] = useState<SnippetConfirmationPayload | null>(null);
  const [assistantEntryKey, setAssistantEntryKey] = useState(0);

  // tab 切换的 cross-fade：旧页 blur+fade out（180ms），结束后挂载新页（走 ol-page-slide enter）。
  // displayTab 是实际渲染的 tab，currentTab 是用户点中的目标 tab。
  const [displayTab, setDisplayTab] = useState<AppTab>(initialTab);
  const [tabPhase, setTabPhase] = useState<'idle' | 'exiting'>('idle');
  useEffect(() => {
    if (currentTab === displayTab) return;
    setTabPhase('exiting');
    const id = window.setTimeout(() => {
      setDisplayTab(currentTab);
      setTabPhase('idle');
    }, 180);
    return () => window.clearTimeout(id);
  }, [currentTab, displayTab]);

  // 字体档位 — 启动时按 localStorage 应用一次；之后改动来自 Settings 的"个性化"section。
  useEffect(() => {
    applyFontScale(readFontScale());
  }, []);

  const NAV = useMemo<NavItem[]>(
    () => NAV_BASE.map(b => ({ ...b, name: t(`nav.${b.id}`) })),
    [t],
  );
  const Page = (NAV.find((n) => n.id === displayTab) ?? NAV[0]).cmp;

  // 主次折叠抽屉与用户自定义置顶导航状态
  const [navPrefs, setNavPrefs] = useState<SidebarNavPrefs>(() => readSidebarNavPrefs());
  const [editingNav, setEditingNav] = useState(false);

  const updateNavPrefs = (updater: (prev: SidebarNavPrefs) => SidebarNavPrefs) => {
    setNavPrefs(prev => {
      const next = updater(prev);
      saveSidebarNavPrefs(next);
      return next;
    });
  };

  const { primary: primaryNav, secondary: secondaryNav } = useMemo(
    () => splitSidebarNavItems(NAV, navPrefs.pinnedIds),
    [NAV, navPrefs.pinnedIds],
  );

  const currentInSecondary = useMemo(
    () => secondaryNav.some(item => item.id === currentTab),
    [secondaryNav, currentTab],
  );

  // 当通过其他入口跳转到次要功能时自动展开抽屉，确保当前选中项始终可见
  useEffect(() => {
    if (currentInSecondary && !navPrefs.secondaryExpanded) {
      updateNavPrefs(prev => ({ ...prev, secondaryExpanded: true }));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentInSecondary]);

  const drawerOpen = editingNav || navPrefs.secondaryExpanded;
  const navBtnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const navContainerRef = useRef<HTMLElement | null>(null);
  const [pillRect, setPillRect] = useState<{ top: number; height: number } | null>(null);
  useLayoutEffect(() => {
    const el = navBtnRefs.current[currentTab];
    const container = navContainerRef.current;
    if (!el || !container || (currentInSecondary && !drawerOpen)) {
      setPillRect(null);
      return;
    }
    const cRect = container.getBoundingClientRect();
    const eRect = el.getBoundingClientRect();
    if (eRect.height <= 0) {
      setPillRect(null);
      return;
    }
    setPillRect({
      top: eRect.top - cRect.top + container.scrollTop,
      height: eRect.height,
    });
  }, [currentTab, primaryNav, secondaryNav, drawerOpen, editingNav, currentInSecondary]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const credentials = await getCredentials();
      const promptDeferredValue = window.sessionStorage.getItem(PROVIDER_SETUP_PROMPT_DEFERRED_KEY);
      if (!cancelled && shouldShowProviderSetupPrompt(credentials, promptDeferredValue)) {
        setProviderPromptOpen(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    const acknowledgedValue = window.localStorage.getItem(HOTKEY_MODE_MIGRATION_ACK_KEY);
    const deferredValue = window.sessionStorage.getItem(HOTKEY_MODE_MIGRATION_DEFERRED_KEY);
    if (shouldShowHotkeyModeMigrationPrompt(acknowledgedValue, deferredValue)) {
      setHotkeyModePromptOpen(true);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void inspectHotkeyConflicts()
      .then(report => {
        if (cancelled) return;
        const unresolved = report.conflicts.find(c => c.severity !== 'resolved') ?? null;
        setActiveConflict(unresolved);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [prefs?.hotkey.trigger, prefs?.hotkey.mode, prefs?.exclusiveHotkeyTakeover]);

  // 之前监听的 NAVIGATE_LOCAL_ASR_EVENT 已无意义——「模型设置」独立 tab 已下线，
  // 模型管理 UI 现在通过 Settings → Advanced 的 <LocalAsr embedded /> 渲染，
  // 用户在 Settings 内即可一站式管理，无需跨页跳转。

  const rememberProviderPrompt = () => {
    window.sessionStorage.setItem(PROVIDER_SETUP_PROMPT_DEFERRED_KEY, '1');
    setProviderPromptOpen(false);
  };

  const deferHotkeyModePrompt = () => {
    window.sessionStorage.setItem(HOTKEY_MODE_MIGRATION_DEFERRED_KEY, '1');
    setHotkeyModePromptOpen(false);
  };

  const openSettings = (section?: SettingsSectionId) => {
    setSettingsInitialSection(section);
    setSettingsOpen(true);
  };

  // 托盘双击 / 托盘面板「设置」→ 直接打开设置弹窗(Rust 与 panel webview emit main:open-settings)。
  useEffect(() => {
    if (!isTauri) return undefined;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        const handleSettings = await listen('main:open-settings', () => openSettings());
        const handleLocalAsr = await listen('main:open-local-asr', () => {
          setSettingsOpen(false);
          setCurrentTab('localAsr');
        });
        const combined = () => {
          handleSettings();
          handleLocalAsr();
        };
        if (cancelled) combined();
        else unlisten = combined;
      } catch (error) {
        console.warn('[shell] open-settings listener failed', error);
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
    // openSettings 仅用 useState setter,引用稳定,依赖留空。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ⌘, 打开设置页面
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey && e.key === ',') {
        e.preventDefault();
        openSettings();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, []);

  const openProviderSettings = () => {
    rememberProviderPrompt();
    openSettings('providers');
  };

  const navigateFromOverview = (tab: AppTab) => {
    if (tab === 'assistant') setAssistantEntryKey(key => key + 1);
    setCurrentTab(tab);
  };

  useEffect(() => {
    const onNavigateOverview = () => {
      setCurrentTab('overview');
      setSettingsInitialSection(undefined);
      setSettingsOpen(false);
    };
    window.addEventListener(NAVIGATE_OVERVIEW_EVENT, onNavigateOverview);
    return () => window.removeEventListener(NAVIGATE_OVERVIEW_EVENT, onNavigateOverview);
  }, [setCurrentTab, setSettingsOpen]);

  useEffect(() => {
    const goAssistant = () => {
      setAssistantEntryKey(key => key + 1);
      setCurrentTab('assistant');
      setSettingsInitialSection(undefined);
      setSettingsOpen(false);
    };
    window.addEventListener(NAVIGATE_ASSISTANT_EVENT, goAssistant);
    if (!isTauri) {
      return () => window.removeEventListener(NAVIGATE_ASSISTANT_EVENT, goAssistant);
    }
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        const handle = await listen(NAVIGATE_ASSISTANT_EVENT, goAssistant);
        if (disposed) handle();
        else cleanup = handle;
      } catch (error) {
        console.warn('[shell] navigate-assistant listener failed', error);
      }
    })();
    return () => {
      disposed = true;
      cleanup?.();
      window.removeEventListener(NAVIGATE_ASSISTANT_EVENT, goAssistant);
    };
  }, [setCurrentTab, setSettingsOpen]);

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenDictationResultCard(payload => {
      setResultCard(payload);
    }).then(unlisten => {
      if (disposed) {
        unlisten();
      } else {
        cleanup = unlisten;
      }
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenSnippetConfirmation(payload => {
      setSnippetConfirmation(payload);
    }).then(unlisten => {
      if (disposed) {
        unlisten();
      } else {
        cleanup = unlisten;
      }
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenSnippetConfirmationResolved(payload => {
      setSnippetConfirmation(current => current?.id === payload.id ? null : current);
    }).then(unlisten => {
      if (disposed) {
        unlisten();
      } else {
        cleanup = unlisten;
      }
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  useEffect(() => {
    if (!resultCard) return;
    const id = window.setTimeout(() => setResultCard(null), 4200);
    return () => window.clearTimeout(id);
  }, [resultCard]);

  const openHotkeyRecordingSettings = () => {
    window.localStorage.setItem(HOTKEY_MODE_MIGRATION_ACK_KEY, '1');
    setHotkeyModePromptOpen(false);
    openSettings('recording');
  };

  return (
    <div style={{ flex: 1, position: 'relative', display: 'flex', flexDirection: 'column', minHeight: 0, paddingTop: os === 'mac' ? 28 : 0 }}>

      {/* Main shell — flush with the frosted backplate (no separate float). */}
      <div
        style={{
          flex: 1, minHeight: 0,
          display: 'flex',
          background: 'transparent',
          overflow: 'hidden',
          position: 'relative',
          zIndex: 1,
        }}>

        {/* Sidebar — Apple Pure Daylight 原生极简侧栏：上方「常用」+ 下方「更多功能」折叠抽屉 + 自定义置顶/排序 */}
        <aside
          style={{
            width: 198,
            flexShrink: 0,
            display: 'flex', flexDirection: 'column',
            background: 'transparent',
            padding: '10px 10px 8px',
            minHeight: 0,
          }}>

          {/* brand */}
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '2px 8px 14px' }}>
            <img
              src="AppIcon.png"
              alt="Stype"
              style={{ width: 20, height: 20, borderRadius: 5, boxShadow: 'var(--ol-shadow-sm)' }} />

            <div style={{ fontSize: 13, fontWeight: 500, letterSpacing: '-0.01em', color: 'var(--ol-ink)' }}>Stype</div>
          </div>

          <nav
            ref={el => { navContainerRef.current = el; }}
            className="ol-noscrollbar"
            style={{ position: 'relative', display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, overflowY: 'auto' }}
          >
            {pillRect && !editingNav && (
              <div
                aria-hidden
                style={{
                  position: 'absolute',
                  left: 0,
                  right: 0,
                  top: pillRect.top,
                  height: pillRect.height,
                  background: 'var(--ol-surface)',
                  borderRadius: 7,
                  boxShadow: 'var(--ol-shadow-sm)',
                  transition: 'top 0.28s var(--ol-motion-spring), height 0.28s var(--ol-motion-spring)',
                  pointerEvents: 'none',
                  zIndex: 0,
                }}
              />
            )}

            {/* Primary Group Header + Edit / Done / Reset */}
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '0 8px 5px', fontSize: 11, color: 'var(--ol-ink-4)' }}>
              <span>{t('nav.groupPrimary')}</span>
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                {editingNav && !isDefaultPinnedLayout(navPrefs.pinnedIds) && (
                  <button
                    type="button"
                    onClick={() => updateNavPrefs(prev => ({ ...prev, pinnedIds: [...DEFAULT_PINNED_TAB_IDS] }))}
                    style={{
                      fontSize: 10.5,
                      color: 'var(--ol-ink-4)',
                      padding: '1px 4px',
                      borderRadius: 4,
                      cursor: 'pointer',
                    }}
                  >
                    {t('nav.resetNav')}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setEditingNav(v => !v)}
                  style={{
                    fontSize: 11,
                    fontWeight: editingNav ? 500 : 400,
                    color: editingNav ? 'var(--ol-accent-text)' : 'var(--ol-ink-4)',
                    background: editingNav ? 'var(--ol-blue-soft)' : 'transparent',
                    padding: editingNav ? '1px 6px' : '1px 4px',
                    borderRadius: 4,
                    cursor: 'pointer',
                  }}
                >
                  {editingNav ? t('nav.doneEdit') : t('nav.editNav')}
                </button>
              </div>
            </div>

            {/* Primary Pinned Nav Items */}
            <div style={{ display: 'flex', flexDirection: 'column', gap: 1 }}>
              {primaryNav.map((n, idx) => {
                const active = currentTab === n.id;
                const isFixedOverview = n.id === 'overview';
                return (
                  <div
                    key={n.id}
                    style={{
                      position: 'relative',
                      zIndex: 1,
                      display: 'flex',
                      alignItems: 'center',
                      borderRadius: 7,
                      background: editingNav && active ? 'var(--ol-surface)' : 'transparent',
                      boxShadow: editingNav && active ? 'var(--ol-shadow-sm)' : 'none',
                    }}
                  >
                    <button
                      ref={el => { navBtnRefs.current[n.id] = el; }}
                      type="button"
                      onClick={() => setCurrentTab(n.id)}
                      className={active ? 'ol-nav-btn ol-nav-btn-active' : 'ol-nav-btn'}
                      style={{
                        flex: 1,
                        minWidth: 0,
                        height: 30,
                        display: 'flex',
                        alignItems: 'center',
                        gap: 9,
                        padding: '0 9px',
                        borderRadius: 7,
                        border: 0,
                        background: 'transparent',
                        fontFamily: 'inherit',
                        fontSize: 12.5,
                        letterSpacing: '-0.005em',
                        cursor: 'pointer',
                        textAlign: 'left',
                      }}
                    >
                      <Icon name={n.icon} size={14} />
                      <span style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        {n.name}
                      </span>
                      {!editingNav && active && (
                        <span
                          aria-hidden="true"
                          style={{
                            width: 4.5,
                            height: 4.5,
                            borderRadius: '50%',
                            background: 'var(--ol-blue)',
                            flexShrink: 0,
                          }}
                        />
                      )}
                    </button>

                    {editingNav && (
                      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 2, paddingRight: 6, flexShrink: 0 }}>
                        {isFixedOverview ? (
                          <span style={{ fontSize: 10, color: 'var(--ol-ink-4)', padding: '0 3px' }}>
                            {t('nav.pinnedFixed')}
                          </span>
                        ) : (
                          <>
                            <button
                              type="button"
                              aria-label={t('nav.moveUp')}
                              title={t('nav.moveUp')}
                              disabled={idx <= 1}
                              onClick={() => updateNavPrefs(prev => movePinnedNavItem(prev, n.id, -1))}
                              style={{
                                width: 16,
                                height: 18,
                                fontSize: 10,
                                color: idx <= 1 ? 'var(--ol-ink-5)' : 'var(--ol-ink-3)',
                                cursor: idx <= 1 ? 'default' : 'pointer',
                              }}
                            >
                              ↑
                            </button>
                            <button
                              type="button"
                              aria-label={t('nav.moveDown')}
                              title={t('nav.moveDown')}
                              disabled={idx >= primaryNav.length - 1}
                              onClick={() => updateNavPrefs(prev => movePinnedNavItem(prev, n.id, 1))}
                              style={{
                                width: 16,
                                height: 18,
                                fontSize: 10,
                                color: idx >= primaryNav.length - 1 ? 'var(--ol-ink-5)' : 'var(--ol-ink-3)',
                                cursor: idx >= primaryNav.length - 1 ? 'default' : 'pointer',
                              }}
                            >
                              ↓
                            </button>
                            <button
                              type="button"
                              onClick={() => updateNavPrefs(prev => togglePinNavItem(prev, n.id))}
                              style={{
                                fontSize: 10,
                                color: 'var(--ol-accent-text)',
                                background: 'var(--ol-blue-soft)',
                                padding: '1px 5px',
                                borderRadius: 4,
                                cursor: 'pointer',
                              }}
                            >
                              {t('nav.unpinItem')}
                            </button>
                          </>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>

            {/* Collapsible Secondary Drawer */}
            {secondaryNav.length > 0 && (
              <>
                <div style={{ height: 0.5, background: 'var(--ol-line)', margin: '10px 8px 8px', flexShrink: 0 }} />

                <button
                  type="button"
                  aria-expanded={drawerOpen}
                  onClick={() => {
                    if (editingNav) return;
                    updateNavPrefs(prev => ({ ...prev, secondaryExpanded: !prev.secondaryExpanded }));
                  }}
                  style={{
                    height: 26,
                    padding: '0 8px',
                    borderRadius: 6,
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    fontSize: 11.5,
                    fontWeight: 400,
                    color: 'var(--ol-ink-3)',
                    cursor: editingNav ? 'default' : 'pointer',
                    flexShrink: 0,
                  }}
                >
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                    <span
                      aria-hidden="true"
                      style={{
                        display: 'inline-flex',
                        transform: drawerOpen ? 'rotate(90deg)' : 'rotate(0deg)',
                        transition: 'transform 0.18s var(--ol-motion-quick)',
                        color: 'var(--ol-ink-4)',
                      }}
                    >
                      <Icon name="chevRight" size={11} />
                    </span>
                    <span>{t('nav.groupMore')}</span>
                  </span>
                  <span style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', fontVariantNumeric: 'tabular-nums' }}>
                    {secondaryNav.length}
                  </span>
                </button>

                <div
                  style={{
                    display: 'grid',
                    gridTemplateRows: drawerOpen ? '1fr' : '0fr',
                    transition: 'grid-template-rows 0.2s var(--ol-motion-soft)',
                  }}
                  aria-hidden={!drawerOpen}
                >
                  <div style={{ overflow: 'hidden', minHeight: 0 }}>
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 1, paddingTop: 3 }}>
                      {secondaryNav.map(n => {
                        const active = currentTab === n.id;
                        return (
                          <div
                            key={n.id}
                            style={{
                              position: 'relative',
                              zIndex: 1,
                              display: 'flex',
                              alignItems: 'center',
                              borderRadius: 7,
                              background: editingNav && active ? 'var(--ol-surface)' : 'transparent',
                            }}
                          >
                            <button
                              ref={el => { navBtnRefs.current[n.id] = el; }}
                              type="button"
                              onClick={() => setCurrentTab(n.id)}
                              className={active ? 'ol-nav-btn ol-nav-btn-active' : 'ol-nav-btn'}
                              style={{
                                flex: 1,
                                minWidth: 0,
                                height: 28,
                                display: 'flex',
                                alignItems: 'center',
                                gap: 9,
                                padding: '0 9px',
                                borderRadius: 7,
                                border: 0,
                                background: 'transparent',
                                fontFamily: 'inherit',
                                fontSize: 12,
                                letterSpacing: '-0.005em',
                                cursor: 'pointer',
                                textAlign: 'left',
                              }}
                            >
                              <Icon name={n.icon} size={13.5} />
                              <span style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                                {n.name}
                              </span>
                              {!editingNav && active && (
                                <span
                                  aria-hidden="true"
                                  style={{
                                    width: 4.5,
                                    height: 4.5,
                                    borderRadius: '50%',
                                    background: 'var(--ol-blue)',
                                    flexShrink: 0,
                                  }}
                                />
                              )}
                            </button>

                            {editingNav && (
                              <button
                                type="button"
                                onClick={() => updateNavPrefs(prev => togglePinNavItem(prev, n.id))}
                                style={{
                                  marginRight: 6,
                                  fontSize: 10,
                                  color: 'var(--ol-ink-3)',
                                  background: 'var(--ol-line-soft)',
                                  padding: '1px 6px',
                                  borderRadius: 4,
                                  cursor: 'pointer',
                                  flexShrink: 0,
                                }}
                              >
                                {t('nav.pinItem')}
                              </button>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                </div>
              </>
            )}
          </nav>
        </aside>

        {/* Main Pure White Canvas */}
        <div style={{ flex: 1, minWidth: 0, padding: '4px 10px 4px 0', display: 'flex' }}>
          <main
            style={{
              flex: 1, minWidth: 0,
              overflow: 'hidden',
              background: 'var(--ol-surface)',
              borderRadius: 'var(--ol-window-console-radius)',
              border: '0.5px solid var(--ol-line)',
              boxShadow: 'var(--ol-shadow-soft)',
              display: 'flex',
              flexDirection: 'column',
            }}
          >
            {/* key={displayTab} 让每次切换重挂这棵子树 → ol-page-slide keyframe 重新触发。
                旧 tab 退出时不立刻 unmount，而是先播 ol-page-fadeout（blur+淡出），
                180ms 后再切到新 tab 并播入场动画。详见 displayTab/tabPhase 的 effect。
                padding + overflow:auto 直接挂在这棵 wrapper 上：
                  - 自然高度的页（Overview / Vocab / Style）—— 整页内容超出时 wrapper 出现滚动条
                  - 用 height:100% 撑满的页（History 左右双列）—— 100% 能解析到 wrapper 的固定高度，
                    两列内部各自的 overflow:auto 才能独立滚动 */}
            <div
              key={displayTab}
              // issue #243：所有 tab 都允许 overflow:auto，让窗口被压缩 / 文案
              //   变长时仍可触达底部内容（Codex P1：之前 overview 用 hidden
              //   会让缩窗后 Recent 卡彻底不可见）。
              //   - Overview 借 Overview.tsx 内部 flex 把底部行 grow 到撑满，
              //     正常尺寸下内容刚好占满 → 浏览器自动不显示 scrollbar；
              //     真挤不下了才 fallback 出细滚动条。
              //   - 其他 tab 同样走细滚动条。
              className="ol-thinscroll"
              style={{
                flex: 1, minHeight: 0,
                overflow: 'auto',
                padding: '24px 28px 32px',
                // position:relative 让页面里的"已保存"toast 用 absolute top:16 right:16
                // 锚到这块控制台卡的右上角，而不是横在页头变成长横幅。
                position: 'relative',
                // 苹果"spring out"风格的曲线：开始快、收尾顺滑，符合人体直觉
                animation: tabPhase === 'exiting'
                  ? 'ol-page-fadeout 0.18s var(--ol-motion-soft) forwards'
                  : 'ol-page-slide 0.34s var(--ol-motion-spring) both',
                willChange: 'opacity, transform, filter',
                display: 'flex',
                flexDirection: 'column',
              }}
            >
              {activeConflict && !conflictBannerDismissed && displayTab !== 'omniHub' && (
                <div
                  style={{
                    marginBottom: 14,
                    padding: '10px 14px',
                    borderRadius: 'var(--ol-r-md)',
                    background: 'var(--ol-warn-soft)',
                    border: '0.5px solid rgba(217, 119, 6, 0.38)',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: 12,
                    flexWrap: 'wrap',
                  }}
                >
                  <div style={{ minWidth: 220, flex: 1 }}>
                    <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-warn)' }}>
                      {t('v2.omniHub.bannerConflictTitle', {
                        app: activeConflict.appName,
                        shortcut: activeConflict.shortcutLabel,
                      })}
                    </div>
                    <div style={{ fontSize: 11.5, color: 'var(--ol-ink-2)', marginTop: 2 }}>
                      {t('v2.omniHub.bannerConflictDesc')}
                    </div>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                    {activeConflict.canTakeover && (
                      <button
                        type="button"
                        disabled={conflictBusy}
                        onClick={async () => {
                          setConflictBusy(true);
                          try {
                            await resolveHotkeyConflict('takeover', {
                              conflictId: activeConflict.id,
                              enableOmniMode: true,
                            });
                            await refreshHotkeySettings();
                            setActiveConflict(null);
                          } finally {
                            setConflictBusy(false);
                          }
                        }}
                        style={{
                          padding: '6px 12px',
                          borderRadius: 'var(--ol-r-sm)',
                          border: 0,
                          background: 'var(--ol-blue)',
                          color: 'var(--ol-white)',
                          fontSize: 12,
                          fontWeight: 600,
                          fontFamily: 'inherit',
                          cursor: 'default',
                        }}
                      >
                        {t('v2.omniHub.bannerTakeoverBtn')}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => setCurrentTab('omniHub')}
                      style={{
                        padding: '6px 11px',
                        borderRadius: 'var(--ol-r-sm)',
                        border: '0.5px solid var(--ol-line-strong)',
                        background: 'var(--ol-surface)',
                        color: 'var(--ol-ink)',
                        fontSize: 12,
                        fontWeight: 550,
                        fontFamily: 'inherit',
                        cursor: 'default',
                      }}
                    >
                      {t('v2.omniHub.bannerManageBtn')}
                    </button>
                    <button
                      type="button"
                      onClick={() => setConflictBannerDismissed(true)}
                      aria-label={t('common.close')}
                      style={{
                        padding: 4,
                        border: 0,
                        background: 'transparent',
                        color: 'var(--ol-ink-3)',
                        cursor: 'default',
                      }}
                    >
                      <Icon name="x" size={14} />
                    </button>
                  </div>
                </div>
              )}
              <Suspense fallback={<PageLoading label={t('common.loading')} />}>
                {displayTab === 'overview' ? (
                  <Overview
                    onOpenHistory={() => setCurrentTab('history')}
                    onOpenSettings={openSettings}
                    onNavigate={navigateFromOverview}
                  />
                ) : displayTab === 'omniHub' ? (
                  <OmniCommandHub onOpenSettings={openSettings} onNavigate={setCurrentTab} />
                ) : displayTab === 'history' ? (
                  <History
                    onLearnFromHistory={draft => {
                      setVocabPrefillDraft(draft);
                      setCurrentTab('vocab');
                    }}
                    onCreateSnippetDraft={draft => {
                      setSnippetPrefillDraft(draft);
                      setCurrentTab('snippets');
                    }}
                    onOpenTranslation={() => setCurrentTab('translation')}
                    onOpenStyleMemory={() => setCurrentTab('styleMemory')}
                  />
                ) : displayTab === 'vocab' ? (
                  <Vocab
                    prefillDraft={vocabPrefillDraft}
                    onPrefillConsumed={() => setVocabPrefillDraft(null)}
                  />
                ) : displayTab === 'snippets' ? (
                  <Snippets
                    prefillDraft={snippetPrefillDraft}
                    onPrefillConsumed={() => setSnippetPrefillDraft(null)}
                  />
                ) : displayTab === 'styleMemory' ? (
                  <StyleMemory onNavigate={tab => setCurrentTab(tab)} />
                ) : displayTab === 'assistant' ? (
                  <AssistantHub initialTab="chat" resetTabKey={assistantEntryKey} />
                ) : (
                  <Page />
                )}
              </Suspense>
            </div>
        </main>
      </div>
      {resultCard && <ResultCard payload={resultCard} onDismiss={() => setResultCard(null)} />}
      {snippetConfirmation && (
        <SnippetConfirmationCard
          payload={snippetConfirmation}
          onDismiss={() => setSnippetConfirmation(null)}
        />
      )}
      </div>

      {/* Footer — 透明地坐在外层磨砂底板上，跟 sidebar 同一片磨砂玻璃 */}
      <div
        style={{
          flexShrink: 0,
          height: 44,
          display: 'flex', alignItems: 'center',
          padding: '0 24px',
          gap: 4,
          fontSize: 11,
          color: 'var(--ol-ink-4)',
          position: 'relative',
          zIndex: 2,
        }}>

        <div style={{ flex: 1 }} />

        {IS_BETA_BUILD && (
          <span style={{
            display: 'inline-block',
            padding: '2px 8px',
            fontSize: 10,
            fontWeight: 600,
            letterSpacing: '0.04em',
            textTransform: 'uppercase',
            color: 'var(--ol-accent-text)',
            background: 'var(--ol-blue-soft)',
            borderRadius: 999,
            marginRight: 8,
          }}>{t('shell.betaTag')}</span>
        )}

        {(autoUpdater.status === 'available' ||
          autoUpdater.status === 'readonlyFallback' ||
          autoUpdater.status === 'downloading' ||
          autoUpdater.status === 'verifying' ||
          autoUpdater.status === 'installing' ||
          autoUpdater.status === 'downloaded') && (
          <button
            type="button"
            onClick={autoUpdater.openDialog}
            style={{
              padding: '3px 10px',
              fontSize: 11,
              fontWeight: 600,
              border: 0,
              borderRadius: 999,
              fontFamily: 'var(--ol-font-sans)',
              background:
                autoUpdater.status === 'downloaded'
                  ? 'rgba(22, 163, 74, 0.14)'
                  : 'rgba(200, 107, 75, 0.13)',
              color: autoUpdater.status === 'downloaded' ? 'var(--ol-ok)' : '#B45335',
              cursor: 'pointer',
              marginRight: 8,
            }}
          >
            {autoUpdater.status === 'downloaded'
              ? t('settings.about.updateDialog.footerReadyPill')
              : autoUpdater.status === 'downloading' ||
                  autoUpdater.status === 'verifying' ||
                  autoUpdater.status === 'installing'
                ? t('settings.about.updateDialog.footerDownloadingPill', {
                    progress: autoUpdater.progress ?? 0,
                  })
                : t('settings.about.updateDialog.footerAvailablePill', {
                    version: autoUpdater.version,
                  })}
          </button>
        )}

        <button
          type="button"
          onClick={() => void autoUpdater.checkForUpdates()}
          disabled={autoUpdater.checking || autoUpdater.busy}
          title={t('settings.about.checkUpdateBtn')}
          style={{
            border: 0,
            background: 'transparent',
            padding: 0,
            color: 'inherit',
            font: 'inherit',
            fontFamily: 'var(--ol-font-sans)',
            marginRight: 12,
            cursor: autoUpdater.checking || autoUpdater.busy ? 'default' : 'pointer',
          }}
        >
          {autoUpdater.checking
            ? t('settings.about.checkingUpdate')
            : t('shell.footer.version', { version: APP_VERSION_LABEL })}
        </button>
        <div style={{ marginRight: 12 }}>
          <FooterIcon name="settings" tip={t('shell.footer.settings')} active={settingsOpen} onClick={() => openSettings()} />
        </div>
      </div>

      <GlobalUpdaterModals />

      {/* Settings modal — rendered inside this window */}
      {settingsOpen && (
        <Suspense fallback={<ModalLoading label={t('common.loading')} />}>
          <SettingsModal
            key={settingsInitialSection ?? 'default'}
            os={os}
            initialSettingsSection={settingsInitialSection}
            onClose={() => setSettingsOpen(false)}
          />
        </Suspense>
      )}

      {providerPromptOpen ? (
        <ProviderSetupPrompt
          onLater={rememberProviderPrompt}
          onOpenSettings={openProviderSettings}
        />
      ) : hotkeyModePromptOpen ? (
        <HotkeyModeMigrationPrompt
          onLater={deferHotkeyModePrompt}
          onOpenSettings={openHotkeyRecordingSettings}
        />
      ) : null}

      {/* tab 切换 + provider prompt + footer popover 公用的入场关键帧 */}
      <style>{`
        /* nav 三段视觉层次：
             基础态  → ink-3（中灰文字 + 透明底）
             hover  → ink（深色文字 + 浅灰底）  ← 让"翻译"等字词在悬停时高亮，跟基础/选中都拉开差距
             选中  → ink（深色文字 + 白色 pill 底，由 absolute pill 提供）
           inline color/fontWeight 留给 active 项写最高优先级；非 active 走 class，
           这样 :hover 能正确覆盖（CSS 不能盖 inline style）。 */
        .ol-nav-btn {
          color: var(--ol-ink-2);
          font-weight: 400;
        }
        .ol-nav-btn.ol-nav-btn-active {
          color: var(--ol-ink);
          font-weight: 500;
        }
        .ol-nav-btn:not(.ol-nav-btn-active):hover {
          background: var(--ol-line-soft);
          color: var(--ol-ink);
        }
        @keyframes ol-page-slide {
          from { opacity: 0; transform: translate3d(10px, 0, 0) scale(.996); filter: blur(6px); }
          to   { opacity: 1; transform: translate3d(0, 0, 0) scale(1); filter: blur(0); }
        }
        @keyframes ol-page-fadeout {
          from { opacity: 1; filter: blur(0); }
          to   { opacity: .16; filter: blur(8px); }
        }
        @keyframes ol-prompt-fade {
          from { opacity: 0; backdrop-filter: blur(0); -webkit-backdrop-filter: blur(0); }
          to   { opacity: 1; backdrop-filter: blur(6px); -webkit-backdrop-filter: blur(6px); }
        }
        @keyframes ol-prompt-pop {
          from { opacity: 0; transform: translateY(6px) scale(.97); filter: blur(6px); }
          to   { opacity: 1; transform: translateY(0) scale(1); filter: blur(0); }
        }
      `}</style>
    </div>
  );
}

function SnippetConfirmationCard({
  payload,
  onDismiss,
}: {
  payload: SnippetConfirmationPayload;
  onDismiss: () => void;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const snippetKind = payload.snippet.id.startsWith('builtin.agent.')
    ? t('snippets.confirmCard.agentCommand')
    : t('snippets.confirmCard.snippetKind');

  const onInsert = async () => {
    if (busy) return;
    setBusy(true);
    setStatus(null);
    setFailed(false);
    try {
      const insertStatus: InsertStatus = await confirmPendingSnippet(payload.id);
      setStatus(t(`snippets.insertStatus.${insertStatus}`));
      setFailed(insertStatus === 'failed');
      if (insertStatus !== 'failed') {
        window.setTimeout(onDismiss, 900);
      }
    } catch (error) {
      setFailed(true);
      setStatus(t('snippets.confirmCard.insertFailed', { err: error instanceof Error ? error.message : String(error) }));
    } finally {
      setBusy(false);
    }
  };

  const onExit = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await dismissPendingSnippet(payload.id);
    } catch (error) {
      console.warn('[snippets] dismiss pending snippet failed', error);
    } finally {
      setBusy(false);
      onDismiss();
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'ArrowRight' || event.key === 'Enter') {
        event.preventDefault();
        void onInsert();
      } else if (event.key === 'ArrowLeft' || event.key === 'Escape') {
        event.preventDefault();
        void onExit();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  });

  return (
    <div
      role="dialog"
      aria-label={t('snippets.confirmCard.title')}
      style={{
        position: 'absolute',
        right: 16,
        bottom: 16,
        width: 'min(326px, calc(100% - 32px))',
        zIndex: 34,
        border: '0.5px solid var(--ol-line-strong)',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-glass-bg-strong)',
        boxShadow: 'var(--ol-shadow-lg)',
        color: 'var(--ol-ink)',
        overflow: 'hidden',
        backdropFilter: 'blur(18px)',
      }}
    >
      <div style={{ padding: '10px 11px 8px', borderBottom: '0.5px solid var(--ol-line)' }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
          <span
            style={{
              width: 20,
              height: 20,
              borderRadius: 7,
              background: 'var(--ol-blue-soft)',
              color: 'var(--ol-blue)',
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              flexShrink: 0,
            }}
          >
            <Icon name="doc" size={13} />
          </span>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {t('snippets.confirmCard.title')}
            </div>
            <div style={{ marginTop: 2, fontSize: 11.2, color: 'var(--ol-ink-4)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {snippetKind} · {payload.snippet.name}
            </div>
          </div>
          <button
            type="button"
            onClick={() => void onExit()}
            aria-label={t('snippets.confirmCard.exit')}
            title={t('snippets.confirmCard.exitHint')}
            disabled={busy}
            style={snippetIconButtonStyle('ghost')}
          >
            <Icon name="x" size={14} />
          </button>
        </div>
      </div>
      <div style={{ padding: '9px 11px 10px', fontSize: 11.6, color: 'var(--ol-ink-3)', lineHeight: 1.5 }}>
        <MetaLine label={t('snippets.confirmCard.type')} value={snippetKind} />
        <MetaLine label={t('snippets.confirmCard.trigger')} value={payload.triggerPhrase || '-'} />
        <MetaLine label={t('snippets.confirmCard.snippet')} value={payload.snippet.name} />
        <MetaLine label={t('snippets.confirmCard.raw')} value={payload.rawPreview || t('history.rawEmpty')} />
        <div style={{ marginTop: 7, color: 'var(--ol-ink-4)' }}>
          {t('snippets.confirmCard.preview')}
        </div>
        <div
          style={{
            marginTop: 3,
            padding: '7px 8px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-line-soft)',
            color: 'var(--ol-ink-2)',
            maxHeight: 58,
            overflow: 'hidden',
            whiteSpace: 'pre-wrap',
            display: '-webkit-box',
            WebkitBoxOrient: 'vertical',
            WebkitLineClamp: 2,
          }}
        >
          {payload.snippet.body}
        </div>
        {status && (
          <div
            role={failed ? 'alert' : 'status'}
            style={{ marginTop: 8, color: failed ? 'var(--ol-err)' : 'var(--ol-ok)', fontSize: 11.5 }}
          >
            {status}
          </div>
        )}
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 9 }}>
          <span style={{ flex: 1, minWidth: 0, color: 'var(--ol-ink-4)', fontSize: 11 }}>
            {t('snippets.confirmCard.keysHint')}
          </span>
          <button
            type="button"
            onClick={() => void onExit()}
            style={snippetIconButtonStyle('ghost')}
            disabled={busy}
            aria-label={t('snippets.confirmCard.exit')}
            title={t('snippets.confirmCard.exitHint')}
          >
            <Icon name="chevLeft" size={15} />
          </button>
          <button
            type="button"
            onClick={() => void onInsert()}
            style={snippetIconButtonStyle('primary')}
            disabled={busy}
            aria-label={t('snippets.confirmCard.insert')}
            title={t('snippets.confirmCard.insertHint')}
          >
            <Icon name="check" size={15} />
          </button>
        </div>
      </div>
    </div>
  );
}

function MetaLine({ label, value }: { label: string; value: string }) {
  return (
    <div style={{ display: 'grid', gridTemplateColumns: '58px minmax(0, 1fr)', gap: 8, marginBottom: 4 }}>
      <span style={{ color: 'var(--ol-ink-4)' }}>{label}</span>
      <span style={{ color: 'var(--ol-ink-2)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{value}</span>
    </div>
  );
}

function snippetIconButtonStyle(variant: 'ghost' | 'primary') {
  return {
    width: 28,
    height: 28,
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    borderRadius: 7,
    border: variant === 'primary' ? '0.5px solid transparent' : '0.5px solid var(--ol-line)',
    background: variant === 'primary' ? 'var(--ol-blue)' : 'var(--ol-surface)',
    color: variant === 'primary' ? 'var(--ol-white)' : 'var(--ol-ink-3)',
    font: 'inherit',
    cursor: 'default',
  } as const;
}

function PageLoading({ label }: { label: string }) {
  return (
    <div
      style={{
        flex: 1,
        minHeight: 160,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        fontSize: 12,
        color: 'var(--ol-ink-4)',
      }}
    >
      {label}
    </div>
  );
}

function ModalLoading({ label }: { label: string }) {
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        zIndex: 50,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        background: 'rgba(15,17,22,0.32)',
        backdropFilter: 'blur(8px) saturate(140%)',
        WebkitBackdropFilter: 'blur(8px) saturate(140%)',
        fontSize: 12,
        color: '#fff',
      }}
    >
      {label}
    </div>
  );
}

function ProviderSetupPrompt({ onLater, onOpenSettings }: { onLater: () => void; onOpenSettings: () => void }) {
  const { t } = useTranslation();
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        zIndex: 70,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: 28,
        background: 'rgba(15,17,22,0.28)',
        backdropFilter: 'blur(6px) saturate(140%)',
        WebkitBackdropFilter: 'blur(6px) saturate(140%)',
        animation: 'ol-prompt-fade 0.2s var(--ol-motion-soft)',
      }}
    >
      <div
        style={{
          width: 360,
          borderRadius: 'var(--ol-r-lg)',
          background: 'var(--ol-surface)',
          border: '0.5px solid var(--ol-line)',
          boxShadow: 'var(--ol-shadow-xl)',
          padding: 20,
          animation: 'ol-prompt-pop 0.26s var(--ol-motion-spring)',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 12, marginBottom: 12 }}>
          <div
            style={{
              width: 34,
              height: 34,
              borderRadius: 'var(--ol-r-md)',
              background: 'var(--ol-blue-soft)',
              color: 'var(--ol-blue)',
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              flexShrink: 0,
            }}
          >
            <Icon name="settings" size={17} />
          </div>
          <div style={{ fontSize: 14, fontWeight: 600, color: 'var(--ol-ink)' }}>{t('shell.providerPrompt.title')}</div>
        </div>
        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
          {t('shell.providerPrompt.body')}
        </div>
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 18 }}>
          <button
            onClick={onLater}
            style={{
              height: 32,
              padding: '0 13px',
              borderRadius: 'var(--ol-r-md)',
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface)',
              color: 'var(--ol-ink-3)',
              fontFamily: 'inherit',
              fontSize: 12.5,
              fontWeight: 500,
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
            }}
          >
            {t('shell.providerPrompt.later')}
          </button>
          <button
            onClick={onOpenSettings}
            style={{
              height: 32,
              padding: '0 14px',
              borderRadius: 'var(--ol-r-md)',
              border: 0,
              background: 'var(--ol-ink)',
              color: 'var(--ol-white)',
              fontFamily: 'inherit',
              fontSize: 12.5,
              fontWeight: 500,
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick), transform 0.12s var(--ol-motion-quick)',
            }}
          >
            {t('shell.providerPrompt.openSettings')}
          </button>
        </div>
      </div>
    </div>
  );
}

function HotkeyModeMigrationPrompt({ onLater, onOpenSettings }: { onLater: () => void; onOpenSettings: () => void }) {
  const { t } = useTranslation();
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        zIndex: 70,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: 28,
        background: 'rgba(15,17,22,0.28)',
        backdropFilter: 'blur(6px) saturate(140%)',
        WebkitBackdropFilter: 'blur(6px) saturate(140%)',
        animation: 'ol-prompt-fade 0.2s var(--ol-motion-soft)',
      }}
    >
      <div
        style={{
          width: 380,
          borderRadius: 'var(--ol-r-lg)',
          background: 'var(--ol-surface)',
          border: '0.5px solid var(--ol-line)',
          boxShadow: 'var(--ol-shadow-xl)',
          padding: 20,
          animation: 'ol-prompt-pop 0.26s var(--ol-motion-spring)',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 12, marginBottom: 12 }}>
          <div
            style={{
              width: 34,
              height: 34,
              borderRadius: 'var(--ol-r-md)',
              background: 'var(--ol-blue-soft)',
              color: 'var(--ol-blue)',
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              flexShrink: 0,
            }}
          >
            <Icon name="mic" size={17} />
          </div>
          <div style={{ fontSize: 14, fontWeight: 600, color: 'var(--ol-ink)' }}>{t('shell.hotkeyModePrompt.title')}</div>
        </div>
        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
          {t('shell.hotkeyModePrompt.body')}
        </div>
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 18 }}>
          <button
            onClick={onLater}
            style={{
              height: 32,
              padding: '0 13px',
              borderRadius: 'var(--ol-r-md)',
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface)',
              color: 'var(--ol-ink-3)',
              fontFamily: 'inherit',
              fontSize: 12.5,
              fontWeight: 500,
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
            }}
          >
            {t('shell.hotkeyModePrompt.later')}
          </button>
          <button
            onClick={onOpenSettings}
            style={{
              height: 32,
              padding: '0 14px',
              borderRadius: 'var(--ol-r-md)',
              border: 0,
              background: 'var(--ol-ink)',
              color: 'var(--ol-white)',
              fontFamily: 'inherit',
              fontSize: 12.5,
              fontWeight: 500,
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick), transform 0.12s var(--ol-motion-quick)',
            }}
          >
            {t('shell.hotkeyModePrompt.openSettings')}
          </button>
        </div>
      </div>
    </div>
  );
}

interface FooterIconProps {
  name: string;
  tip: string;
  active?: boolean;
  onClick?: () => void;
}

function FooterIcon({ name, tip, active, onClick }: FooterIconProps) {
  const [hover, setHover] = useState(false);
  // 选中（active）= popover 打开，深灰；hover = 浅灰；其它 = 透明
  const background = active
    ? 'var(--ol-line-strong)'
    : hover
      ? 'var(--ol-line-soft)'
      : 'transparent';
  return (
    <button
      onClick={onClick}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={tip}
      style={{
        width: 30, height: 30, borderRadius: 7, border: 0,
        background,
        color: active ? 'var(--ol-ink)' : hover ? 'var(--ol-ink-2)' : 'var(--ol-ink-4)',
        display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
        cursor: 'default',
        transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
      }}>
      <Icon name={name} size={15} />
    </button>
  );
}
