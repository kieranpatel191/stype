// AssistantHub.tsx — 主窗口「语音助手」页,chat app 布局(对标豆包):
//   「对话」视图 = 会话列表侧栏 + 对话主区(看历史/继续问答),交互与会话一体。
//   「设置」视图 = 人设/记忆/模型/行为/skill,折叠分板块,与对话分离。
// 助手召唤快捷键在本页与全局 设置 → 快捷键 两处等价。设计呼应 tokens.css。

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { DragDropEvent } from '@tauri-apps/api/webview';
import { ShortcutRecorder } from '../components/ShortcutRecorder';
import { renderQaMarkdown } from '../lib/qaMarkdown';
import {
  assistantConfirmReply,
  assistantDeleteSession,
  assistantDeleteSessions,
  assistantExportSessionMarkdown,
  assistantGetSession,
  assistantGetModelSourceStatus,
  assistantListModels,
  assistantListSessions,
  assistantListSkills,
  assistantPanelSnapshot,
  assistantReadMemoryFiles,
  assistantRenameSession,
  assistantSend,
  assistantSetSessionPinned,
  assistantSessionMarkdown,
  assistantViewSkill,
  assistantWriteMemoryFile,
  assistantWritePersona,
  getUsageSummary,
  assistantWriteSkill,
  readAloudText,
  resetUsage,
  revealAssistantSkillsDir,
  setAssistantApiKey,
  setAssistantAutoSpeak,
  setAssistantAuxModelId,
  setAssistantCloudTts,
  setAssistantCustomBaseUrl,
  setAssistantExpertMode,
  setAssistantHotkey,
  setAssistantHotkeyMode,
  setAssistantExpertModelId,
  setAssistantModelId,
  setAssistantResetMinutes,
  isTauri,
} from '../lib/ipc';
import type {
  AssistantMessage,
  AssistantConfirmPayload,
  AssistantSession,
  AssistantSessionIndexEntry,
  AssistantStatePayload,
  AssistantSkill,
  AssistantSkillSummary,
  UsageSummary,
} from '../lib/types';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Btn, Card, Collapsible, PageHeader, Pill } from './_atoms';

type Tab = 'chat' | 'settings';
type VoicePhase = 'idle' | 'recording' | 'loading';
type SessionDialog =
  | { kind: 'rename'; id: string; title: string; value: string }
  | { kind: 'delete'; id: string; title: string }
  | { kind: 'batchDelete'; ids: string[] };
type DropPosition = Extract<DragDropEvent, { type: 'over' }>['position'];
const IMAGE_ATTACHMENT_EXTENSIONS = ['png', 'jpg', 'jpeg', 'webp', 'gif'];
const TEXT_ATTACHMENT_EXTENSIONS = ['md', 'txt', 'json', 'csv', 'log', 'ts', 'tsx', 'js', 'jsx', 'rs', 'py', 'html', 'css'];

export function AssistantHub({
  initialTab = 'chat',
  resetTabKey = 0,
}: {
  initialTab?: Tab;
  resetTabKey?: number;
}) {
  const { t } = useTranslation();
  const [tab, setTab] = useState<Tab>(initialTab);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab, resetTabKey]);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%', minHeight: 0, gap: 14 }}>
      <PageHeader
        kicker={t('assistantPage.kicker')}
        title={t('assistantPage.title')}
        desc={t('assistantPage.desc')}
        right={<TabSwitch tab={tab} onChange={setTab} />}
      />
      {tab === 'chat' ? <ChatView /> : <SettingsView />}
    </div>
  );
}

function TabSwitch({ tab, onChange }: { tab: Tab; onChange: (t: Tab) => void }) {
  const { t } = useTranslation();
  const items: Array<{ id: Tab; label: string }> = [
    { id: 'chat', label: t('assistantPage.tabChat') },
    { id: 'settings', label: t('assistantPage.tabSettings') },
  ];
  return (
    <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)' }}>
      {items.map(it => (
        <button
          key={it.id}
          onClick={() => onChange(it.id)}
          style={{
            padding: '5px 14px', fontSize: 12, fontWeight: 600, border: 0, borderRadius: 'var(--ol-r-sm)',
            fontFamily: 'inherit', cursor: 'pointer',
            background: tab === it.id ? 'var(--ol-surface)' : 'transparent',
            color: tab === it.id ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
            boxShadow: tab === it.id ? 'var(--ol-shadow-sm)' : 'none',
          }}
        >
          {it.label}
        </button>
      ))}
    </div>
  );
}

// ══════════════════════ 对话视图:会话列表 + 对话主区 ══════════════════════

