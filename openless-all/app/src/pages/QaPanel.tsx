// QaPanel.tsx — 划词追问浮窗 v2（issue #118 v2）。
//
// 触发链路（v2 双 hotkey）：
//   1) 用户按 Cmd+1（默认）→ 后端 toggle 浮窗可见性。
//      显示时发 `qa:state { kind: "idle", messages: [] }`。
//   2) 浮窗可见时，用户按 rightOption（主听写键的复用）→ 录音；
//      再按一次 → ASR + LLM；后端推 `qa:state { kind: "answer", messages: [...] }`。
//   3) 答案后用户可继续按 Option 多轮提问，messages 累积。
//
// 关闭：Esc / Close 按钮 / 再按 Cmd+1 → qa_window_dismiss → 后端清历史 + 隐藏窗口。
// **不再自动关**（v1 的 blur / 30s 超时去掉）：用户多轮思考时浮窗保持。

import { useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  getSettings,
  isTauri,
  qaReplaceRewritePreview,
  qaSpeakText,
  qaSubmitTextQuestion,
  readAloudStatus,
  readAloudStop,
  readAloudText,
  qaWindowDismiss,
  qaWindowPin,
} from '../lib/ipc';
import type { QaChatMessage, QaStatePayload, UserPreferences } from '../lib/types';
import { getHotkeyBindingLabel } from '../lib/hotkey';
import { renderQaMarkdown, renderQaPlainText } from '../lib/qaMarkdown';
import {
  cacheTermExplanation,
  classifySelection,
  getCachedTermExplanation,
  quickActionsFor,
  splitTldr,
  stripFormatDirectives,
  QA_FOLLOWUPS,
  type QuickAction,
} from '../lib/qaQuickActions';

const SELECTION_PREVIEW_MAX = 60;

type Status = 'idle' | 'recording' | 'thinking' | 'error';