function ChatView() {
  const { t } = useTranslation();
  const [sessions, setSessions] = useState<AssistantSessionIndexEntry[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [session, setSession] = useState<AssistantSession | null>(null);
  const [loadingList, setLoadingList] = useState(true);
  const [notice, setNotice] = useState('');
  const [dialog, setDialog] = useState<SessionDialog | null>(null);
  const [dialogBusy, setDialogBusy] = useState(false);
  const [managing, setManaging] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());

  const reloadList = async (candidateActiveId: string | null = activeId, allowFallback = true) => {
    setLoadingList(true);
    try {
      const list = await assistantListSessions();
      setSessions(list);
      // 默认选中最新一条(若当前未选或已被删)
      if (candidateActiveId && list.some(s => s.id === candidateActiveId)) {
        setActiveId(candidateActiveId);
      } else if (allowFallback && list.length > 0) {
        setActiveId(list[0].id);
      } else {
        setActiveId(null);
        setSession(null);
      }
    } catch {
      setSessions([]);
    } finally {
      setLoadingList(false);
    }
  };

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const normalizeSessionId = (value: string | null | undefined) => (value ?? '').trim() || null;
    const syncCurrentAssistantPanel = async () => {
      if (!isTauri) return;
      try {
        const snapshot = await assistantPanelSnapshot();
        if (!cancelled) syncAssistantIdleSession(normalizeSessionId(snapshot.sessionId));
      } catch (error) {
        console.warn('[AssistantHub] sync assistant panel snapshot failed', error);
      }
    };
    (async () => {
      const snapshot = isTauri
        ? await assistantPanelSnapshot().catch(error => {
            console.warn('[AssistantHub] load assistant panel snapshot failed', error);
            return null;
          })
        : null;
      if (cancelled) return;
      const snapshotSessionId = normalizeSessionId(snapshot?.sessionId);
      await reloadList(snapshotSessionId, !isTauri);
      if (!cancelled && snapshot) syncAssistantIdleSession(snapshotSessionId);
      if (isTauri) {
        const { listen } = await import('@tauri-apps/api/event');
        const handle = await listen('openless:navigate-assistant', () => {
          void syncCurrentAssistantPanel();
        });
        if (cancelled) handle();
        else unlisten = handle;
      }
    })().catch(error => console.warn('[AssistantHub] initial assistant session sync failed', error));
    return () => {
      cancelled = true;
      unlisten?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!activeId) {
      setSession(null);
      return;
    }
    void assistantGetSession(activeId).then(setSession).catch(() => setSession(null));
  }, [activeId]);

  const startNew = () => {
    setManaging(false);
    setSelectedIds(new Set());
    setActiveId(null);
    setSession(null);
  };

  function syncAssistantIdleSession(sessionId: string | null) {
    if (!sessionId) {
      setActiveId(null);
      setSession(null);
      return;
    }
    setActiveId(sessionId);
  }

  const showNotice = (text: string) => {
    setNotice(text);
    window.setTimeout(() => setNotice(''), 1600);
  };

  const openRename = (id: string, currentTitle: string) => {
    setDialog({ kind: 'rename', id, title: currentTitle, value: currentTitle });
  };

  const submitRename = async () => {
    if (!dialog || dialog.kind !== 'rename') return;
    const next = dialog.value.trim();
    if (!next) return;
    setDialogBusy(true);
    try {
      const updated = await assistantRenameSession(dialog.id, next);
      if (updated && dialog.id === activeId) setSession(updated);
      await reloadList();
      setDialog(null);
    } catch {
      showNotice(t('assistantPage.actions.failed'));
    } finally {
      setDialogBusy(false);
    }
  };

  const openDelete = (id: string, currentTitle: string) => {
    setDialog({ kind: 'delete', id, title: currentTitle });
  };

  const submitDelete = async () => {
    if (!dialog || dialog.kind !== 'delete') return;
    setDialogBusy(true);
    try {
      await assistantDeleteSession(dialog.id);
      await reloadList(dialog.id === activeId ? null : activeId);
    } catch {
      /* 列表下次刷新自愈 */
    } finally {
      setDialogBusy(false);
      setDialog(null);
    }
  };

  const toggleManaging = () => {
    if (managing) {
      cancelManaging();
      return;
    }
    setManaging(true);
  };

  const cancelManaging = () => {
    setManaging(false);
    setSelectedIds(new Set());
  };

  const toggleSelected = (id: string) => {
    setSelectedIds(current => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const openBatchDelete = () => {
    if (selectedIds.size === 0) return;
    setDialog({ kind: 'batchDelete', ids: Array.from(selectedIds) });
  };

  const submitBatchDelete = async () => {
    if (!dialog || dialog.kind !== 'batchDelete') return;
    setDialogBusy(true);
    try {
      const ids = dialog.ids;
      await assistantDeleteSessions(ids);
      const nextActiveId = activeId && ids.includes(activeId) ? null : activeId;
      setManaging(false);
      setSelectedIds(new Set());
      await reloadList(nextActiveId);
    } catch {
      showNotice(t('assistantPage.actions.failed'));
    } finally {
      setDialogBusy(false);
      setDialog(null);
    }
  };

  const copyMarkdown = async (id: string) => {
    try {
      const markdown = await assistantSessionMarkdown(id);
      if (!markdown) return;
      await navigator.clipboard.writeText(markdown);
      showNotice(t('assistantPage.actions.copiedMarkdown'));
    } catch {
      showNotice(t('assistantPage.actions.failed'));
    }
  };

  const exportMarkdown = async (id: string, title: string) => {
    try {
      const saved = await assistantExportSessionMarkdown(id, `${safeFileName(title || t('assistantPage.sessions.untitled'))}.md`);
      if (saved) showNotice(t('assistantPage.actions.exported'));
    } catch {
      showNotice(t('assistantPage.actions.failed'));
    }
  };

  const setSessionPinned = async (id: string, pinned: boolean) => {
    try {
      const updated = await assistantSetSessionPinned(id, pinned);
      if (updated && id === activeId) setSession(updated);
      await reloadList();
    } catch {
      showNotice(t('assistantPage.actions.failed'));
    }
  };

  return (
    <>
    <div style={{ display: 'flex', flex: 1, minHeight: 0, gap: 12 }}>
      {/* 左:会话列表 */}
      <div
        style={{
          width: 210, flex: 'none', display: 'flex', flexDirection: 'column', minHeight: 0,
          background: 'var(--ol-surface)', border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-lg)', overflow: 'hidden',
        }}
      >
        <div style={{ padding: 10, borderBottom: '0.5px solid var(--ol-line)' }}>
          <div style={{ display: 'flex', gap: 7 }}>
            <Btn variant="soft" size="sm" onClick={startNew} disabled={managing} style={{ flex: 1, justifyContent: 'center', minWidth: 0 }}>
              + {t('assistantPage.newChat')}
            </Btn>
            <Btn variant={managing ? 'blue' : 'ghost'} size="sm" onClick={toggleManaging}>
              {managing ? t('assistantPage.sessions.doneManaging') : t('assistantPage.sessions.manage')}
            </Btn>
          </div>
          {notice && <div style={{ marginTop: 7, fontSize: 10.5, color: 'var(--ol-ok)', textAlign: 'center' }}>{notice}</div>}
        </div>
        <div style={{ flex: 1, overflowY: 'auto', padding: 6 }}>
          {loadingList ? (
            <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', padding: 10 }}>{t('assistantPage.loading')}</div>
          ) : sessions.length === 0 ? (
            <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', padding: 10, lineHeight: 1.6 }}>
              {t('assistantPage.sessions.empty')}
            </div>
          ) : (
            sessions.map(s => (
              <div
                key={s.id}
                onClick={() => managing ? toggleSelected(s.id) : setActiveId(s.id)}
                style={{
                  padding: '8px 10px', borderRadius: 'var(--ol-r-md)', cursor: 'pointer', marginBottom: 3,
                  background: activeId === s.id ? 'var(--ol-blue-soft)' : 'transparent',
                  position: 'relative',
                  display: 'flex',
                  alignItems: 'flex-start',
                  gap: 7,
                }}
              >
                {managing && (
                  <input
                    type="checkbox"
                    checked={selectedIds.has(s.id)}
                    onChange={() => toggleSelected(s.id)}
                    onClick={event => event.stopPropagation()}
                    aria-label={t('assistantPage.sessions.selectSession', { title: s.title || t('assistantPage.sessions.untitled') })}
                    style={{ marginTop: 1, accentColor: 'var(--ol-blue)', flex: 'none' }}
                  />
                )}
                <div style={{ minWidth: 0, flex: 1 }}>
                  <div
                    style={{
                      fontSize: 12, fontWeight: 600, color: activeId === s.id ? 'var(--ol-accent-text)' : 'var(--ol-ink)',
                      overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap',
                    }}
                  >
                    {s.pinned && <PinIcon />}
                    {s.title || t('assistantPage.sessions.untitled')}
                  </div>
                  <div style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', marginTop: 2, display: 'flex', justifyContent: 'space-between', gap: 6 }}>
                    <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{formatShort(s.updatedAt)}</span>
                    {!managing && (
                      <ActionMenu
                        label={t('assistantPage.actions.more')}
                        compact
                        items={[
                          { label: s.pinned ? t('assistantPage.actions.unpin') : t('assistantPage.actions.pin'), onClick: () => void setSessionPinned(s.id, !s.pinned) },
                          { label: t('assistantPage.actions.rename'), onClick: () => openRename(s.id, s.title) },
                          { label: t('assistantPage.actions.copyMarkdown'), onClick: () => void copyMarkdown(s.id) },
                          { label: t('assistantPage.actions.exportMarkdown'), onClick: () => void exportMarkdown(s.id, s.title) },
                          { label: t('assistantPage.delete'), tone: 'danger', onClick: () => openDelete(s.id, s.title) },
                        ]}
                      />
                    )}
                  </div>
                </div>
              </div>
            ))
          )}
        </div>
        {managing && (
          <div style={{ padding: 10, borderTop: '0.5px solid var(--ol-line)', display: 'grid', gap: 7 }}>
            <Btn variant="primary" size="sm" onClick={openBatchDelete} disabled={selectedIds.size === 0} style={{ width: '100%', justifyContent: 'center' }}>
              {t('assistantPage.sessions.deleteSelected', { count: selectedIds.size })}
            </Btn>
            <Btn variant="ghost" size="sm" onClick={cancelManaging} style={{ width: '100%', justifyContent: 'center' }}>
              {t('common.cancel')}
            </Btn>
          </div>
        )}
      </div>

      {/* 右:对话主区 */}
      <ConversationPane
        key={activeId ?? 'new'}
        activeId={activeId}
        session={session}
        onRename={async () => {
          if (activeId) openRename(activeId, session?.title ?? '');
        }}
        onCopyMarkdown={async () => {
          if (activeId) await copyMarkdown(activeId);
        }}
        onExportMarkdown={async () => {
          if (activeId) await exportMarkdown(activeId, session?.title ?? t('assistantPage.sessions.untitled'));
        }}
        onDelete={async () => {
          if (activeId) openDelete(activeId, session?.title ?? '');
        }}
        onIdleSession={syncAssistantIdleSession}
        onAfterSend={async newSession => {
          setSession(newSession);
          setActiveId(newSession.id);
          await reloadList();
        }}
      />
    </div>
    {dialog && (
      <SessionActionModal
        dialog={dialog}
        busy={dialogBusy}
        onValueChange={value => setDialog(current => current?.kind === 'rename' ? { ...current, value } : current)}
        onCancel={() => setDialog(null)}
        onConfirm={() => {
          if (dialog.kind === 'rename') void submitRename();
          else if (dialog.kind === 'delete') void submitDelete();
          else void submitBatchDelete();
        }}
      />
    )}
    </>
  );
}

function SessionActionModal({
  dialog,
  busy,
  onValueChange,
  onCancel,
  onConfirm,
}: {
  dialog: SessionDialog;
  busy: boolean;
  onValueChange: (value: string) => void;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const inputRef = useRef<HTMLInputElement>(null);
  const isRename = dialog.kind === 'rename';
  const isBatchDelete = dialog.kind === 'batchDelete';
  const displayTitle = dialog.kind === 'batchDelete'
    ? ''
    : dialog.title || t('assistantPage.sessions.untitled');
  const canConfirm = !busy && (!isRename || dialog.value.trim().length > 0);

  useEffect(() => {
    if (isRename) {
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [isRename]);

  return (
    <div
      role="presentation"
      onMouseDown={onCancel}
      style={{
        position: 'fixed', inset: 0, zIndex: 80, display: 'grid', placeItems: 'center',
        background: 'rgba(15,23,42,0.18)', padding: 20,
      }}
    >
      <Card
        padding={16}
        style={{ width: 'min(360px, 100%)', boxShadow: 'var(--ol-shadow-md)' }}
      >
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="assistant-session-modal-title"
          onMouseDown={event => event.stopPropagation()}
          onKeyDown={event => {
            if (event.key === 'Escape') onCancel();
            if (event.key === 'Enter' && canConfirm) onConfirm();
          }}
        >
          <div id="assistant-session-modal-title" style={{ fontSize: 14, fontWeight: 700, color: 'var(--ol-ink)' }}>
            {isRename
              ? t('assistantPage.actions.renameTitle')
              : isBatchDelete
                ? t('assistantPage.actions.batchDeleteTitle')
                : t('assistantPage.actions.deleteTitle')}
          </div>
          {isRename ? (
            <label style={{ display: 'grid', gap: 6, marginTop: 12 }}>
              <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--ol-ink-3)' }}>{t('assistantPage.actions.renameInputLabel')}</span>
              <input
                ref={inputRef}
                value={dialog.value}
                onChange={event => onValueChange(event.target.value)}
                placeholder={t('assistantPage.actions.renamePrompt')}
                style={{
                  width: '100%', boxSizing: 'border-box', fontSize: 12.5, fontFamily: 'inherit',
                  color: 'var(--ol-ink)', background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line-strong)',
                  borderRadius: 'var(--ol-r-sm)', padding: '8px 10px',
                }}
              />
            </label>
          ) : (
            <div style={{ marginTop: 10, fontSize: 12.5, lineHeight: 1.6, color: 'var(--ol-ink-3)' }}>
              {isBatchDelete
                ? t('assistantPage.actions.batchDeleteMessage', { count: dialog.ids.length })
                : t('assistantPage.actions.deleteMessage', { title: displayTitle })}
            </div>
          )}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 16 }}>
            <Btn size="sm" variant="ghost" onClick={onCancel} disabled={busy}>{t('common.cancel')}</Btn>
            <Btn
              size="sm"
              variant={isRename ? 'blue' : 'primary'}
              onClick={onConfirm}
              disabled={!canConfirm}
            >
              {isRename ? t('assistantPage.actions.renameConfirm') : t('assistantPage.actions.deleteConfirmButton')}
            </Btn>
          </div>
        </div>
      </Card>
    </div>
  );
}