export function QaPanel() {
  const { t, i18n } = useTranslation();
  const [messages, setMessages] = useState<QaChatMessage[]>([]);
  const [status, setStatus] = useState<Status>('idle');
  const [errorMsg, setErrorMsg] = useState<string>('');
  // 浏览器 dev 没有后端事件,种一段演示选区让快捷动作条可联调。
  const [selectionPreview, setSelectionPreview] = useState<string>(() =>
    isTauri ? '' : 'Sandboxing is a security mechanism that isolates running programs to limit the damage they can do.',
  );
  const [pinned, setPinned] = useState(false);
  const [rewritePreviewReady, setRewritePreviewReady] = useState(false);
  const [replaceBusy, setReplaceBusy] = useState(false);
  const [replaceMessage, setReplaceMessage] = useState<string>('');
  /** 流式 LLM 答案：answer_delta 累积、answer 事件来时清空（最终内容已落到 messages）。 */
  const [streamingAnswer, setStreamingAnswer] = useState<string>('');
  /** 录音电平：0..1。后端每帧 33ms 通过 qa:level emit。详见 issue #162。 */
  const [level, setLevel] = useState<number>(0);
  /** 用户当前的录音热键 label（如 "右 Option" / "Right Alt"）。issue #205：
   *  原版硬编码 "Option"，Windows 用户没这个键，文案失真。读 prefs 后由 i18n
   *  插值动态显示，平台与用户配置都能跟上。 */
  const [recordHotkeyLabel, setRecordHotkeyLabel] = useState<string>(() =>
    i18n.t('hotkey.fallback'),
  );
  /** 下钻面包屑:选区 › 词1 › 词2。点击滚动到对应锚点。 */
  const [crumbs, setCrumbs] = useState<string[]>([]);
  /** 缓存命中的词解释:本地气泡,追加在消息流末尾(带「缓存」标)。 */
  const [extraBubbles, setExtraBubbles] = useState<Array<{ term: string; content: string }>>([]);
  /** 前情折叠:超过 6 条时旧轮次折叠,点击展开。 */
  const [historyExpanded, setHistoryExpanded] = useState(false);
  /** 正在等待回答的下钻词:answer 到达时把回答写进词解释缓存。 */
  const pendingDrillTerm = useRef<string | null>(null);
  /** 一键即答:面板带着选区打开时自动执行第一动作,语音留给追问。可用 ⚡ 关。 */
  const [autoAnswer, setAutoAnswer] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem('openless:qa-auto-answer') !== '0';
    } catch {
      return true;
    }
  });
  const autoAskRef = useRef<(selection: string) => void>(() => undefined);
  /** 正在整段朗读的回答 key(m-<idx>/c-<idx>);null=没有。轮询到播完自动清。 */
  const [readingKey, setReadingKey] = useState<string | null>(null);
  const tRef = useRef(t);
  tRef.current = t;

  useEffect(() => {
    if (readingKey === null) return undefined;
    const timer = window.setInterval(() => {
      void readAloudStatus()
        .then(status => {
          if (!status.reading) setReadingKey(null);
        })
        .catch(() => setReadingKey(null));
    }, 800);
    return () => window.clearInterval(timer);
  }, [readingKey]);

  // ── 后端事件订阅（mount 时订阅一次，永不重订阅）──────────────────
  useEffect(() => {
    if (!isTauri) return;
    let unlistenState: (() => void) | undefined;
    let unlistenDismiss: (() => void) | undefined;
    let unlistenLevel: (() => void) | undefined;
    let unlistenPrefs: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        const stateHandle = await listen<QaStatePayload>('qa:state', event => {
          const payload = event.payload;
          if (payload.messages) {
            setMessages(payload.messages);
          }
          // 选区预览粘住:idle(开面板)/recording 都带值;后续 thinking/answer
          // 不再清空,快捷动作条在多轮之间保持可用。
          if (payload.selection_preview !== undefined) {
            setSelectionPreview(payload.selection_preview ?? '');
          }
          switch (payload.kind) {
            case 'idle':
              setStatus('idle');
              setErrorMsg('');
              setCrumbs([]);
              setExtraBubbles([]);
              setHistoryExpanded(false);
              pendingDrillTerm.current = null;
              // 一键即答:带选区的全新面板(消息为空)→ 自动执行第一动作。
              if ((payload.selection_preview ?? '').trim() && (payload.messages?.length ?? 0) === 0) {
                const sel = payload.selection_preview ?? '';
                window.setTimeout(() => autoAskRef.current(sel), 150);
              }
              setStreamingAnswer('');
              setRewritePreviewReady(false);
              setReplaceBusy(false);
              setReplaceMessage('');
              setLevel(0);
              break;
            case 'recording':
              setStatus('recording');
              setErrorMsg('');
              setStreamingAnswer('');
              setRewritePreviewReady(false);
              setReplaceBusy(false);
              setReplaceMessage('');
              break;
            case 'loading':
              // ASR 在 finalize、user message 还没 push 的过渡帧。提前切到 thinking
              // 视图避免 UI 卡 recording 几百 ms 反馈缺失。详见 issue #161。
              setStatus('thinking');
              setErrorMsg('');
              setStreamingAnswer('');
              setRewritePreviewReady(false);
              setReplaceBusy(false);
              setReplaceMessage('');
              setLevel(0);
              break;
            case 'thinking':
              setStatus('thinking');
              setErrorMsg('');
              setStreamingAnswer('');
              setRewritePreviewReady(false);
              setReplaceBusy(false);
              setReplaceMessage('');
              setLevel(0);
              break;
            case 'answer_delta':
              // 流式增量。仍保持 thinking 状态——直到 answer 事件落定后才回 idle。
              if (payload.chunk) {
                setStreamingAnswer(prev => prev + payload.chunk);
              }
              break;
            case 'answer':
            case 'preview_ready':
              setStatus('idle');
              setErrorMsg('');
              // 下钻回答落缓存:同一个词下次点击零成本。
              if (pendingDrillTerm.current && payload.messages?.length) {
                const last = payload.messages[payload.messages.length - 1];
                if (last.role === 'assistant') {
                  cacheTermExplanation(pendingDrillTerm.current, last.content);
                }
                pendingDrillTerm.current = null;
              }
              // messages 已被上面的 setMessages 落定，清掉流式 buffer 避免和最终气泡重影。
              setStreamingAnswer('');
              setRewritePreviewReady(payload.kind === 'preview_ready' || Boolean(payload.rewrite_preview));
              setReplaceBusy(false);
              setReplaceMessage('');
              setLevel(0);
              break;
            case 'replace_requested':
              setReplaceBusy(true);
              setReplaceMessage(payload.message ?? tRef.current('qa.replaceRequested'));
              break;
            case 'replace_inserted':
              setReplaceBusy(false);
              setRewritePreviewReady(false);
              setReplaceMessage(payload.message ?? tRef.current('qa.replaceInserted'));
              break;
            case 'replace_copied':
              setReplaceBusy(false);
              setRewritePreviewReady(false);
              setReplaceMessage(payload.message ?? tRef.current('qa.replaceCopied'));
              break;
            case 'replace_failed':
              setReplaceBusy(false);
              setRewritePreviewReady(true);
              setReplaceMessage(payload.message ?? tRef.current('qa.replaceFailed'));
              break;
            case 'error':
              setStatus('error');
              setErrorMsg(payload.error ?? tRef.current('qa.error'));
              setStreamingAnswer('');
              setRewritePreviewReady(false);
              setReplaceBusy(false);
              setReplaceMessage('');
              setLevel(0);
              break;
          }
        });
        const dismissHandle = await listen<unknown>('qa:dismiss', () => {
          setPinned(false);
          void qaWindowDismiss();
        });
        // qa:level — 录音电平，节流 ~33ms/帧。详见 issue #162。
        const levelHandle = await listen<{ level: number }>('qa:level', event => {
          setLevel(event.payload.level ?? 0);
        });
        // prefs:changed — 后端在 set_settings 后广播。issue #205：QA 浮窗在独立
        // webview，没有 HotkeySettingsContext；如果用户在主窗口改了录音键，
        // 浮窗里的 "{recordHotkey}" 文案必须立刻跟上，否则会一直停在旧值。
        const prefsHandle = await listen<UserPreferences>('prefs:changed', event => {
          setRecordHotkeyLabel(getHotkeyBindingLabel(event.payload?.hotkey));
        });
        if (cancelled) {
          stateHandle();
          dismissHandle();
          levelHandle();
          prefsHandle();
        } else {
          unlistenState = stateHandle;
          unlistenDismiss = dismissHandle;
          unlistenLevel = levelHandle;
          unlistenPrefs = prefsHandle;
        }
      } catch (error) {
        console.error('[QaPanel] listener setup failed', error);
      }
    })();
    return () => {
      cancelled = true;
      unlistenState?.();
      unlistenDismiss?.();
      unlistenLevel?.();
      unlistenPrefs?.();
    };
  }, []);

  // ── Esc 关闭 ────────────────────────────────────────────────────────
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        void qaWindowDismiss();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);

  // ── 读取用户当前的录音热键 label，给 i18n 插值用（issue #205）。
  // QaPanel 跑在独立 webview（label="qa"），没有 HotkeySettingsContext
  // 注入，所以直接走 IPC 拿一次 prefs。语言切换时 i18n.t('hotkey.fallback')
  // 也要跟着重算，所以 i18n.language 入依赖。
  useEffect(() => {
    if (!isTauri) {
      setRecordHotkeyLabel(i18n.t('hotkey.fallback'));
      return;
    }
    let cancelled = false;
    void getSettings()
      .then(prefs => {
        if (cancelled) return;
        setRecordHotkeyLabel(getHotkeyBindingLabel(prefs.hotkey));
      })
      .catch(err => {
        console.warn('[QaPanel] load hotkey label failed', err);
      });
    return () => {
      cancelled = true;
    };
  }, [i18n.language]);

  const onTogglePin = () => {
    const next = !pinned;
    setPinned(next);
    void qaWindowPin(next);
  };

  const onClose = () => {
    void qaWindowDismiss();
  };

  const onReplaceSelection = async () => {
    setReplaceBusy(true);
    setReplaceMessage(t('qa.replaceRequested'));
    try {
      const result = await qaReplaceRewritePreview();
      if (!isTauri) {
        setReplaceBusy(false);
        setRewritePreviewReady(false);
        setReplaceMessage(
          result === 'inserted' || result === 'pasteSent'
            ? t('qa.replaceInserted')
            : t('qa.replaceCopied'),
        );
      }
    } catch (error) {
      console.error('[QaPanel] replace rewrite preview failed', error);
      setReplaceBusy(false);
      setRewritePreviewReady(true);
      setReplaceMessage(t('qa.replaceFailed'));
    }
  };

  // ── 文字指令提问(快捷动作/追问/下钻共用)。浏览器 dev 用本地模拟联调 UI。 ──
  const submitText = (question: string) => {
    if (status !== 'idle' || !question.trim()) return;
    if (!isTauri) {
      setMessages(prev => [...prev, { role: 'user', content: question }]);
      setStatus('thinking');
      window.setTimeout(() => {
        setMessages(prev => [
          ...prev,
          {
            role: 'assistant',
            content: 'TL;DR: 这是浏览器联调用的演示回答。\n\n它和 [[沙箱]]、[[权限模型]] 两个概念相关。\n\n- 要点一：演示列表\n- 要点二：演示样式',
          },
        ]);
        setStatus('idle');
      }, 500);
      return;
    }
    void qaSubmitTextQuestion(question).catch(error => {
      console.error('[QaPanel] submit text question failed', error);
    });
  };

  const onQuickAction = (action: QuickAction) => {
    submitText(t(action.promptKey));
  };

  // 自动即答走与 chip 完全相同的路径;开关关闭时什么都不做。
  autoAskRef.current = (selection: string) => {
    if (!autoAnswer) return;
    const [first] = quickActionsFor(classifySelection(selection));
    if (first) submitText(t(first.promptKey));
  };

  const onToggleAutoAnswer = () => {
    setAutoAnswer(prev => {
      const next = !prev;
      try {
        window.localStorage.setItem('openless:qa-auto-answer', next ? '1' : '0');
      } catch {
        // localStorage 不可用:开关仅本次生效
      }
      return next;
    });
  };

  /** [[关联词]] 点击下钻:缓存命中直接出本地气泡,未命中走一轮 LLM。 */
  const onDrillTerm = (term: string) => {
    const clean = term.trim();
    if (!clean) return;
    setCrumbs(prev => (prev[prev.length - 1] === clean ? prev : [...prev, clean]));
    const cached = getCachedTermExplanation(clean);
    if (cached) {
      setExtraBubbles(prev => [...prev, { term: clean, content: cached }]);
      return;
    }
    pendingDrillTerm.current = clean;
    submitText(t('qa.quick.term.prompt', { term: clean }));
  };

  /** 回答整段朗读:同一条=停;换一条=停旧读新(走语音朗读长文引擎)。 */
  const onToggleReadAnswer = (key: string, content: string) => {
    if (readingKey === key) {
      void readAloudStop();
      setReadingKey(null);
      return;
    }
    void readAloudText(content)
      .then(() => setReadingKey(key))
      .catch(error => console.error('[QaPanel] read answer failed', error));
  };

  /** 面包屑点击:滚到该词的提问/缓存气泡锚点。 */
  const scrollToTerm = (term: string) => {
    const el = scrollRef.current?.querySelector(`[data-anchor-term="${CSS.escape(term)}"]`);
    el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  // ── 自动滚动到底（新消息进来时）────────────────────────────────────
  const scrollRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, status, extraBubbles]);

  return (
    <div style={shellStyle}>
      <Toolbar
        pinned={pinned}
        onTogglePin={onTogglePin}
        onClose={onClose}
        autoAnswer={autoAnswer}
        onToggleAutoAnswer={onToggleAutoAnswer}
      />
      {crumbs.length > 0 && (
        <div style={crumbBarStyle}>
          <span style={{ color: 'var(--ol-ink-4)' }}>{t('qa.crumbRoot')}</span>
          {crumbs.map((term, i) => (
            <span key={`${term}-${i}`} style={{ display: 'inline-flex', alignItems: 'center', gap: 4, minWidth: 0 }}>
              <span aria-hidden style={{ color: 'var(--ol-ink-5)' }}>›</span>
              <button type="button" style={crumbBtnStyle} onClick={() => scrollToTerm(term)}>
                {term}
              </button>
            </span>
          ))}
        </div>
      )}
      <div ref={scrollRef} style={contentStyle}>
        {messages.length === 0 && status === 'idle' && (
          <>
            <EmptyHint t={t} recordHotkey={recordHotkeyLabel} />
            {selectionPreview.trim() && (
              <QuickActionsBar
                actions={quickActionsFor(classifySelection(selectionPreview))}
                onAction={onQuickAction}
                hint={t('qa.quickHint')}
                speakText={selectionPreview}
              />
            )}
          </>
        )}
        {messages.length === 0 && status === 'recording' && (
          <RecordingHeader
            preview={selectionPreview}
            t={t}
            level={level}
            recordHotkey={recordHotkeyLabel}
          />
        )}
        <MessageList
          messages={messages}
          onTerm={onDrillTerm}
          historyExpanded={historyExpanded}
          onExpandHistory={() => setHistoryExpanded(true)}
          readingKey={readingKey}
          onToggleRead={onToggleReadAnswer}
        />
        {extraBubbles.map((bubble, i) => (
          <CachedTermBubble
            key={`${bubble.term}-${i}`}
            term={bubble.term}
            content={bubble.content}
            onTerm={onDrillTerm}
            reading={readingKey === `c-${i}`}
            onToggleRead={() => onToggleReadAnswer(`c-${i}`, bubble.content)}
          />
        ))}
        {status === 'idle' && messages.length > 0 && !rewritePreviewReady && (
          <QuickActionsBar actions={QA_FOLLOWUPS} onAction={onQuickAction} />
        )}
        {status === 'recording' && messages.length > 0 && (
          <TurnIndicator
            kind="recording"
            t={t}
            preview={selectionPreview}
            level={level}
            recordHotkey={recordHotkeyLabel}
          />
        )}
        {streamingAnswer && (
          <StreamingAssistantBubble markdown={streamingAnswer} />
        )}
        {(rewritePreviewReady || replaceMessage) && (
          <RewriteActionRow
            ready={rewritePreviewReady}
            busy={replaceBusy}
            message={replaceMessage}
            onReplace={onReplaceSelection}
            t={t}
          />
        )}
        {status === 'thinking' && !streamingAnswer && (
          <TurnIndicator kind="thinking" t={t} />
        )}
        {status === 'error' && (
          <ErrorRow message={errorMsg} t={t} recordHotkey={recordHotkeyLabel} />
        )}
      </div>
      <StatusBar status={status} t={t} recordHotkey={recordHotkeyLabel} />
    </div>
  );
}