function ConversationPane({
  activeId,
  session,
  onRename,
  onCopyMarkdown,
  onExportMarkdown,
  onDelete,
  onIdleSession,
  onAfterSend,
}: {
  activeId: string | null;
  session: AssistantSession | null;
  onRename: () => Promise<void>;
  onCopyMarkdown: () => Promise<void>;
  onExportMarkdown: () => Promise<void>;
  onDelete: () => Promise<void>;
  onIdleSession: (sessionId: string | null) => void;
  onAfterSend: (s: AssistantSession) => Promise<void>;
}) {
  const { t } = useTranslation();
  const { prefs, refresh } = useHotkeySettings();
  const [input, setInput] = useState('');
  const [sending, setSending] = useState(false);
  const [pendingUser, setPendingUser] = useState<string | null>(null);
  const [streamingAnswer, setStreamingAnswer] = useState('');
  const [reasoningText, setReasoningText] = useState('');
  const [toolSteps, setToolSteps] = useState<string[]>([]);
  const [confirm, setConfirm] = useState<AssistantConfirmPayload | null>(null);
  const [processOpen, setProcessOpen] = useState(true);
  const [streamSessionId, setStreamSessionId] = useState<string | null>(null);
  const [voicePhase, setVoicePhaseState] = useState<VoicePhase>('idle');
  const [voiceTranscript, setVoiceTranscript] = useState('');
  const [voiceLevel, setVoiceLevel] = useState(0);
  const [attachments, setAttachments] = useState<FileAttachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const composerRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const sendingRef = useRef(false);
  const activeIdRef = useRef<string | null>(activeId);
  const streamSessionIdRef = useRef<string | null>(streamSessionId);
  const voicePhaseRef = useRef<VoicePhase>(voicePhase);
  const onIdleSessionRef = useRef(onIdleSession);
  const onAfterSendRef = useRef(onAfterSend);
  const lastDropAtRef = useRef(0);
  activeIdRef.current = activeId;
  streamSessionIdRef.current = streamSessionId;
  onIdleSessionRef.current = onIdleSession;
  onAfterSendRef.current = onAfterSend;

  const setVoicePhase = (next: VoicePhase) => {
    voicePhaseRef.current = next;
    setVoicePhaseState(next);
  };

  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [session, pendingUser, streamingAnswer, reasoningText, toolSteps, processOpen, confirm, voicePhase, voiceTranscript]);

  useEffect(() => {
    if (!isTauri) return;
    let unlisten: (() => void) | undefined;
    let unlistenConfirm: (() => void) | undefined;
    let unlistenLevel: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen<AssistantStatePayload>('assistant:state', event => {
        const payload = event.payload;
        if (payload.kind === 'recording') {
          setVoicePhase('recording');
          setVoiceTranscript(payload.transcript ?? '');
          setVoiceLevel(0);
          setPendingUser(null);
          setStreamingAnswer('');
          setReasoningText('');
          setToolSteps([]);
          setConfirm(null);
          setSending(false);
          sendingRef.current = false;
          return;
        }
        if (payload.kind === 'loading') {
          setVoicePhase('loading');
          setVoiceLevel(0);
          return;
        }
        if (payload.kind === 'transcript') {
          const text = payload.transcript ?? '';
          setVoiceTranscript(text);
          if (voicePhaseRef.current === 'loading' && text.trim()) {
            setPendingUser(text.trim());
            setStreamingAnswer('');
            setReasoningText('');
            setToolSteps([]);
            setConfirm(null);
            setProcessOpen(true);
            setStreamSessionId(activeIdRef.current);
            setSending(true);
            sendingRef.current = true;
            setVoicePhase('idle');
          }
          return;
        }
        if (payload.kind === 'idle') {
          const sid = (payload.sessionId ?? '').trim() || null;
          onIdleSessionRef.current(sid);
          setVoicePhase('idle');
          setVoiceTranscript('');
          setVoiceLevel(0);
          setPendingUser(null);
          setSending(false);
          sendingRef.current = false;
          return;
        }
        if (payload.kind === 'cancelled' || payload.kind === 'error') {
          setVoicePhase('idle');
          setVoiceTranscript('');
          setVoiceLevel(0);
          setPendingUser(null);
          setSending(false);
          sendingRef.current = false;
          setConfirm(null);
          return;
        }
        const sid = payload.sessionId ?? null;
        if (!sid) return;
        if (payload.kind === 'thinking') {
          setStreamSessionId(sid);
          setProcessOpen(true);
          return;
        }
        if (payload.kind === 'reasoning_delta' && payload.chunk) {
          setReasoningText(prev => prev + payload.chunk);
          setProcessOpen(true);
          return;
        }
        if (payload.kind === 'answer_delta' && payload.chunk) {
          setStreamingAnswer(prev => prev + payload.chunk);
          return;
        }
        if (payload.kind === 'tool' && payload.name) {
          setToolSteps(prev => [...prev, payload.name ?? 'tool']);
          setProcessOpen(true);
          return;
        }
        if (payload.kind === 'answer') {
          setVoicePhase('idle');
          setVoiceTranscript('');
          setVoiceLevel(0);
          setPendingUser(null);
          setStreamingAnswer('');
          setReasoningText('');
          setToolSteps([]);
          setProcessOpen(false);
          setConfirm(null);
          setSending(false);
          sendingRef.current = false;
          setStreamSessionId(null);
          if (sid) {
            void assistantGetSession(sid)
              .then(updated => {
                if (updated) void onAfterSendRef.current(updated);
              })
              .catch(error => console.warn('[AssistantHub] refresh assistant session failed', error));
          }
          return;
        }
      });
      const confirmHandle = await listen<AssistantConfirmPayload>('assistant:confirm', event => {
        setConfirm(event.payload);
      });
      const levelHandle = await listen<{ level: number }>('assistant:level', event => {
        setVoiceLevel(event.payload.level ?? 0);
      });
      if (cancelled) {
        handle();
        confirmHandle();
        levelHandle();
      } else {
        unlisten = handle;
        unlistenConfirm = confirmHandle;
        unlistenLevel = levelHandle;
      }
    })().catch(error => console.warn('[AssistantHub] listener setup failed', error));
    return () => {
      cancelled = true;
      unlisten?.();
      unlistenConfirm?.();
      unlistenLevel?.();
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let unlistens: Array<() => void> = [];
    let cancelled = false;
    const addHandle = (handle: () => void) => {
      if (cancelled) handle();
      else unlistens.push(handle);
    };
    const handleDragDropEvent = (event: { payload: DragDropEvent }) => {
      const payload = event.payload;
      if (payload.type === 'leave') {
        setDragActive(false);
        return;
      }
      if (payload.type === 'enter' || payload.type === 'over') {
        // 助手页开着就整窗接受拖放——不做落点命中判定(坐标换算含窗框/像素比,
        // 任何偏差都会静默吞掉用户的拖放,实测就是"拖不进去没反应"的元凶)。
        setDragActive(true);
        return;
      }
      if (payload.type === 'drop') {
        setDragActive(false);
        const now = Date.now();
        if (Math.abs(now - lastDropAtRef.current) <= 50) return;
        lastDropAtRef.current = now;
        void onPickPathFiles(payload.paths);
      }
    };
    (async () => {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      const { getCurrentWebview } = await import('@tauri-apps/api/webview');
      addHandle(await getCurrentWindow().onDragDropEvent(handleDragDropEvent));
      addHandle(await getCurrentWebview().onDragDropEvent(handleDragDropEvent));
    })().catch(error => console.warn('[AssistantHub] drag drop listener setup failed', error));
    return () => {
      cancelled = true;
      unlistens.forEach(unlisten => unlisten());
      unlistens = [];
    };
  }, []);

  const replyConfirm = (allow: boolean) => {
    const current = confirm;
    if (!current) return;
    setConfirm(null);
    void assistantConfirmReply(current.id, allow).catch(error => {
      console.warn('[AssistantHub] confirm reply failed', error);
    });
  };

  useEffect(() => {
    if (!confirm) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        event.stopPropagation();
        replyConfirm(true);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        replyConfirm(false);
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [confirm]);

  const send = async () => {
    const text = input.trim();
    if ((!text && attachments.length === 0) || sending) return;
    const imagePaths = attachments
      .filter(file => file.isImage && file.path)
      .map(file => file.path as string);
    const message = composeAttachmentPrompt(
      text || (imagePaths.length > 0 ? t('assistantPage.attach.imagePrompt') : ''),
      attachments.filter(file => !file.isImage || !file.path),
    );
    setInput('');
    setPendingUser(message);
    attachments.forEach(file => {
      if (file.previewObjectUrl && file.previewUrl) URL.revokeObjectURL(file.previewUrl);
    });
    setAttachments([]);
    setStreamingAnswer('');
    setReasoningText('');
    setToolSteps([]);
    setConfirm(null);
    setProcessOpen(true);
    setStreamSessionId(activeId);
    setSending(true);
    sendingRef.current = true;
    try {
      if (!isTauri) {
        await simulateHubStream(setStreamingAnswer, setToolSteps, setConfirm, t('assistant.mockConfirm'));
      }
      const updated = await assistantSend(activeId, message, imagePaths);
      setPendingUser(null);
      setStreamingAnswer('');
      setProcessOpen(false);
      await onAfterSend(updated);
    } catch {
      setPendingUser(null);
      setStreamingAnswer('');
    } finally {
      setSending(false);
      sendingRef.current = false;
      setStreamSessionId(null);
    }
  };

  const setMode = async (expert: boolean) => {
    await setAssistantExpertMode(expert);
    await refresh();
  };

  const onPickFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const next = await Promise.all(Array.from(files).slice(0, 4).map(readFileAttachment));
    setAttachments(prev => [...prev, ...next].slice(0, 6));
    if (fileInputRef.current) fileInputRef.current.value = '';
  };

  const onPickPathFiles = async (paths: string[]) => {
    if (paths.length === 0) return;
    const next = await Promise.all(paths.slice(0, 4).map(readPathAttachment));
    setAttachments(prev => [...prev, ...next].slice(0, 6));
  };

  const openAttachmentDialog = async () => {
    if (!isTauri) {
      fileInputRef.current?.click();
      return;
    }
    try {
      const { open } = await import('@tauri-apps/plugin-dialog');
      const picked = await open({
        multiple: true,
        filters: [
          { name: t('assistantPage.attach.filterImages'), extensions: IMAGE_ATTACHMENT_EXTENSIONS },
          { name: t('assistantPage.attach.filterAll'), extensions: ['*'] },
        ],
      });
      if (Array.isArray(picked)) await onPickPathFiles(picked);
      else if (typeof picked === 'string') await onPickPathFiles([picked]);
    } catch (error) {
      console.warn('[AssistantHub] attachment dialog failed', error);
    }
  };

  const removeAttachment = (id: string) => {
    setAttachments(prev => {
      const removed = prev.find(file => file.id === id);
      if (removed?.previewObjectUrl && removed.previewUrl) URL.revokeObjectURL(removed.previewUrl);
      return prev.filter(item => item.id !== id);
    });
  };

  const processVisible = sending || reasoningText.trim() || toolSteps.length > 0;
  const expertMode = prefs?.assistantExpertMode ?? false;

  return (
    <div
      onDragOver={e => { e.preventDefault(); setDragActive(true); }}
      onDragLeave={() => setDragActive(false)}
      onDrop={e => {
        e.preventDefault();
        setDragActive(false);
        if (!isTauri) void onPickFiles(e.dataTransfer.files);
      }}
      style={{
        flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', minHeight: 0,
        background: dragActive ? 'var(--ol-blue-soft)' : 'var(--ol-surface)', border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-lg)', overflow: 'hidden',
      }}
    >
      {/* 顶部标题栏 + AI 免责(借鉴豆包) */}
      <div style={{ padding: '9px 12px', borderBottom: '0.5px solid var(--ol-line)', flex: 'none', display: 'flex', alignItems: 'center', gap: 8 }}>
        <div style={{ flex: 1, minWidth: 0, textAlign: 'center', paddingLeft: 30 }}>
          <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {session?.title || t('assistantPage.newChat')}
          </div>
          <div style={{ fontSize: 10, color: 'var(--ol-ink-4)', marginTop: 1 }}>{t('assistantPage.chat.disclaimer')}</div>
        </div>
        <ActionMenu
          label={t('assistantPage.actions.more')}
          disabled={!activeId}
          items={[
            { label: t('assistantPage.actions.rename'), onClick: () => void onRename() },
            { label: t('assistantPage.actions.copyMarkdown'), onClick: () => void onCopyMarkdown() },
            { label: t('assistantPage.actions.exportMarkdown'), onClick: () => void onExportMarkdown() },
            { label: t('assistantPage.delete'), tone: 'danger', onClick: () => void onDelete() },
          ]}
        />
      </div>
      <div ref={scrollRef} style={{ flex: 1, overflowY: 'auto', padding: 16 }}>
        {(session?.messages ?? []).length === 0 && !pendingUser ? (
          <div style={{ height: '100%', display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center', gap: 8, color: 'var(--ol-ink-4)' }}>
            <div style={{ fontSize: 13, fontWeight: 600 }}>{t('assistantPage.chat.emptyTitle')}</div>
            <div style={{ fontSize: 11.5, lineHeight: 1.6, textAlign: 'center', maxWidth: 340 }}>{t('assistantPage.chat.emptyDesc')}</div>
          </div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            {renderConversationItems(session?.messages ?? [], t)}
            {pendingUser && <Bubble role="user" content={pendingUser} />}
            {processVisible && (
              <ProcessBlock
                reasoning={reasoningText}
                tools={toolSteps}
                open={processOpen}
                done={!sending}
                onToggle={() => setProcessOpen(prev => !prev)}
              />
            )}
            {streamingAnswer ? <Bubble role="assistant" content={streamingAnswer} streaming /> : sending && <Bubble role="assistant" content={t('assistantPage.chat.thinking')} muted />}
          </div>
        )}
      </div>
      <div ref={composerRef} style={{ borderTop: '0.5px solid var(--ol-line)', padding: 10 }}>
        {confirm && (
          <AssistantConfirmBar
            summary={confirm.summary}
            onAllow={() => replyConfirm(true)}
            onDeny={() => replyConfirm(false)}
          />
        )}
        {voicePhase !== 'idle' && (
          <VoiceRecordingBlock phase={voicePhase} transcript={voiceTranscript} level={voiceLevel} />
        )}
        {attachments.length > 0 && (
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginBottom: 7 }}>
            {attachments.map(file => (
              <button
                key={file.id}
                onClick={() => removeAttachment(file.id)}
                style={{
                  border: '0.5px solid var(--ol-line)', background: 'var(--ol-surface-2)', borderRadius: 999,
                  padding: file.previewUrl ? '3px 8px 3px 3px' : '3px 8px',
                  fontSize: 10.5, color: 'var(--ol-ink-3)', cursor: 'pointer',
                  display: 'inline-flex', alignItems: 'center', gap: 5, maxWidth: 180,
                }}
                title={t('assistantPage.attach.remove')}
              >
                {file.previewUrl && (
                  <img
                    src={file.previewUrl}
                    alt=""
                    style={{ width: 22, height: 22, borderRadius: 999, objectFit: 'cover', flex: 'none' }}
                  />
                )}
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{file.name}</span>
                <span aria-hidden="true">×</span>
              </button>
            ))}
          </div>
        )}
        <div style={{ position: 'relative', display: 'flex', alignItems: 'flex-end' }}>
          <input ref={fileInputRef} type="file" multiple style={{ display: 'none' }} onChange={e => void onPickFiles(e.target.files)} />
          <button
            type="button"
            onClick={() => void openAttachmentDialog()}
            title={t('assistantPage.attach.add')}
            aria-label={t('assistantPage.attach.add')}
            style={composerIconButtonStyle}
          >
            +
          </button>
        <textarea
          value={input}
          onChange={e => setInput(e.target.value)}
          onKeyDown={e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); void send(); } }}
          placeholder={t('assistantPage.chat.inputPlaceholder')}
          rows={3}
          style={{
            width: '100%', resize: 'vertical', minHeight: 72, maxHeight: 220, overflowY: 'auto', fontSize: 12.5, fontFamily: 'inherit',
            color: 'var(--ol-ink)', background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line-strong)',
            borderRadius: 18, padding: '10px 72px 10px 38px', lineHeight: 1.5, boxSizing: 'border-box',
          }}
        />
          <div style={{ position: 'absolute', right: 38, bottom: 8 }}>
            <ModeSwitch expert={expertMode} disabled={sending} onChange={setMode} />
          </div>
          <button
            type="button"
            onClick={() => void send()}
            disabled={sending || (!input.trim() && attachments.length === 0)}
            title={t('assistantPage.send')}
            aria-label={t('assistantPage.send')}
            style={{
              position: 'absolute', right: 8, bottom: 7, width: 28, height: 28, borderRadius: '50%', border: 0,
              display: 'grid', placeItems: 'center', cursor: sending || (!input.trim() && attachments.length === 0) ? 'default' : 'pointer',
              background: sending || (!input.trim() && attachments.length === 0) ? 'var(--ol-line-strong)' : 'var(--ol-blue)',
              color: '#fff',
            }}
          >
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <path d="M8 13V3" />
              <path d="M3.5 7.5 8 3l4.5 4.5" />
            </svg>
          </button>
        </div>
        <div style={{ marginTop: 5, fontSize: 10.5, color: 'var(--ol-ink-4)' }}>
          {dragActive ? t('assistantPage.attach.dropHint') : t('assistantPage.attach.hint')}
        </div>
      </div>
    </div>
  );
}