// ── 子组件 ────────────────────────────────────────────────────────────

interface ToolbarProps {
  pinned: boolean;
  onTogglePin: () => void;
  onClose: () => void;
  autoAnswer: boolean;
  onToggleAutoAnswer: () => void;
}

function Toolbar({ pinned, onTogglePin, onClose, autoAnswer, onToggleAutoAnswer }: ToolbarProps) {
  const { t } = useTranslation();
  // 拖动 (issue #205)：
  // - macOS: lib.rs::make_qa_window_draggable_macos 在 NSWindow 层把整窗口设
  //   movableByWindowBackground=YES，所以 macOS 上整片背景都可拖。
  // - Windows: NSWindow 走不了；用 Tauri 标准 data-tauri-drag-region —— mousedown
  //   走 startDragging() → WM_NCLBUTTONDOWN(HTCAPTION)，在 focus:false 浮窗上也能用。
  // 两条路径并存不冲突；data-tauri-drag-region 放在 toolbar 的空白 spacer 上，IconBtn
  // 作为 button 子元素仍然正常 click。
  return (
    <div style={toolbarStyle}>
      <div data-tauri-drag-region style={{ flex: 1, height: '100%' }} />
      <IconBtn
        label={autoAnswer ? t('qa.autoAnswerOn') : t('qa.autoAnswerOff')}
        active={autoAnswer}
        onClick={onToggleAutoAnswer}
      >
        <svg width="13" height="13" viewBox="0 0 16 16" fill="none">
          <path
            d="M9 1L3 9.5h4L6.5 15L13 6.5H8.5L9 1Z"
            stroke="currentColor"
            strokeWidth="1.2"
            strokeLinejoin="round"
            fill={autoAnswer ? 'currentColor' : 'none'}
          />
        </svg>
      </IconBtn>
      <IconBtn
        label={pinned ? t('qa.unpinTooltip') : t('qa.pinTooltip')}
        active={pinned}
        onClick={onTogglePin}
      >
        <svg width="13" height="13" viewBox="0 0 16 16" fill="none">
          <path
            d="M10.5 2L14 5.5L11.5 8L9.5 7L7 9.5L6.5 9L4 11.5L3 13L4.5 11.5L7 9L6.5 8.5L9 6L8 4L10.5 2Z"
            stroke="currentColor"
            strokeWidth="1.2"
            strokeLinejoin="round"
            fill={pinned ? 'currentColor' : 'none'}
          />
        </svg>
      </IconBtn>
      <IconBtn label={t('qa.closeTooltip')} onClick={onClose}>
        <svg width="11" height="11" viewBox="0 0 11 11">
          <path
            d="M1.5 1.5l8 8M9.5 1.5l-8 8"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </svg>
      </IconBtn>
    </div>
  );
}

interface IconBtnProps {
  label: string;
  active?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}

function IconBtn({ label, active, onClick, children }: IconBtnProps) {
  return (
    <button
      onClick={onClick}
      title={label}
      aria-label={label}
      style={{
        ...iconBtnBaseStyle,
        color: active ? 'var(--ol-blue)' : 'var(--ol-ink-3)',
        background: active ? 'rgba(37,99,235,0.12)' : 'transparent',
      }}
    >
      {children}
    </button>
  );
}

function EmptyHint({
  t,
  recordHotkey,
}: {
  t: ReturnType<typeof useTranslation>['t'];
  recordHotkey: string;
}) {
  return (
    <div style={emptyHintStyle}>
      <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 6, color: 'var(--ol-ink)' }}>
        {t('qa.emptyTitle', { recordHotkey })}
      </div>
      <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
        {t('qa.emptyDesc', { recordHotkey })}
      </div>
    </div>
  );
}

function RecordingHeader({
  preview,
  t,
  level,
  recordHotkey,
}: {
  preview: string;
  t: ReturnType<typeof useTranslation>['t'];
  level: number;
  recordHotkey: string;
}) {
  const truncated = useMemo(() => truncate(preview, SELECTION_PREVIEW_MAX), [preview]);
  return (
    <div style={recordingHeaderStyle}>
      {truncated && (
        <div style={previewStyle}>
          <span style={{ color: 'var(--ol-ink-4)', marginRight: 4 }}>
            {t('qa.selectionPreview')}
          </span>
          <span style={{ color: 'var(--ol-ink-2)' }}>{truncated}</span>
        </div>
      )}
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--ol-ink-2)' }}>
        <span style={recordingDotStyle} />
        {t('qa.recordingHint', { recordHotkey })}
      </div>
      <LevelBar level={level} />
    </div>
  );
}

/** QA 录音电平条。后端 qa:level 每帧 ~33ms 推一次 0..1。详见 issue #162。 */
function LevelBar({ level }: { level: number }) {
  const pct = Math.min(100, Math.max(0, level * 100));
  return (
    <div
      style={{
        height: 4,
        width: '100%',
        background: 'rgba(0,0,0,0.06)',
        borderRadius: 2,
        overflow: 'hidden',
      }}
    >
      <div
        style={{
          height: '100%',
          width: `${pct}%`,
          background: 'var(--ol-rec)',
          transition: 'width 0.08s var(--ol-motion-quick)',
        }}
      />
    </div>
  );
}

const HISTORY_FOLD_THRESHOLD = 6;
const HISTORY_KEEP_RECENT = 4;

function MessageList({
  messages,
  onTerm,
  historyExpanded,
  onExpandHistory,
  readingKey,
  onToggleRead,
}: {
  messages: QaChatMessage[];
  onTerm: (term: string) => void;
  historyExpanded: boolean;
  onExpandHistory: () => void;
  readingKey: string | null;
  onToggleRead: (key: string, content: string) => void;
}) {
  const { t } = useTranslation();
  // 前情折叠:轮次多了旧消息收进一条分隔线,保持浮窗清爽;点击展开全部。
  const fold = !historyExpanded && messages.length > HISTORY_FOLD_THRESHOLD;
  const visible = fold ? messages.slice(messages.length - HISTORY_KEEP_RECENT) : messages;
  const hiddenCount = messages.length - visible.length;
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      {fold && (
        <button type="button" style={foldDividerStyle} onClick={onExpandHistory}>
          {t('qa.priorTurns', { count: Math.ceil(hiddenCount / 2) })}
        </button>
      )}
      {visible.map((m, i) => {
        const idx = messages.length - visible.length + i;
        return (
          <MessageRow
            key={idx}
            message={m}
            onTerm={onTerm}
            reading={readingKey === `m-${idx}`}
            onToggleRead={() => onToggleRead(`m-${idx}`, m.content)}
          />
        );
      })}
    </div>
  );
}