type FileAttachment = {
  id: string;
  name: string;
  size: number;
  type: string;
  path?: string;
  isImage?: boolean;
  previewUrl?: string;
  previewObjectUrl?: boolean;
  text?: string;
};

type ProcessItem = {
  tools: string[];
  toolResults: string[];
};

function renderConversationItems(messages: AssistantMessage[], t: (key: string, options?: Record<string, unknown>) => string): ReactNode[] {
  const out: ReactNode[] = [];
  let pending: ProcessItem | null = null;
  const flush = (beforeAnswer = false) => {
    if (!pending || (pending.tools.length === 0 && pending.toolResults.length === 0)) return;
    out.push(
      <ProcessBlock
        key={`process-${out.length}`}
        tools={pending.tools}
        toolResults={pending.toolResults}
        open={false}
        done
        beforeAnswer={beforeAnswer}
      />,
    );
    pending = null;
  };
  messages.forEach((message, index) => {
    if (message.role === 'user') {
      flush();
      out.push(<Bubble key={`msg-${index}`} role="user" content={message.content} />);
      return;
    }
    if (message.role === 'assistant' && message.toolCalls && message.toolCalls.length > 0) {
      if (!pending) pending = { tools: [], toolResults: [] };
      pending.tools.push(...message.toolCalls.map(call => call.name));
      return;
    }
    if (message.role === 'tool') {
      if (!pending) pending = { tools: [], toolResults: [] };
      pending.toolResults.push(message.content);
      return;
    }
    if (message.role === 'assistant' && message.content.trim()) {
      flush(true);
      out.push(<Bubble key={`msg-${index}`} role="assistant" content={message.content} usage={message.usage ?? null} />);
      return;
    }
    if (message.role === 'system') {
      return;
    }
    flush();
    out.push(<Bubble key={`msg-${index}`} role={message.role} content={message.content || t('assistantPage.process.empty')} />);
  });
  flush();
  return out;
}