/** 从下钻提问里抽词做面包屑锚点(提问文案约定用「词」包裹)。 */
function anchorTermOf(content: string): string | undefined {
  return content.match(/「([^」]{1,48})」/)?.[1];
}

function MessageRow({
  message,
  onTerm,
  reading,
  onToggleRead,
}: {
  message: QaChatMessage;
  onTerm: (term: string) => void;
  reading: boolean;
  onToggleRead: () => void;
}) {
  // 钩子顺序与 message.role 无关：先无条件 useMemo（user 消息时 html 不渲染但计算无害）。
  const parts = useMemo(() => {
    if (message.role !== 'assistant') return { tldr: null as string | null, html: '' };
    const { tldr, body } = splitTldr(message.content);
    try {
      return { tldr, html: renderQaMarkdown(body) };
    } catch (error) {
      console.error('[qa] failed to render markdown', error);
      return { tldr, html: renderQaPlainText(String(body ?? '')) };
    }
  }, [message.content, message.role]);

  if (message.role === 'user') {
    // 第一轮可能含 "# 选区原文 ... # 我的问题 ..." → 抽出问题部分单独显示，
    // 选区作为引用块淡显在上面。
    const { selection, question: rawQuestion } = splitFirstTurnUser(message.content);
    const question = stripFormatDirectives(rawQuestion);
    return (
      <div
        data-anchor-term={anchorTermOf(question)}
        style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-end', gap: 4 }}
      >
        {selection && <SelectionQuote text={selection} />}
        <div style={userBubbleStyle}>{question}</div>
      </div>
    );
  }
  return (
    <AssistantBubble
      tldr={parts.tldr}
      html={parts.html}
      raw={message.content}
      onTerm={onTerm}
      reading={reading}
      onToggleRead={onToggleRead}
    />
  );
}

/** 选区引用块:超长折叠成两行,可展开/收起 —— 折叠交互细节。 */
function SelectionQuote({ text }: { text: string }) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const long = text.length > 120;
  const shown = expanded || !long ? text : truncate(text, 120);
  return (
    <div style={selectionQuoteStyle}>
      <span style={{ color: 'var(--ol-ink-4)', marginRight: 4 }}>“</span>
      {shown}
      <span style={{ color: 'var(--ol-ink-4)', marginLeft: 4 }}>”</span>
      {long && (
        <button type="button" style={quoteToggleStyle} onClick={() => setExpanded(v => !v)}>
          {expanded ? t('qa.collapseQuote') : t('qa.expandQuote')}
        </button>
      )}
      <SpeakButton text={text} />
    </div>
  );
}

/** assistant 气泡:TL;DR 常驻块 + 正文 + 悬停复制;[[词]] 点击代理到 onTerm。 */
function AssistantBubble({
  tldr,
  html,
  raw,
  onTerm,
  reading = false,
  onToggleRead,
}: {
  tldr: string | null;
  html: string;
  raw: string;
  onTerm: (term: string) => void;
  reading?: boolean;
  onToggleRead?: () => void;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const onClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const target = (event.target as HTMLElement).closest('.qa-term');
    if (target) {
      event.preventDefault();
      onTerm((target as HTMLElement).dataset.term ?? '');
    }
  };
  const onCopy = () => {
    void navigator.clipboard?.writeText(raw).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    });
  };
  return (
    <div className="qa-bubble-wrap" style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: 4, minWidth: 0 }}>
      <div style={assistantBubbleStyle}>
        {tldr && (
          <div style={tldrStyle}>
            <span style={tldrTagStyle}>TL;DR</span>
            {tldr}
          </div>
        )}
        <div
          className="qa-answer"
          onClick={onClick}
          // eslint-disable-next-line react/no-danger
          dangerouslySetInnerHTML={{ __html: html }}
        />
      </div>
      <span style={{ display: 'inline-flex', gap: 2 }}>
        <button type="button" className="qa-copy" style={copyBtnStyle} onClick={onCopy}>
          {copied ? t('qa.copied') : t('qa.copy')}
        </button>
        {onToggleRead && (
          <button
            type="button"
            className={reading ? undefined : 'qa-copy'}
            style={{ ...copyBtnStyle, color: reading ? 'var(--ol-accent-text)' : copyBtnStyle.color }}
            onClick={onToggleRead}
          >
            {reading ? t('qa.stopReadBtn') : t('qa.readAloudBtn')}
          </button>
        )}
      </span>
    </div>
  );
}

/** 缓存命中的词解释气泡:不进后端消息流,带「缓存」标。 */
function CachedTermBubble({
  term,
  content,
  onTerm,
  reading,
  onToggleRead,
}: {
  term: string;
  content: string;
  onTerm: (term: string) => void;
  reading: boolean;
  onToggleRead: () => void;
}) {
  const { t } = useTranslation();
  const parts = useMemo(() => {
    const { tldr, body } = splitTldr(content);
    try {
      return { tldr, html: renderQaMarkdown(body) };
    } catch {
      return { tldr, html: renderQaPlainText(content) };
    }
  }, [content]);
  return (
    <div data-anchor-term={term} style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: 4 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 10.5, color: 'var(--ol-ink-4)' }}>
        <span style={{ fontWeight: 600 }}>{term}</span>
        <SpeakButton text={term} />
        <span style={cachedTagStyle}>{t('qa.cachedTag')}</span>
      </div>
      <AssistantBubble
        tldr={parts.tldr}
        html={parts.html}
        raw={content}
        onTerm={onTerm}
        reading={reading}
        onToggleRead={onToggleRead}
      />
    </div>
  );
}

/** 快捷动作条:选区感知排序,第一个 chip 是"它猜你想要的"(accent 描边)。 */
function QuickActionsBar({
  actions,
  onAction,
  hint,
  speakText,
}: {
  actions: QuickAction[];
  onAction: (action: QuickAction) => void;
  hint?: string;
  speakText?: string;
}) {
  const { t } = useTranslation();
  if (actions.length === 0) return null;
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
      {hint && <div style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', letterSpacing: '.04em' }}>{hint}</div>}
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
        {actions.map((action, index) => (
          <button
            key={action.id}
            type="button"
            className="qa-chip"
            style={{
              ...chipStyle,
              ...(index === 0 ? chipPrimaryStyle : null),
            }}
            onClick={() => onAction(action)}
          >
            {t(action.labelKey)}
          </button>
        ))}
        {speakText && <SpeakButton text={speakText} />}
      </div>
    </div>
  );
}

/** 流式 LLM 答案的 in-progress 气泡。跟 assistant 最终气泡同款样式，结尾加一颗
 *  闪烁的 caret 让用户看出还在生成。markdown 边到边渲染，未闭合的代码块不会炸 —
 *  marked 在不完整输入上是宽容的（开 token 没找到闭 token 就当 inline）。 */
function StreamingAssistantBubble({ markdown }: { markdown: string }) {
  const html = useMemo(() => {
    try {
      return renderQaMarkdown(markdown);
    } catch (error) {
      console.error('[qa] failed to render streaming markdown', error);
      return renderQaPlainText(String(markdown ?? ''));
    }
  }, [markdown]);
  return (
    <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: 4 }}>
      <div
        className="qa-answer"
        style={assistantBubbleStyle}
        // eslint-disable-next-line react/no-danger
        dangerouslySetInnerHTML={{ __html: html }}
      />
      <span
        style={{
          display: 'inline-block',
          width: 6,
          height: 12,
          background: 'var(--ol-blue)',
          marginLeft: 12,
          animation: 'qa-pulse 0.9s var(--ol-motion-soft) infinite',
          borderRadius: 1,
        }}
      />
    </div>
  );
}

function RewriteActionRow({
  ready,
  busy,
  message,
  onReplace,
  t,
}: {
  ready: boolean;
  busy: boolean;
  message: string;
  onReplace: () => void;
  t: ReturnType<typeof useTranslation>['t'];
}) {
  return (
    <div style={rewriteActionStyle}>
      {ready && (
        <button
          type="button"
          onClick={onReplace}
          disabled={busy}
          style={{
            ...rewriteButtonStyle,
            opacity: busy ? 0.62 : 1,
          }}
        >
          {busy ? t('qa.replaceRequested') : t('qa.replaceSelection')}
        </button>
      )}
      {message && (
        <span
          style={{
            fontSize: 11.5,
            color: message === t('qa.replaceFailed') ? 'var(--ol-err)' : 'var(--ol-ink-3)',
            lineHeight: 1.45,
          }}
        >
          {message}
        </span>
      )}
    </div>
  );
}

function splitFirstTurnUser(content: string): { selection: string; question: string } {
  // 后端拼法：`# 选区原文\n{sel}\n\n# 我的问题\n{q}`。简单 split，对齐 coordinator.rs 的写法。
  const rewrite = content.match(
    /^# 选区原文\n([\s\S]*?)\n\n# 语音改写指令\n([\s\S]*?)(?:\n\n# 输出要求\n[\s\S]*)?$/,
  );
  if (rewrite) return { selection: rewrite[1].trim(), question: rewrite[2].trim() };

  // hover 取词的第一轮会多一段「# 上下文（…）」:只用于 LLM 语义判断,气泡里不展示。
  const m = content.match(
    /^# 选区原文\n([\s\S]*?)(?:\n\n# 上下文（[^）]*）\n[\s\S]*?)?\n\n# 我的问题\n([\s\S]+)$/,
  );
  if (!m) return { selection: '', question: content };
  return { selection: m[1].trim(), question: m[2].trim() };
}

function TurnIndicator({
  kind,
  preview,
  t,
  level,
  recordHotkey,
}: {
  kind: 'recording' | 'thinking';
  preview?: string;
  t: ReturnType<typeof useTranslation>['t'];
  level?: number;
  recordHotkey?: string;
}) {
  if (kind === 'recording') {
    const truncated = preview ? truncate(preview, SELECTION_PREVIEW_MAX) : '';
    return (
      <div style={turnIndicatorStyle}>
        {truncated && (
          <div style={previewInlineStyle}>
            <span style={{ color: 'var(--ol-ink-4)', marginRight: 4 }}>
              {t('qa.selectionPreview')}
            </span>
            <span style={{ color: 'var(--ol-ink-2)' }}>{truncated}</span>
          </div>
        )}
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--ol-ink-2)' }}>
          <span style={recordingDotStyle} />
          {t('qa.recordingHint', { recordHotkey: recordHotkey ?? '' })}
        </div>
        <LevelBar level={level ?? 0} />
      </div>
    );
  }
  return (
    <div style={turnIndicatorStyle}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--ol-ink-3)' }}>
        <SkeletonLine width="60%" />
      </div>
      <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', fontWeight: 500 }}>
        {t('qa.thinking')}
      </div>
    </div>
  );
}

function ErrorRow({
  message,
  t,
  recordHotkey,
}: {
  message: string;
  t: ReturnType<typeof useTranslation>['t'];
  recordHotkey: string;
}) {
  return (
    <div style={errorRowStyle}>
      <div style={{ fontSize: 12.5, color: 'var(--ol-err)', lineHeight: 1.55 }}>{message}</div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)' }}>
        {t('qa.errorRetryHint', { recordHotkey })}
      </div>
    </div>
  );
}

function StatusBar({
  status,
  t,
  recordHotkey,
}: {
  status: Status;
  t: ReturnType<typeof useTranslation>['t'];
  recordHotkey: string;
}) {
  let label = '';
  let dotColor = 'transparent';
  switch (status) {
    case 'idle':
      label = t('qa.statusIdle', { recordHotkey });
      dotColor = 'rgba(0,0,0,0.18)';
      break;
    case 'recording':
      label = t('qa.statusRecording');
      dotColor = 'var(--ol-err)';
      break;
    case 'thinking':
      label = t('qa.statusThinking');
      dotColor = 'var(--ol-blue)';
      break;
    case 'error':
      label = t('qa.statusError');
      dotColor = 'var(--ol-err)';
      break;
  }
  return (
    <div style={statusBarStyle}>
      <span
        style={{
          width: 7,
          height: 7,
          borderRadius: '50%',
          background: dotColor,
          flexShrink: 0,
        }}
      />
      <span style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', fontWeight: 500 }}>{label}</span>
    </div>
  );
}