function ProcessBlock({
  reasoning,
  tools,
  toolResults,
  open,
  done,
  beforeAnswer,
  onToggle,
}: {
  reasoning?: string;
  tools: string[];
  toolResults?: string[];
  open: boolean;
  done: boolean;
  beforeAnswer?: boolean;
  onToggle?: () => void;
}) {
  const { t } = useTranslation();
  const [localOpen, setLocalOpen] = useState(open);
  useEffect(() => setLocalOpen(open), [open]);
  const expanded = onToggle ? open : localOpen;
  const toggle = () => {
    if (onToggle) onToggle();
    else setLocalOpen(prev => !prev);
  };
  const hasReasoning = Boolean(reasoning?.trim());
  const title = tools.length > 0
    ? (done ? t('assistantPage.process.toolsDone', { count: tools.length }) : t('assistantPage.process.toolsRunning', { name: tools[tools.length - 1] }))
    : hasReasoning
      ? (done ? t('assistantPage.process.reasoningDone') : t('assistantPage.process.reasoningRunning'))
      : t('assistantPage.process.thinking');
  return (
    <div style={{ alignSelf: 'flex-start', width: 'min(520px, 92%)', marginBottom: beforeAnswer ? -4 : 0 }}>
      <button
        type="button"
        onClick={toggle}
        style={{ border: 0, background: 'transparent', color: 'var(--ol-ink-4)', cursor: 'pointer', fontSize: 11, fontFamily: 'inherit', padding: '0 2px 4px' }}
      >
        {title} {expanded ? '▾' : '▸'}
      </button>
      {expanded && (
        <div style={{ border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', padding: '8px 10px', color: 'var(--ol-ink-3)', fontSize: 11.5, lineHeight: 1.55, whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>
          {hasReasoning && <div>{reasoning}</div>}
          {tools.length > 0 && (
            <div style={{ display: 'grid', gap: 4 }}>
              {tools.map((name, index) => <div key={`${name}-${index}`}>{t('assistantPage.process.toolLine', { name })}</div>)}
            </div>
          )}
          {toolResults && toolResults.length > 0 && (
            <details style={{ marginTop: 6 }}>
              <summary>{t('assistantPage.process.toolResults')}</summary>
              <pre style={{ margin: '6px 0 0', whiteSpace: 'pre-wrap', fontFamily: 'var(--ol-font-mono)', fontSize: 10.5 }}>{toolResults.join('\n\n')}</pre>
            </details>
          )}
        </div>
      )}
    </div>
  );
}

function ModeSwitch({ expert, disabled, onChange }: { expert: boolean; disabled: boolean; onChange: (expert: boolean) => Promise<void> }) {
  const { t } = useTranslation();
  return (
    <div style={{ display: 'inline-flex', padding: 1, borderRadius: 999, background: 'rgba(0,0,0,0.06)' }}>
      {[
        { value: false, label: t('assistantPage.mode.quick') },
        { value: true, label: t('assistantPage.mode.expert') },
      ].map(item => (
        <button
          key={String(item.value)}
          type="button"
          disabled={disabled}
          onClick={() => void onChange(item.value)}
          style={{
            border: 0, borderRadius: 999, padding: '2px 7px', fontSize: 10.5, fontFamily: 'inherit', cursor: disabled ? 'default' : 'pointer',
            color: expert === item.value ? 'var(--ol-ink)' : 'var(--ol-ink-4)',
            background: expert === item.value ? 'var(--ol-surface)' : 'transparent',
          }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}

async function readFileAttachment(file: File): Promise<FileAttachment> {
  const path = localFilePath(file);
  const isImage = isImageFile(file);
  const textReadable = file.type.startsWith('text/') || fileHasExtension(file.name, TEXT_ATTACHMENT_EXTENSIONS);
  const text = !isImage && textReadable ? (await file.text()).slice(0, 20000) : undefined;
  return {
    id: `${file.name}-${file.size}-${file.lastModified}-${Math.random().toString(36).slice(2)}`,
    name: file.name,
    size: file.size,
    type: file.type || 'application/octet-stream',
    path,
    isImage,
    previewUrl: isImage ? URL.createObjectURL(file) : undefined,
    previewObjectUrl: isImage,
    text,
  };
}

async function readPathAttachment(path: string): Promise<FileAttachment> {
  const name = fileNameFromPath(path);
  const isImage = isImagePath(path);
  const previewUrl = isImage ? await imagePreviewUrl(path) : undefined;
  return {
    id: `${path}-${Math.random().toString(36).slice(2)}`,
    name,
    size: 0,
    type: isImage ? imageMimeType(name) : 'application/octet-stream',
    path,
    isImage,
    previewUrl,
  };
}

function composeAttachmentPrompt(text: string, attachments: FileAttachment[]): string {
  if (attachments.length === 0) return text;
  const lines = attachments.map(file => {
    const header = `- ${file.name} (${file.type}, ${formatBytes(file.size)})`;
    if (!file.text) return `${header}\n  [仅附加文件元信息；图片/二进制内容暂未内联]`;
    return `${header}\n\`\`\`\n${file.text}\n\`\`\``;
  });
  return `${text || '请处理这些附件。'}\n\n附件：\n${lines.join('\n')}`;
}

function isImageFile(file: File): boolean {
  return file.type.startsWith('image/') || fileHasExtension(file.name, IMAGE_ATTACHMENT_EXTENSIONS);
}

function isImagePath(path: string): boolean {
  return fileHasExtension(path, IMAGE_ATTACHMENT_EXTENSIONS);
}

function fileHasExtension(name: string, extensions: string[]): boolean {
  const ext = name.split(/[\\/]/).pop()?.split('.').pop()?.toLowerCase();
  return Boolean(ext && extensions.includes(ext));
}

function localFilePath(file: File): string | undefined {
  const maybePath = (file as File & { path?: unknown }).path;
  return typeof maybePath === 'string' && maybePath.trim() ? maybePath : undefined;
}

function fileNameFromPath(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

function imageMimeType(name: string): string {
  const ext = name.split('.').pop()?.toLowerCase();
  if (ext === 'jpg' || ext === 'jpeg') return 'image/jpeg';
  if (ext === 'png') return 'image/png';
  if (ext === 'webp') return 'image/webp';
  if (ext === 'gif') return 'image/gif';
  return 'image/*';
}

async function imagePreviewUrl(path: string): Promise<string | undefined> {
  try {
    const { convertFileSrc } = await import('@tauri-apps/api/core');
    return convertFileSrc(path);
  } catch {
    return undefined;
  }
}


async function simulateHubStream(
  setStreamingAnswer: (updater: (prev: string) => string) => void,
  setToolSteps: (updater: (prev: string[]) => string[]) => void,
  setConfirm: (value: AssistantConfirmPayload | null) => void,
  confirmSummary: string,
) {
  setToolSteps(prev => [...prev, 'browser_mock']);
  setConfirm({ id: 'mock-hub-confirm', summary: confirmSummary, timeoutSeconds: 60 });
  const chunks = ['这是', '浏览器模式的', '助手模拟回答。'];
  for (const chunk of chunks) {
    await new Promise(resolve => window.setTimeout(resolve, 120));
    setStreamingAnswer(prev => prev + chunk);
  }
}

function AssistantConfirmBar({
  summary,
  onAllow,
  onDeny,
}: {
  summary: string;
  onAllow: () => void;
  onDeny: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 8,
        marginBottom: 8,
        padding: '8px 10px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-blue-soft)',
        border: '0.5px solid var(--ol-blue-ring)',
        color: 'var(--ol-accent-text)',
        fontSize: 12,
        lineHeight: 1.4,
        flexWrap: 'wrap',
      }}
    >
      <span style={{ flex: 1, minWidth: 180 }}>{t('assistant.confirmQuestion', { summary })}</span>
      <button type="button" onClick={onAllow} style={confirmButtonStyle}>
        {t('assistant.allow')}
      </button>
      <button type="button" onClick={onDeny} style={confirmButtonStyle}>
        {t('assistant.deny')}
      </button>
    </div>
  );
}

function VoiceRecordingBlock({ phase, transcript, level }: { phase: VoicePhase; transcript: string; level: number }) {
  const { t } = useTranslation();
  const { prefs } = useHotkeySettings();
  const pct = Math.min(100, Math.max(0, level * 100));
  const recordingLabel = prefs?.assistantHotkeyMode === 'toggle'
    ? t('assistantPage.voice.recordingToggle')
    : t('assistantPage.voice.recordingHold');
  return (
    <div style={voiceRecordingStyle}>
      <div style={voiceRecordingTopStyle}>
        <span style={voiceRecordingDotStyle} />
        <span>{phase === 'recording' ? recordingLabel : t('assistantPage.voice.transcribing')}</span>
      </div>
      {phase === 'recording' && (
        <div style={voiceLevelTrackStyle}>
          <div style={{ ...voiceLevelFillStyle, width: `${pct}%` }} />
        </div>
      )}
      <div style={voiceTranscriptStyle}>
        <span style={voiceTranscriptLabelStyle}>{t('assistantPage.voice.transcriptPreview')}</span>
        <span>{transcript || t('assistantPage.voice.transcriptWaiting')}</span>
      </div>
    </div>
  );
}

function Bubble({ role, content, usage, muted, streaming }: { role: string; content: string; usage?: AssistantMessage['usage']; muted?: boolean; streaming?: boolean }) {
  const { t } = useTranslation();
  const isUser = role === 'user';
  const [hover, setHover] = useState(false);
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try { await navigator.clipboard.writeText(content); setCopied(true); setTimeout(() => setCopied(false), 1200); } catch { /* ignore */ }
  };
  const speak = () => { void readAloudText(content).catch(() => undefined); };
  return (
    <div
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      style={{ display: 'flex', flexDirection: 'column', alignItems: isUser ? 'flex-end' : 'flex-start', gap: 3 }}
    >
      <div
        style={{
          maxWidth: '82%', padding: '9px 13px', borderRadius: 14, fontSize: 12.5, lineHeight: 1.65,
          background: isUser ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
          color: muted ? 'var(--ol-ink-4)' : isUser ? 'var(--ol-accent-text)' : 'var(--ol-ink)',
          border: streaming ? '0.5px solid rgba(37,99,235,0.24)' : '0.5px solid var(--ol-line)', wordBreak: 'break-word',
        }}
        {...(isUser || muted
          ? { children: content }
          : { dangerouslySetInnerHTML: { __html: renderQaMarkdown(content) } })}
      />
      {/* AI 消息操作条(借鉴豆包:复制/朗读),hover 显示 */}
      {!isUser && !muted && (
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, paddingLeft: 4, minHeight: 15 }}>
          {usage && (
            <span style={{ fontSize: 10.5, color: 'var(--ol-ink-4)' }}>
              {t('assistantPage.usage.turn', { input: usage.promptTokens, output: usage.completionTokens })}
            </span>
          )}
          <div style={{ display: 'flex', gap: 10, opacity: hover ? 1 : 0, transition: 'opacity var(--ol-motion-quick)' }}>
            <MsgAction onClick={() => void copy()}>{copied ? t('assistantPage.copied') : t('assistantPage.copy')}</MsgAction>
            <MsgAction onClick={speak}>{t('assistantPage.speak')}</MsgAction>
          </div>
        </div>
      )}
    </div>
  );
}

function MsgAction({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      style={{ border: 0, background: 'none', color: 'var(--ol-ink-4)', cursor: 'pointer', fontSize: 10.5, padding: 0, fontFamily: 'inherit' }}
    >
      {children}
    </button>
  );
}

function PinIcon() {
  return (
    <svg
      aria-hidden="true"
      width="11"
      height="11"
      viewBox="0 0 16 16"
      fill="currentColor"
      style={{ marginRight: 5, verticalAlign: -1, color: 'var(--ol-accent-text)', flex: 'none' }}
    >
      <path d="M10.9 1.6 14.4 5l-1.2 1.2-.9-.9-3.1 3.1v3.1l-.8.8-2.6-2.6-3.3 3.3-.8-.8 3.3-3.3-2.6-2.6.8-.8h3.1l3.1-3.1-.9-.9 1.2-1.2Z" />
    </svg>
  );
}

type ActionMenuItem = {
  label: string;
  tone?: 'danger';
  onClick: () => void;
};

function ActionMenu({
  label,
  items,
  compact,
  disabled,
}: {
  label: string;
  items: ActionMenuItem[];
  compact?: boolean;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const closeOnOutsideMouseDown = (event: MouseEvent) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      setOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    document.addEventListener('mousedown', closeOnOutsideMouseDown);
    document.addEventListener('keydown', closeOnEscape);
    return () => {
      document.removeEventListener('mousedown', closeOnOutsideMouseDown);
      document.removeEventListener('keydown', closeOnEscape);
    };
  }, [open]);

  return (
    <div ref={menuRef} style={{ position: 'relative', flex: 'none' }} onClick={event => event.stopPropagation()}>
      <button
        type="button"
        title={label}
        aria-label={label}
        disabled={disabled}
        onClick={() => setOpen(prev => !prev)}
        style={{
          width: compact ? 18 : 28, height: compact ? 18 : 28, border: 0, borderRadius: compact ? 6 : 9,
          background: open ? 'var(--ol-line-soft)' : 'transparent', color: 'var(--ol-ink-4)',
          cursor: disabled ? 'default' : 'pointer', fontSize: compact ? 15 : 18, lineHeight: 1,
        }}
      >
        ⋯
      </button>
      {open && !disabled && (
        <div
          style={{
            position: 'absolute', right: 0, top: compact ? 20 : 30, zIndex: 30, minWidth: 136,
            background: 'var(--ol-surface)', border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-md)',
            boxShadow: 'var(--ol-shadow-md)', padding: 4,
          }}
        >
          {items.map(item => (
            <button
              key={item.label}
              type="button"
              onClick={() => { setOpen(false); item.onClick(); }}
              style={{
                width: '100%', textAlign: 'left', border: 0, borderRadius: 'var(--ol-r-sm)', background: 'transparent',
                padding: '7px 9px', fontSize: 12, fontFamily: 'inherit', cursor: 'pointer',
                color: item.tone === 'danger' ? 'var(--ol-err)' : 'var(--ol-ink-2)',
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// ══════════════════════ 设置视图:折叠分板块 ══════════════════════

function SettingsView() {
  const { t } = useTranslation();
  const { prefs, refresh } = useHotkeySettings();
  return (
    <div style={{ flex: 1, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 10, minHeight: 0 }}>
      <Collapsible title={t('assistantPage.summonHotkey.title')} desc={t('assistantPage.summonHotkey.desc')} defaultOpen>
        <SummonHotkeyBody prefs={prefs} refresh={refresh} />
      </Collapsible>
      <Collapsible title={t('assistantPage.persona.title')} desc={t('assistantPage.persona.desc')} defaultOpen>
        <PersonaBody />
      </Collapsible>
      <Collapsible title={t('assistantPage.memory.title')} desc={t('assistantPage.memory.desc')}>
        <MemoryBody />
      </Collapsible>
      <Collapsible title={t('assistantPage.model.title')} desc={t('assistantPage.model.desc')}>
        <ModelBody prefs={prefs} refresh={refresh} />
      </Collapsible>
      <Collapsible title={t('assistantPage.behavior.title')} desc={t('assistantPage.behavior.desc')}>
        <BehaviorBody prefs={prefs} refresh={refresh} />
      </Collapsible>
      <Collapsible title={t('assistantPage.usage.title')} desc={t('assistantPage.usage.desc')}>
        <UsageBody />
      </Collapsible>
      <Collapsible title={t('assistantPage.skills.title')} desc={t('assistantPage.skills.desc')}>
        <SkillsBody />
      </Collapsible>
    </div>
  );
}

function SummonHotkeyBody({ prefs, refresh }: { prefs: ReturnType<typeof useHotkeySettings>['prefs']; refresh: () => Promise<void> }) {
  const { t } = useTranslation();
  if (!prefs) return <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>;
  const modeChoices: Array<['hold' | 'toggle', string]> = [
    ['hold', t('assistantPage.summonHotkey.modeHold')],
    ['toggle', t('assistantPage.summonHotkey.modeToggle')],
  ];
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 12, padding: '4px 0', flexWrap: 'wrap' }}>
      <div style={{ flex: '1 1 220px', minWidth: 0 }}>
        <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>{t('assistantPage.summonHotkey.label')}</div>
        <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 2 }}>{t('assistantPage.summonHotkey.helper')}</div>
      </div>
      <div style={{ flex: '0 1 300px', minWidth: 220, display: 'flex', flexDirection: 'column', gap: 8, alignItems: 'flex-start' }}>
        <ShortcutRecorder
          value={prefs.assistantHotkey ?? { primary: '`', modifiers: ['cmd'] }}
          alignRecordButton
          onSave={async binding => {
            await setAssistantHotkey(binding);
            await refresh();
          }}
        />
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)' }}>
          {modeChoices.map(([mode, label]) => (
            <button
              key={mode}
              type="button"
              onClick={async () => {
                await setAssistantHotkeyMode(mode);
                await refresh();
              }}
              style={{
                padding: '5px 12px', fontSize: 12, fontWeight: 500,
                border: 0, borderRadius: 'var(--ol-r-sm)', fontFamily: 'inherit',
                background: prefs.assistantHotkeyMode === mode ? 'var(--ol-surface)' : 'transparent',
                color: prefs.assistantHotkeyMode === mode ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                boxShadow: prefs.assistantHotkeyMode === mode ? 'var(--ol-shadow-sm)' : 'none',
                cursor: 'default',
              }}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

const textAreaStyle: React.CSSProperties = {
  width: '100%', minHeight: 80, fontSize: 12.5, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-2)',
  background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line-strong)', borderRadius: 'var(--ol-r-sm)',
  padding: '9px 11px', lineHeight: 1.6, resize: 'vertical', boxSizing: 'border-box',
};
const inputStyle: React.CSSProperties = {
  flex: '1 1 200px', minWidth: 0, fontSize: 12, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-2)',
  background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line-strong)', borderRadius: 'var(--ol-r-sm)',
  padding: '7px 10px', boxSizing: 'border-box',
};

function PersonaBody() {
  const { t } = useTranslation();
  const [value, setValue] = useState('');
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    void assistantReadMemoryFiles().then(f => setValue(f.persona)).catch(() => undefined);
  }, []);
  const save = async () => {
    try { await assistantWritePersona(value); setSaved(true); setTimeout(() => setSaved(false), 1600); } catch { /* ignore */ }
  };
  return (
    <>
      <textarea style={textAreaStyle} value={value} onChange={e => setValue(e.target.value)} spellCheck={false} />
      <div style={{ display: 'flex', gap: 8, marginTop: 8, alignItems: 'center' }}>
        <Btn variant="soft" size="sm" onClick={() => void save()}>{t('assistantPage.save')}</Btn>
        {saved && <span style={{ fontSize: 11.5, color: 'var(--ol-ok)' }}>{t('assistantPage.saved')}</span>}
      </div>
    </>
  );
}

function MemoryBody() {
  const { t } = useTranslation();
  const [memory, setMemory] = useState('');
  const [user, setUser] = useState('');
  const [savedKey, setSavedKey] = useState<'memory' | 'user' | null>(null);
  useEffect(() => {
    void assistantReadMemoryFiles().then(f => { setMemory(f.memory); setUser(f.user); }).catch(() => undefined);
  }, []);
  const save = async (target: 'memory' | 'user', content: string) => {
    try { await assistantWriteMemoryFile(target, content); setSavedKey(target); setTimeout(() => setSavedKey(null), 1600); } catch { /* ignore */ }
  };
  return (
    <>
      <div style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)', marginBottom: 5 }}>{t('assistantPage.memory.userLabel')}</div>
      <textarea style={{ ...textAreaStyle, minHeight: 60 }} value={user} onChange={e => setUser(e.target.value)} spellCheck={false} />
      <div style={{ display: 'flex', gap: 8, margin: '8px 0 14px', alignItems: 'center' }}>
        <Btn variant="soft" size="sm" onClick={() => void save('user', user)}>{t('assistantPage.save')}</Btn>
        <Btn variant="ghost" size="sm" onClick={() => { setUser(''); void save('user', ''); }}>{t('assistantPage.memory.clear')}</Btn>
        {savedKey === 'user' && <span style={{ fontSize: 11.5, color: 'var(--ol-ok)' }}>{t('assistantPage.saved')}</span>}
      </div>
      <div style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)', marginBottom: 5 }}>{t('assistantPage.memory.memoryLabel')}</div>
      <textarea style={{ ...textAreaStyle, minHeight: 60 }} value={memory} onChange={e => setMemory(e.target.value)} spellCheck={false} />
      <div style={{ display: 'flex', gap: 8, marginTop: 8, alignItems: 'center' }}>
        <Btn variant="soft" size="sm" onClick={() => void save('memory', memory)}>{t('assistantPage.save')}</Btn>
        <Btn variant="ghost" size="sm" onClick={() => { setMemory(''); void save('memory', ''); }}>{t('assistantPage.memory.clear')}</Btn>
        {savedKey === 'memory' && <span style={{ fontSize: 11.5, color: 'var(--ol-ok)' }}>{t('assistantPage.saved')}</span>}
      </div>
    </>
  );
}

function ModelBody({ prefs, refresh }: { prefs: ReturnType<typeof useHotkeySettings>['prefs']; refresh: () => Promise<void> }) {
  const { t } = useTranslation();
  const [customBaseUrl, setCustomBaseUrl] = useState(prefs?.assistantCustomBaseUrl ?? '');
  const [apiKey, setApiKey] = useState('');
  const [apiKeyDirty, setApiKeyDirty] = useState(false);
  const [apiKeyConfigured, setApiKeyConfigured] = useState(false);
  const [model, setModel] = useState(prefs?.assistantModelId ?? '');
  const [expertModel, setExpertModel] = useState(prefs?.assistantExpertModelId ?? '');
  const [aux, setAux] = useState(prefs?.assistantAuxModelId ?? '');
  const [available, setAvailable] = useState<string[]>([]);
  const [fetching, setFetching] = useState(false);
  const [err, setErr] = useState('');
  useEffect(() => {
    setCustomBaseUrl(prefs?.assistantCustomBaseUrl ?? '');
    setModel(prefs?.assistantModelId ?? '');
    setExpertModel(prefs?.assistantExpertModelId ?? '');
    setAux(prefs?.assistantAuxModelId ?? '');
  }, [prefs?.assistantCustomBaseUrl, prefs?.assistantModelId, prefs?.assistantExpertModelId, prefs?.assistantAuxModelId]);
  useEffect(() => {
    void assistantGetModelSourceStatus()
      .then(status => setApiKeyConfigured(status.apiKeyConfigured))
      .catch(() => undefined);
  }, []);
  const pull = async () => {
    setErr(''); setFetching(true);
    try {
      const res = await assistantListModels();
      setAvailable([...res.models].sort((a, b) => rankModel(b) - rankModel(a)));
    } catch (e) { setErr(String(e)); } finally { setFetching(false); }
  };
  const saveCustomBaseUrl = async (v: string) => { setCustomBaseUrl(v); await setAssistantCustomBaseUrl(v); await refresh(); };
  const saveApiKey = async () => {
    if (!apiKeyDirty) return;
    await setAssistantApiKey(apiKey);
    setApiKey('');
    setApiKeyDirty(false);
    setApiKeyConfigured(apiKey.trim().length > 0);
  };
  const saveModel = async (v: string) => { setModel(v); await setAssistantModelId(v); await refresh(); };
  const saveExpertModel = async (v: string) => { setExpertModel(v); await setAssistantExpertModelId(v); await refresh(); };
  const saveAux = async (v: string) => { setAux(v); await setAssistantAuxModelId(v); await refresh(); };
  const renderModelPicker = (selected: string, save: (value: string) => Promise<void>) => available.length > 0 && (
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginBottom: 12 }}>
      {available.map(m => (
        <button key={m} onClick={() => void save(m)} style={{
          fontSize: 11, fontFamily: 'var(--ol-font-mono)', padding: '4px 9px', borderRadius: 999,
          border: `0.5px solid ${m === selected ? 'var(--ol-blue)' : 'var(--ol-line-strong)'}`,
          background: m === selected ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
          color: m === selected ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)', cursor: 'pointer',
        }}>{isRecommended(m) ? `★ ${m}` : m}</button>
      ))}
    </div>
  );
  return (
    <>
      <div style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)', marginBottom: 5 }}>{t('assistantPage.model.sourceTitle')}</div>
      <div style={{ display: 'flex', gap: 8, marginBottom: 6, flexWrap: 'wrap' }}>
        <input
          style={inputStyle}
          value={customBaseUrl}
          placeholder={t('assistantPage.model.baseUrlPlaceholder')}
          onChange={e => setCustomBaseUrl(e.target.value)}
          onBlur={() => void saveCustomBaseUrl(customBaseUrl)}
        />
      </div>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center', marginBottom: 6, flexWrap: 'wrap' }}>
        <input
          type="password"
          style={inputStyle}
          value={apiKey}
          placeholder={apiKeyConfigured ? t('assistantPage.model.apiKeyConfigured') : t('assistantPage.model.apiKeyPlaceholder')}
          onChange={e => { setApiKey(e.target.value); setApiKeyDirty(true); }}
          onBlur={() => void saveApiKey()}
        />
        <Pill>{apiKeyConfigured ? t('assistantPage.model.apiKeyConfigured') : t('assistantPage.model.apiKeyMissing')}</Pill>
      </div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginBottom: 14 }}>{t('assistantPage.model.sourceHint')}</div>
      <label style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)' }}>{t('assistantPage.model.quickLabel')}</label>
      <div style={{ display: 'flex', gap: 8, margin: '5px 0 4px', flexWrap: 'wrap' }}>
        <input style={inputStyle} value={model} placeholder={t('assistantPage.model.mainPlaceholder')} onChange={e => setModel(e.target.value)} onBlur={() => void saveModel(model)} />
        <Btn variant="soft" size="sm" onClick={() => void pull()} disabled={fetching}>{fetching ? t('assistantPage.model.pulling') : t('assistantPage.model.pull')}</Btn>
      </div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginBottom: 8 }}>{t('assistantPage.model.quickHint')}</div>
      {err && <div style={{ fontSize: 11.5, color: 'var(--ol-err)', marginBottom: 8 }}>{err}</div>}
      {renderModelPicker(model, saveModel)}
      <label style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)' }}>{t('assistantPage.model.expertLabel')}</label>
      <div style={{ display: 'flex', gap: 8, margin: '5px 0 4px', flexWrap: 'wrap' }}>
        <input style={inputStyle} value={expertModel} placeholder={t('assistantPage.model.mainPlaceholder')} onChange={e => setExpertModel(e.target.value)} onBlur={() => void saveExpertModel(expertModel)} />
        <Btn variant="soft" size="sm" onClick={() => void pull()} disabled={fetching}>{fetching ? t('assistantPage.model.pulling') : t('assistantPage.model.pull')}</Btn>
      </div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginBottom: 8 }}>{t('assistantPage.model.expertHint')}</div>
      {renderModelPicker(expertModel, saveExpertModel)}
      <label style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)' }}>{t('assistantPage.model.auxLabel')}</label>
      <input style={{ ...inputStyle, marginTop: 5 }} value={aux} placeholder={t('assistantPage.model.mainPlaceholder')} onChange={e => setAux(e.target.value)} onBlur={() => void saveAux(aux)} />
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 4 }}>{t('assistantPage.model.auxHint')}</div>
    </>
  );
}