function SkeletonLine({ width }: { width: string }) {
  return (
    <div
      style={{
        height: 8,
        width,
        borderRadius: 4,
        background:
          'linear-gradient(90deg, rgba(0,0,0,0.06) 0%, rgba(0,0,0,0.12) 50%, rgba(0,0,0,0.06) 100%)',
        backgroundSize: '200% 100%',
        animation: 'qa-skeleton 1.4s var(--ol-motion-soft) infinite',
      }}
    />
  );
}

function truncate(text: string, max: number): string {
  if (text.length <= max) return text;
  return `${text.slice(0, max)}…`;
}

// ── 样式 ──────────────────────────────────────────────────────────────

const shellStyle: CSSProperties = {
  width: '100%',
  height: '100vh',
  display: 'flex',
  flexDirection: 'column',
  borderRadius: 14,
  overflow: 'hidden',
  // 浮窗 focus:false 在 macOS 上会让 backdrop-filter 不工作（透到桌面文字），所以
  // 改成接近不透明的实色背景。blur 仅作锦上添花，不再依赖它保证可读性。
  background: 'rgba(255, 255, 255, 0.97)',
  backdropFilter: 'blur(24px) saturate(180%)',
  WebkitBackdropFilter: 'blur(24px) saturate(180%)',
  border: '0.5px solid rgba(0, 0, 0, 0.08)',
  boxShadow: 'var(--ol-shadow-lg)',
  fontFamily: 'var(--ol-font-sans)',
  color: 'var(--ol-ink)',
};

const toolbarStyle: CSSProperties = {
  height: 32,
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  padding: '0 8px',
  borderBottom: '0.5px solid rgba(0, 0, 0, 0.06)',
  flexShrink: 0,
  cursor: 'grab',
};

const iconBtnBaseStyle: CSSProperties = {
  width: 22,
  height: 22,
  border: 0,
  borderRadius: 6,
  display: 'inline-flex',
  alignItems: 'center',
  justifyContent: 'center',
  cursor: 'default',
  padding: 0,
  transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
};

const contentStyle: CSSProperties = {
  flex: 1,
  minHeight: 0,
  overflow: 'auto',
  padding: '14px 16px',
  display: 'flex',
  flexDirection: 'column',
  gap: 12,
};

const emptyHintStyle: CSSProperties = {
  margin: 'auto 0',
  textAlign: 'center',
  padding: '0 8px',
};

const recordingHeaderStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 8,
};

const previewStyle: CSSProperties = {
  fontSize: 11.5,
  lineHeight: 1.5,
  padding: '8px 10px',
  borderRadius: 8,
  background: 'rgba(0, 0, 0, 0.035)',
  border: '0.5px solid rgba(0, 0, 0, 0.06)',
};

const previewInlineStyle: CSSProperties = {
  ...previewStyle,
  marginBottom: 4,
};

const turnIndicatorStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 6,
};

const userBubbleStyle: CSSProperties = {
  maxWidth: '80%',
  padding: '8px 12px',
  borderRadius: 14,
  borderBottomRightRadius: 4,
  background: 'var(--ol-blue)',
  color: '#fff',
  fontSize: 13,
  lineHeight: 1.55,
  wordBreak: 'break-word',
};

const selectionQuoteStyle: CSSProperties = {
  maxWidth: '80%',
  padding: '6px 10px',
  borderRadius: 10,
  background: 'rgba(0,0,0,0.04)',
  border: '0.5px solid rgba(0,0,0,0.06)',
  fontSize: 11.5,
  color: 'var(--ol-ink-3)',
  fontStyle: 'italic',
  lineHeight: 1.5,
};

const assistantBubbleStyle: CSSProperties = {
  maxWidth: '92%',
  padding: '8px 12px',
  borderRadius: 14,
  borderBottomLeftRadius: 4,
  background: 'rgba(0,0,0,0.04)',
  fontSize: 13,
  lineHeight: 1.6,
  color: 'var(--ol-ink)',
  wordBreak: 'break-word',
  alignSelf: 'flex-start',
};

const rewriteActionStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 8,
  flexWrap: 'wrap',
  paddingLeft: 2,
};

const rewriteButtonStyle: CSSProperties = {
  height: 28,
  padding: '0 11px',
  borderRadius: 7,
  border: 0,
  background: 'var(--ol-blue)',
  color: '#fff',
  fontSize: 12,
  fontWeight: 600,
  cursor: 'default',
  transition: 'opacity 0.16s var(--ol-motion-quick), background 0.16s var(--ol-motion-quick)',
};

const errorRowStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 4,
  padding: '8px 12px',
  borderRadius: 10,
  background: 'rgba(220,38,38,0.06)',
  border: '0.5px solid rgba(220,38,38,0.18)',
};

const recordingDotStyle: CSSProperties = {
  width: 8,
  height: 8,
  borderRadius: '50%',
  background: 'var(--ol-err)',
  animation: 'qa-pulse 1.2s var(--ol-motion-soft) infinite',
};

const statusBarStyle: CSSProperties = {
  height: 28,
  flexShrink: 0,
  display: 'flex',
  alignItems: 'center',
  gap: 8,
  padding: '0 14px',
  borderTop: '0.5px solid rgba(0, 0, 0, 0.06)',
  background: 'rgba(255,255,255,0.4)',
};

/** 发音按钮:极简线条喇叭(与图钉/关闭同笔触),点按朗读;再点=重读。 */
function SpeakButton({ text }: { text: string }) {
  const { t } = useTranslation();
  if (!text.trim()) return null;
  return (
    <button
      type="button"
      className="qa-speak"
      title={t('qa.speak')}
      aria-label={t('qa.speak')}
      onClick={() => void qaSpeakText(text)}
      style={speakBtnStyle}
    >
      <svg width="12" height="12" viewBox="0 0 16 16" fill="none">
        <path
          d="M3 6.2h2.3L8.6 3.6v8.8L5.3 9.8H3z"
          stroke="currentColor"
          strokeWidth="1.2"
          strokeLinejoin="round"
        />
        <path
          d="M11 6.2c.9.9.9 2.7 0 3.6"
          stroke="currentColor"
          strokeWidth="1.2"
          strokeLinecap="round"
        />
      </svg>
    </button>
  );
}

const speakBtnStyle: CSSProperties = {
  border: 0,
  padding: '2px 4px',
  background: 'transparent',
  color: 'var(--ol-ink-4)',
  cursor: 'default',
  display: 'inline-flex',
  alignItems: 'center',
  borderRadius: 4,
  flexShrink: 0,
};

// ── 快捷动作 / 下钻 / 折叠的样式 ──────────────────────────────────────
const chipStyle: CSSProperties = {
  padding: '5px 12px',
  borderRadius: 999,
  border: '0.5px solid var(--ol-line-strong)',
  background: 'var(--ol-surface-2)',
  color: 'var(--ol-ink-2)',
  fontSize: 12,
  fontWeight: 500,
  fontFamily: 'inherit',
  cursor: 'default',
  transition: 'background 0.14s var(--ol-motion-quick), color 0.14s var(--ol-motion-quick), border-color 0.14s var(--ol-motion-quick)',
};

const chipPrimaryStyle: CSSProperties = {
  border: '1px solid var(--ol-blue-ring)',
  color: 'var(--ol-accent-text)',
  fontWeight: 600,
};

const crumbBarStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  flexWrap: 'wrap',
  padding: '4px 14px 6px',
  fontSize: 10.5,
  flexShrink: 0,
  minWidth: 0,
};

const crumbBtnStyle: CSSProperties = {
  border: 0,
  padding: '1px 6px',
  borderRadius: 999,
  background: 'var(--ol-line-soft)',
  color: 'var(--ol-ink-2)',
  fontSize: 10.5,
  fontFamily: 'inherit',
  cursor: 'default',
  maxWidth: 120,
  overflow: 'hidden',
  textOverflow: 'ellipsis',
  whiteSpace: 'nowrap',
};

const foldDividerStyle: CSSProperties = {
  alignSelf: 'center',
  border: 0,
  padding: '3px 12px',
  borderRadius: 999,
  background: 'var(--ol-line-soft)',
  color: 'var(--ol-ink-3)',
  fontSize: 10.5,
  fontFamily: 'inherit',
  cursor: 'default',
};

const quoteToggleStyle: CSSProperties = {
  border: 0,
  padding: '0 0 0 6px',
  background: 'transparent',
  color: 'var(--ol-blue)',
  fontSize: 10.5,
  fontFamily: 'inherit',
  cursor: 'default',
};

const tldrStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'baseline',
  gap: 7,
  padding: '6px 9px',
  marginBottom: 8,
  borderRadius: 8,
  background: 'var(--ol-blue-soft)',
  color: 'var(--ol-ink)',
  fontSize: 12.5,
  fontWeight: 600,
  lineHeight: 1.5,
};

const tldrTagStyle: CSSProperties = {
  fontFamily: 'var(--ol-font-mono)',
  fontSize: 9,
  letterSpacing: '.12em',
  color: 'var(--ol-accent-text)',
  flexShrink: 0,
};

const copyBtnStyle: CSSProperties = {
  border: 0,
  padding: '1px 8px',
  marginLeft: 4,
  borderRadius: 999,
  background: 'transparent',
  color: 'var(--ol-ink-4)',
  fontSize: 10.5,
  fontFamily: 'inherit',
  cursor: 'default',
};

const cachedTagStyle: CSSProperties = {
  padding: '0 6px',
  borderRadius: 999,
  background: 'var(--ol-line-soft)',
  fontSize: 9.5,
  letterSpacing: '.06em',
};

const globalCss = `
@keyframes qa-skeleton {
  0%   { background-position: 200% 0; filter: blur(.2px); }
  50%  { filter: blur(0); }
  100% { background-position: -200% 0; filter: blur(.2px); }
}
@keyframes qa-pulse {
  0%, 100% { opacity: 1; filter: blur(0); transform: scale(1); }
  50%      { opacity: 0.35; filter: blur(.7px); transform: scale(.94); }
}
.qa-answer p        { margin: 0 0 6px; }
.qa-answer p:last-child { margin-bottom: 0; }
.qa-answer h1,
.qa-answer h2,
.qa-answer h3       { margin: 10px 0 5px; font-weight: 600; line-height: 1.35; }
.qa-answer h1       { font-size: 15px; }
.qa-answer h2       { font-size: 14px; }
.qa-answer h3       { font-size: 13px; }
.qa-answer ul,
.qa-answer ol       { margin: 0 0 6px; padding-left: 18px; }
.qa-answer li       { margin: 2px 0; }
.qa-answer code     { font-family: var(--ol-font-mono); font-size: 12px;
                      padding: 1px 5px; border-radius: 4px;
                      background: rgba(0,0,0,0.05); }
.qa-answer pre      { margin: 0 0 6px; padding: 8px 10px;
                      border-radius: 8px; background: rgba(0,0,0,0.05);
                      overflow-x: auto; }
.qa-answer pre code { padding: 0; background: transparent; }
.qa-answer a        { color: var(--ol-blue); text-decoration: none; }
.qa-answer a:hover  { text-decoration: underline; }
.qa-answer blockquote { margin: 0 0 6px; padding: 4px 0 4px 8px;
                        border-left: 2px solid rgba(0,0,0,0.15);
                        color: var(--ol-ink-3); }
.qa-answer hr       { border: 0; border-top: 0.5px solid rgba(0,0,0,0.10);
                      margin: 8px 0; }
.qa-answer .qa-term { border: 0; padding: 0 1px; background: transparent;
                      font: inherit; color: var(--ol-accent-text);
                      border-bottom: 1px dashed var(--ol-blue-ring);
                      cursor: default; }
.qa-answer .qa-term:hover { border-bottom-style: solid;
                            background: var(--ol-blue-soft); border-radius: 3px; }
.qa-chip:hover      { background: var(--ol-blue-soft); color: var(--ol-accent-text);
                      border-color: var(--ol-blue-ring); }
.qa-speak:hover     { color: var(--ol-accent-text); background: var(--ol-blue-soft); }
.qa-bubble-wrap .qa-copy { opacity: 0; transition: opacity 0.14s ease; }
.qa-bubble-wrap:hover .qa-copy { opacity: 1; }
`;

if (typeof document !== 'undefined' && !document.getElementById('qa-panel-style')) {
  const tag = document.createElement('style');
  tag.id = 'qa-panel-style';
  tag.textContent = globalCss;
  document.head.appendChild(tag);
}