function BehaviorBody({ prefs, refresh }: { prefs: ReturnType<typeof useHotkeySettings>['prefs']; refresh: () => Promise<void> }) {
  const { t } = useTranslation();
  const autoSpeak = prefs?.assistantAutoSpeak ?? true;
  const cloudTts = prefs?.assistantCloudTts ?? false;
  const resetMin = prefs?.assistantResetMinutes ?? 5;
  return (
    <>
      <ToggleRow label={t('assistantPage.behavior.autoSpeak')} desc={t('assistantPage.behavior.autoSpeakDesc')} on={autoSpeak}
        onToggle={async () => { await setAssistantAutoSpeak(!autoSpeak); await refresh(); }} />
      <ToggleRow label={t('assistantPage.behavior.cloudTts')} desc={t('assistantPage.behavior.cloudTtsDesc')} on={cloudTts}
        onToggle={async () => { await setAssistantCloudTts(!cloudTts); await refresh(); }} />
      <div style={{ display: 'flex', alignItems: 'center', gap: 12, paddingTop: 12 }}>
        <div style={{ flex: 1 }}>
          <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>{t('assistantPage.behavior.resetMinutes')}</div>
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 2 }}>{t('assistantPage.behavior.resetMinutesDesc')}</div>
        </div>
        <input type="number" min={1} max={120} defaultValue={resetMin}
          onBlur={async e => { const v = Math.max(1, Math.min(120, Number(e.target.value) || 5)); await setAssistantResetMinutes(v); await refresh(); }}
          style={{ ...inputStyle, width: 72, flex: 'none', textAlign: 'center' }} />
      </div>
    </>
  );
}

function UsageBody() {
  const { t } = useTranslation();
  const [summary, setSummary] = useState<UsageSummary | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmReset, setConfirmReset] = useState(false);
  const reload = async () => {
    try { setSummary(await getUsageSummary()); } catch { setSummary(null); }
  };
  useEffect(() => {
    void reload();
  }, []);
  const reset = async () => {
    setBusy(true);
    try {
      setSummary(await resetUsage());
      setConfirmReset(false);
    } finally {
      setBusy(false);
    }
  };
  if (!summary) return <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>;
  const totalTokens = summary.llmTotalTokens || summary.llmPromptTokens + summary.llmCompletionTokens;
  return (
    <>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(170px, 1fr))', gap: 8 }}>
        <UsageMetric
          label={t('assistantPage.usage.llmTitle')}
          value={t('assistantPage.usage.tokenValue', { input: formatInteger(summary.llmPromptTokens), output: formatInteger(summary.llmCompletionTokens), total: formatInteger(totalTokens) })}
          cost={
            (summary.llmCacheHitRatio ?? 0) > 0
              ? `${formatCny(summary.llmCostCny)} · ${t('speedDoctor.prefixCacheRatio', { pct: Math.round((summary.llmCacheHitRatio ?? 0) * 100) })}`
              : formatCny(summary.llmCostCny)
          }
        />
        <UsageMetric
          label={t('assistantPage.usage.asrTitle')}
          value={formatUsageDuration(summary.asrSeconds)}
          cost={formatCny(summary.asrCostCny)}
        />
        <UsageMetric
          label={t('assistantPage.usage.ttsTitle')}
          value={t('assistantPage.usage.ttsFree')}
          cost={formatCny(summary.ttsCostCny)}
        />
        <UsageMetric
          label={t('assistantPage.usage.totalTitle')}
          value={formatCny(summary.totalCostCny)}
          cost={t('assistantPage.usage.estimate')}
        />
      </div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, marginTop: 10, flexWrap: 'wrap' }}>
        <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.55 }}>{t('assistantPage.usage.priceNote')}</div>
        <Btn variant="ghost" size="sm" onClick={() => setConfirmReset(true)} disabled={busy}>{t('assistantPage.usage.reset')}</Btn>
      </div>
      {confirmReset && (
        <UsageResetModal
          busy={busy}
          onCancel={() => setConfirmReset(false)}
          onConfirm={() => void reset()}
        />
      )}
    </>
  );
}

function UsageMetric({ label, value, cost }: { label: string; value: string; cost: string }) {
  return (
    <div style={{ background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-md)', padding: '10px 12px', minWidth: 0 }}>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', fontWeight: 650 }}>{label}</div>
      <div style={{ fontSize: 12.5, color: 'var(--ol-ink)', fontWeight: 700, marginTop: 5, overflowWrap: 'anywhere' }}>{value}</div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-3)', marginTop: 4 }}>{cost}</div>
    </div>
  );
}

function UsageResetModal({ busy, onCancel, onConfirm }: { busy: boolean; onCancel: () => void; onConfirm: () => void }) {
  const { t } = useTranslation();
  return (
    <div
      role="presentation"
      onMouseDown={onCancel}
      style={{ position: 'fixed', inset: 0, zIndex: 80, display: 'grid', placeItems: 'center', background: 'rgba(15,23,42,0.18)', padding: 20 }}
    >
      <Card padding={16} style={{ width: 'min(360px, 100%)', boxShadow: 'var(--ol-shadow-md)' }}>
        <div role="dialog" aria-modal="true" onMouseDown={event => event.stopPropagation()}>
          <div style={{ fontSize: 14, fontWeight: 700, color: 'var(--ol-ink)' }}>{t('assistantPage.usage.resetTitle')}</div>
          <div style={{ marginTop: 10, fontSize: 12.5, lineHeight: 1.6, color: 'var(--ol-ink-3)' }}>{t('assistantPage.usage.resetMessage')}</div>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 16 }}>
            <Btn size="sm" variant="ghost" onClick={onCancel} disabled={busy}>{t('common.cancel')}</Btn>
            <Btn size="sm" variant="primary" onClick={onConfirm} disabled={busy}>{t('assistantPage.usage.resetConfirm')}</Btn>
          </div>
        </div>
      </Card>
    </div>
  );
}

function SkillsBody() {
  const { t } = useTranslation();
  const [skills, setSkills] = useState<AssistantSkillSummary[]>([]);
  const [openName, setOpenName] = useState<string | null>(null);
  const [detail, setDetail] = useState<AssistantSkill | null>(null);
  const [body, setBody] = useState('');
  const reload = () => { void assistantListSkills().then(setSkills).catch(() => setSkills([])); };
  useEffect(reload, []);
  const open = async (name: string) => {
    if (openName === name) { setOpenName(null); setDetail(null); return; }
    setOpenName(name);
    try { const sk = await assistantViewSkill(name); setDetail(sk); setBody(sk.body); } catch { setDetail(null); }
  };
  const toggleEnabled = async (sk: AssistantSkill) => {
    const flipped = flipEnabledFrontmatter(sk.body, !sk.enabled);
    await assistantWriteSkill(sk.name, flipped);
    if (detail?.name === sk.name) { setDetail({ ...sk, enabled: !sk.enabled, body: flipped }); setBody(flipped); }
    reload();
  };
  const saveBody = async (name: string) => { const u = await assistantWriteSkill(name, body); setDetail(u); reload(); };
  return (
    <>
      <div style={{ display: 'flex', justifyContent: 'flex-end', marginBottom: 8 }}>
        <Btn variant="ghost" size="sm" onClick={() => void revealAssistantSkillsDir().catch(() => undefined)}>{t('assistantPage.skills.openFolder')}</Btn>
      </div>
      {skills.length === 0 ? (
        <div style={{ fontSize: 12, color: 'var(--ol-ink-4)', padding: '10px 0', textAlign: 'center', lineHeight: 1.7 }}>{t('assistantPage.skills.empty')}</div>
      ) : (
        <div style={{ display: 'grid', gap: 8 }}>
          {skills.map(sk => (
            <div key={sk.name} style={{ background: 'var(--ol-surface-2)', borderRadius: 'var(--ol-r-md)', padding: '10px 12px' }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                <button onClick={() => void open(sk.name)} style={{ flex: 1, minWidth: 0, textAlign: 'left', background: 'none', border: 'none', cursor: 'pointer', padding: 0 }}>
                  <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>{sk.name}</div>
                  <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 2 }}>{sk.description}</div>
                </button>
                <Pill tone={sk.enabled ? 'ok' : 'outline'} size="sm">{sk.enabled ? t('assistantPage.skills.on') : t('assistantPage.skills.off')}</Pill>
              </div>
              {openName === sk.name && detail && (
                <div style={{ marginTop: 10, borderTop: '0.5px solid var(--ol-line)', paddingTop: 10 }}>
                  {detail.allowedCommands.length > 0 && (
                    <div style={{ fontSize: 11, color: 'var(--ol-ink-3)', marginBottom: 8 }}>
                      {t('assistantPage.skills.allowedCommands')}: <span style={{ fontFamily: 'var(--ol-font-mono)' }}>{detail.allowedCommands.join(', ')}</span>
                    </div>
                  )}
                  <textarea style={{ ...textAreaStyle, minHeight: 110 }} value={body} onChange={e => setBody(e.target.value)} spellCheck={false} />
                  <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                    <Btn variant="soft" size="sm" onClick={() => void saveBody(sk.name)}>{t('assistantPage.save')}</Btn>
                    <Btn variant="ghost" size="sm" onClick={() => void toggleEnabled(detail)}>{detail.enabled ? t('assistantPage.skills.disable') : t('assistantPage.skills.enable')}</Btn>
                  </div>
                </div>
              )}
            </div>
          ))}
        </div>
      )}
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 10, lineHeight: 1.6 }}>{t('assistantPage.skills.hint')}</div>
    </>
  );
}

// ── 小组件与工具 ──
function ToggleRow({ label, desc, on, onToggle }: { label: string; desc: string; on: boolean; onToggle: () => void }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 12, padding: '10px 0', borderBottom: '0.5px solid var(--ol-line)' }}>
      <div style={{ flex: 1 }}>
        <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>{label}</div>
        <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 2 }}>{desc}</div>
      </div>
      <button onClick={onToggle} aria-pressed={on} style={{
        width: 40, height: 23, borderRadius: 999, border: 'none', cursor: 'pointer', position: 'relative',
        background: on ? 'var(--ol-ok)' : 'var(--ol-line-strong)', transition: 'background var(--ol-motion-quick)',
      }}>
        <span style={{ position: 'absolute', top: 2, left: on ? 19 : 2, width: 19, height: 19, borderRadius: '50%', background: '#fff', transition: 'left var(--ol-motion-quick)', boxShadow: 'var(--ol-shadow-sm)' }} />
      </button>
    </div>
  );
}

function formatShort(iso: string): string {
  try { return new Date(iso).toLocaleString(undefined, { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }); }
  catch { return iso; }
}
function safeFileName(value: string): string {
  return (value || 'assistant-session')
    .trim()
    .replace(/[\\/:*?"<>|]+/g, '-')
    .replace(/\s+/g, '-')
    .slice(0, 80) || 'assistant-session';
}
function formatBytes(value: number): string {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / 1024 / 1024).toFixed(1)} MB`;
}
function formatInteger(value: number): string {
  return Math.round(value).toLocaleString();
}
function formatCny(value: number): string {
  return `¥${value.toFixed(4)}`;
}
function formatUsageDuration(seconds: number): string {
  const safeSeconds = Math.max(0, Math.round(seconds));
  const hours = Math.floor(safeSeconds / 3600);
  const minutes = Math.floor((safeSeconds % 3600) / 60);
  return `${hours}:${String(minutes).padStart(2, '0')}`;
}
function rankModel(m: string): number {
  const l = m.toLowerCase();
  if (l.includes('seed-2') || l.includes('seed2')) return 100;
  if (l.includes('seed-1-6') || l.includes('seed-1.6')) return 90;
  if (l.includes('doubao-seed')) return 80;
  if (l.includes('doubao')) return 50;
  return 0;
}
function isRecommended(m: string): boolean { return rankModel(m) >= 90; }
function flipEnabledFrontmatter(body: string, enabled: boolean): string {
  const line = `enabled: ${enabled}`;
  if (/^enabled:\s*(true|false)\s*$/m.test(body)) return body.replace(/^enabled:\s*(true|false)\s*$/m, line);
  const fmEnd = body.indexOf('\n---', 3);
  if (body.startsWith('---') && fmEnd > 0) return `${body.slice(0, fmEnd)}\n${line}${body.slice(fmEnd)}`;
  return `---\n${line}\n---\n${body}`;
}

const composerIconButtonStyle: React.CSSProperties = {
  position: 'absolute',
  left: 8,
  bottom: 7,
  width: 28,
  height: 28,
  borderRadius: '50%',
  border: '0.5px solid var(--ol-line)',
  background: 'var(--ol-surface)',
  color: 'var(--ol-ink-3)',
  cursor: 'pointer',
  fontSize: 18,
  lineHeight: '26px',
  zIndex: 1,
};

const confirmButtonStyle: React.CSSProperties = {
  border: '0.5px solid var(--ol-blue-ring)',
  background: 'var(--ol-surface)',
  borderRadius: 'var(--ol-r-sm)',
  padding: '4px 9px',
  color: 'var(--ol-accent-text)',
  fontSize: 12,
  fontFamily: 'inherit',
  fontWeight: 700,
  cursor: 'pointer',
};

const voiceRecordingStyle: React.CSSProperties = {
  marginBottom: 8,
  padding: 10,
  borderRadius: 'var(--ol-r-md)',
  border: '0.5px solid var(--ol-line)',
  background: 'var(--ol-surface-2)',
  display: 'grid',
  gap: 8,
};

const voiceRecordingTopStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 8,
  color: 'var(--ol-ink-2)',
  fontSize: 12,
  fontWeight: 650,
};

const voiceRecordingDotStyle: React.CSSProperties = {
  width: 8,
  height: 8,
  borderRadius: 99,
  background: 'var(--ol-rec)',
  boxShadow: '0 0 0 4px rgba(239,68,68,0.12)',
};

const voiceLevelTrackStyle: React.CSSProperties = {
  height: 4,
  width: '100%',
  background: 'rgba(0,0,0,0.06)',
  borderRadius: 2,
  overflow: 'hidden',
};

const voiceLevelFillStyle: React.CSSProperties = {
  height: '100%',
  background: 'var(--ol-rec)',
  transition: 'width 0.08s var(--ol-motion-quick)',
};

const voiceTranscriptStyle: React.CSSProperties = {
  display: 'grid',
  gap: 3,
  minHeight: 34,
  color: 'var(--ol-ink-3)',
  fontSize: 12,
  lineHeight: 1.5,
  whiteSpace: 'pre-wrap',
};

const voiceTranscriptLabelStyle: React.CSSProperties = {
  color: 'var(--ol-ink-4)',
  fontSize: 10.5,
  fontWeight: 650,
};
