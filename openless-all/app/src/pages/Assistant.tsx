import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type Dispatch,
  type FormEvent,
  type ReactNode,
  type SetStateAction,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  assistantCancelCurrent,
  assistantConfirmReply,
  assistantInsertCurrentAnswer,
  assistantNewPanelSession,
  assistantSubmitTextQuestion,
  assistantWindowDismiss,
  getSettings,
  isTauri,
  readAloudStop,
  readAloudText,
} from '../lib/ipc';
import type {
  AssistantConfirmPayload,
  AssistantMessage,
  AssistantStatePayload,
  UserPreferences,
} from '../lib/types';
import { renderQaMarkdown } from '../lib/qaMarkdown';

type Status = 'idle' | 'recording' | 'loading' | 'thinking' | 'error';

export function Assistant() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<Status>('idle');
  const [messages, setMessages] = useState<AssistantMessage[]>([]);
  const [streamingAnswer, setStreamingAnswer] = useState('');
  const [transcript, setTranscript] = useState('');
  const [level, setLevel] = useState(0);
  const [toolName, setToolName] = useState('');
  const [confirm, setConfirm] = useState<AssistantConfirmPayload | null>(null);
  const [errorMsg, setErrorMsg] = useState('');
  const [input, setInput] = useState('');
  const [autoSpeak, setAutoSpeak] = useState(true);
  const [muted, setMuted] = useState(false);
  const lastAnswerRef = useRef('');
  const spokenAnswerRef = useRef('');
  const scrollRef = useRef<HTMLDivElement>(null);
  const statusRef = useRef<Status>('idle');
  statusRef.current = status;
  const mutedRef = useRef(muted);
  mutedRef.current = muted;
  const autoSpeakRef = useRef(autoSpeak);
  autoSpeakRef.current = autoSpeak;

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, streamingAnswer, status, confirm, toolName]);

  useEffect(() => {
    if (!isTauri) {
      return runBrowserMock({
        setStatus,
        setMessages,
        setTranscript,
        setStreamingAnswer,
        setToolName,
        setConfirm,
        setLevel,
        setLastAnswer: value => {
          lastAnswerRef.current = value;
        },
      });
    }
    let cancelled = false;
    void getSettings()
      .then((prefs: UserPreferences) => {
        if (!cancelled) setAutoSpeak(prefs.assistantAutoSpeak);
      })
      .catch(error => console.warn('[Assistant] load settings failed', error));
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let unlistenState: (() => void) | undefined;
    let unlistenConfirm: (() => void) | undefined;
    let unlistenLevel: (() => void) | undefined;
    let unlistenPrefs: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        const stateHandle = await listen<AssistantStatePayload>('assistant:state', event => {
          const payload = event.payload;
          switch (payload.kind) {
            case 'idle':
              setStatus('idle');
              setLevel(0);
              setToolName('');
              setStreamingAnswer('');
              setErrorMsg('');
              if (payload.lastAnswer) lastAnswerRef.current = payload.lastAnswer;
              break;
            case 'recording':
              void readAloudStop();
              setStatus('recording');
              setTranscript(payload.transcript ?? '');
              setStreamingAnswer('');
              setToolName('');
              setErrorMsg('');
              break;
            case 'transcript':
              setTranscript(payload.transcript ?? '');
              break;
            case 'loading':
              setStatus('loading');
              setLevel(0);
              break;
            case 'thinking':
              setStatus('thinking');
              setLevel(0);
              setStreamingAnswer('');
              break;
            case 'answer_delta':
              setStatus('thinking');
              if (payload.chunk) setStreamingAnswer(prev => prev + payload.chunk);
              break;
            case 'tool':
              setToolName(payload.name ?? '');
              break;
            case 'answer': {
              const nextMessages = payload.messages ?? [];
              setMessages(nextMessages);
              setStatus('idle');
              setStreamingAnswer('');
              setToolName('');
              setConfirm(null);
              const answer = latestAssistantAnswer(nextMessages);
              lastAnswerRef.current = answer;
              maybeSpeak(answer);
              break;
            }
            case 'cancelled':
              setStatus('idle');
              setLevel(0);
              setStreamingAnswer('');
              setToolName('');
              setConfirm(null);
              break;
            case 'error':
              setStatus('error');
              setErrorMsg(payload.error ?? t('assistant.error'));
              setStreamingAnswer('');
              setToolName('');
              setLevel(0);
              break;
          }
        });
        const confirmHandle = await listen<AssistantConfirmPayload>('assistant:confirm', event => {
          setConfirm(event.payload);
        });
        const levelHandle = await listen<{ level: number }>('assistant:level', event => {
          setLevel(event.payload.level ?? 0);
        });
        const prefsHandle = await listen<UserPreferences>('prefs:changed', event => {
          setAutoSpeak(Boolean(event.payload.assistantAutoSpeak));
        });
        if (cancelled) {
          stateHandle();
          confirmHandle();
          levelHandle();
          prefsHandle();
        } else {
          unlistenState = stateHandle;
          unlistenConfirm = confirmHandle;
          unlistenLevel = levelHandle;
          unlistenPrefs = prefsHandle;
        }
      } catch (error) {
        console.error('[Assistant] listener setup failed', error);
      }
    })();
    return () => {
      cancelled = true;
      unlistenState?.();
      unlistenConfirm?.();
      unlistenLevel?.();
      unlistenPrefs?.();
    };
  }, [t]);

  const maybeSpeak = (answer: string) => {
    if (!answer.trim() || mutedRef.current || !autoSpeakRef.current) return;
    if (spokenAnswerRef.current === answer) return;
    spokenAnswerRef.current = answer;
    void readAloudText(answer).catch(error => console.warn('[Assistant] auto speak failed', error));
  };

  const replyConfirm = (allow: boolean) => {
    const current = confirm;
    if (!current) return;
    setConfirm(null);
    void assistantConfirmReply(current.id, allow).catch(error => {
      console.warn('[Assistant] confirm reply failed', error);
    });
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        if (confirm) {
          replyConfirm(false);
          return;
        }
        if (statusRef.current === 'recording' || statusRef.current === 'loading' || statusRef.current === 'thinking') {
          void assistantCancelCurrent();
          setStatus('idle');
          return;
        }
        void assistantWindowDismiss();
      }
      if (event.key === 'Enter' && !event.shiftKey && !isEditableTarget(event.target)) {
        event.preventDefault();
        if (confirm) {
          replyConfirm(true);
          return;
        }
        if (statusRef.current === 'idle') {
          void assistantInsertCurrentAnswer().catch(error => console.warn('[Assistant] insert answer failed', error));
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [confirm]);

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    const text = input.trim();
    if (!text || status !== 'idle') return;
    setInput('');
    if (!isTauri) {
      simulateTextTurn(text, setMessages, setStatus, setStreamingAnswer, value => {
        lastAnswerRef.current = value;
      });
      return;
    }
    void assistantSubmitTextQuestion(text).catch(error => {
      setStatus('error');
      setErrorMsg(String(error));
    });
  };

  const onNewSession = () => {
    setMessages([]);
    setStreamingAnswer('');
    setTranscript('');
    setToolName('');
    setConfirm(null);
    setErrorMsg('');
    lastAnswerRef.current = '';
    if (isTauri) void assistantNewPanelSession();
  };

  const onToggleMute = () => {
    setMuted(prev => {
      const next = !prev;
      if (next) void readAloudStop();
      return next;
    });
  };

  const visibleMessages = useMemo(
    () => messages.filter(message => message.role === 'user' || message.role === 'assistant'),
    [messages],
  );

  return (
    <div style={shellStyle}>
      <div style={toolbarStyle}>
        <div data-tauri-drag-region style={{ flex: 1, height: '100%' }} />
        <IconButton label={t('assistant.newSession')} onClick={onNewSession}>
          <path d="M8 2v12M2 8h12" />
        </IconButton>
        <IconButton
          label={muted ? t('assistant.unmute') : t('assistant.mute')}
          active={muted}
          onClick={onToggleMute}
        >
          <path d="M3 6v4h3l4 3V3L6 6H3Z" />
          {muted && <path d="M13 5l-4 6M9 5l4 6" />}
        </IconButton>
        <IconButton label={t('assistant.close')} onClick={() => void assistantWindowDismiss()}>
          <path d="M4 4l8 8M12 4l-8 8" />
        </IconButton>
      </div>

      <div ref={scrollRef} style={contentStyle}>
        {visibleMessages.length === 0 && status === 'idle' && (
          <div style={emptyStyle}>
            <div style={emptyTitleStyle}>{t('assistant.emptyTitle')}</div>
            <div style={emptyDescStyle}>{t('assistant.emptyDesc')}</div>
          </div>
        )}
        {visibleMessages.map((message, index) => (
          <MessageBubble key={`${message.createdAt}-${index}`} message={message} />
        ))}
        {status === 'recording' && (
          <RecordingBlock transcript={transcript} level={level} />
        )}
        {(status === 'loading' || status === 'thinking') && !streamingAnswer && (
          <ThinkingBlock />
        )}
        {toolName && <div style={toolRowStyle}>{t('assistant.toolRunning', { name: toolName })}</div>}
        {streamingAnswer && <MarkdownBubble content={streamingAnswer} streaming />}
        {confirm && (
          <ConfirmRow
            summary={confirm.summary}
            onAllow={() => replyConfirm(true)}
            onDeny={() => replyConfirm(false)}
          />
        )}
        {status === 'error' && <div style={errorStyle}>{errorMsg || t('assistant.error')}</div>}
      </div>

      <form style={composerStyle} onSubmit={onSubmit}>
        <input
          value={input}
          onChange={event => setInput(event.target.value)}
          placeholder={t('assistant.inputPlaceholder')}
          style={inputStyle}
          disabled={status !== 'idle'}
        />
        <button type="submit" style={sendButtonStyle} disabled={status !== 'idle' || !input.trim()}>
          {t('assistant.send')}
        </button>
      </form>
    </div>
  );

  function maybeSpeakFromMock(answer: string) {
    lastAnswerRef.current = answer;
    maybeSpeak(answer);
  }

  function runBrowserMock(args: {
    setStatus: (status: Status) => void;
    setMessages: Dispatch<SetStateAction<AssistantMessage[]>>;
    setTranscript: (value: string) => void;
    setStreamingAnswer: Dispatch<SetStateAction<string>>;
    setToolName: (value: string) => void;
    setConfirm: (value: AssistantConfirmPayload | null) => void;
    setLevel: (value: number) => void;
    setLastAnswer: (value: string) => void;
  }) {
    const timers = [
      window.setTimeout(() => {
        args.setStatus('recording');
        args.setTranscript(t('assistant.mockTranscript'));
        args.setLevel(0.68);
      }, 250),
      window.setTimeout(() => {
        args.setStatus('thinking');
        args.setLevel(0);
        args.setMessages([{ role: 'user', content: t('assistant.mockQuestion'), createdAt: new Date().toISOString() }]);
      }, 1300),
      window.setTimeout(() => {
        args.setToolName('open_url');
      }, 1900),
      window.setTimeout(() => {
        args.setConfirm({ id: 'mock-confirm', summary: t('assistant.mockConfirm'), timeoutSeconds: 60 });
      }, 2400),
      window.setTimeout(() => {
        args.setConfirm(null);
        args.setToolName('');
        args.setStreamingAnswer(t('assistant.mockAnswerStart'));
      }, 3300),
      window.setTimeout(() => {
        const answer = `${t('assistant.mockAnswerStart')}\n\n${t('assistant.mockAnswerEnd')}`;
        args.setStreamingAnswer('');
        args.setStatus('idle');
        args.setMessages(prev => [...prev, { role: 'assistant', content: answer, createdAt: new Date().toISOString() }]);
        args.setLastAnswer(answer);
        maybeSpeakFromMock(answer);
      }, 4700),
    ];
    return () => timers.forEach(timer => window.clearTimeout(timer));
  }
}

function latestAssistantAnswer(messages: AssistantMessage[]): string {
  return [...messages]
    .reverse()
    .find(message => message.role === 'assistant' && message.content.trim())
    ?.content ?? '';
}

function isEditableTarget(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element) return false;
  return ['INPUT', 'TEXTAREA', 'SELECT'].includes(element.tagName) || element.isContentEditable;
}

function simulateTextTurn(
  text: string,
  setMessages: Dispatch<SetStateAction<AssistantMessage[]>>,
  setStatus: (status: Status) => void,
  setStreamingAnswer: Dispatch<SetStateAction<string>>,
  setLastAnswer: (answer: string) => void,
) {
  const user: AssistantMessage = { role: 'user', content: text, createdAt: new Date().toISOString() };
  setMessages(prev => [...prev, user]);
  setStatus('thinking');
  window.setTimeout(() => setStreamingAnswer('收到。我会按当前上下文继续处理。'), 180);
  window.setTimeout(() => {
    const answer = '收到。我会按当前上下文继续处理。\n\n- 已保持同一个会话\n- 可继续追问或按 Enter 回贴';
    setStreamingAnswer('');
    setMessages(prev => [...prev, { role: 'assistant', content: answer, createdAt: new Date().toISOString() }]);
    setStatus('idle');
    setLastAnswer(answer);
  }, 850);
}

function MessageBubble({ message }: { message: AssistantMessage }) {
  if (message.role === 'assistant') {
    return <MarkdownBubble content={message.content} />;
  }
  return <div style={userBubbleStyle}>{message.content}</div>;
}

function MarkdownBubble({ content, streaming = false }: { content: string; streaming?: boolean }) {
  const html = useMemo(() => renderQaMarkdown(content), [content]);
  return (
    <div
      style={{
        ...assistantBubbleStyle,
        borderColor: streaming ? 'rgba(37,99,235,0.20)' : 'rgba(0,0,0,0.07)',
      }}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

function RecordingBlock({ transcript, level }: { transcript: string; level: number }) {
  const { t } = useTranslation();
  return (
    <div style={recordingStyle}>
      <div style={recordingTopStyle}>
        <span style={recordingDotStyle} />
        {t('assistant.recording')}
      </div>
      <LevelBar level={level} />
      <div style={transcriptStyle}>{transcript || t('assistant.transcriptWaiting')}</div>
    </div>
  );
}

function ThinkingBlock() {
  const { t } = useTranslation();
  return (
    <div style={thinkingStyle}>
      <span>{t('assistant.thinking')}</span>
      <div style={skeletonStyle} />
      <div style={{ ...skeletonStyle, width: '68%' }} />
    </div>
  );
}

function ConfirmRow({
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
    <div style={confirmStyle}>
      <span>{t('assistant.confirmQuestion', { summary })}</span>
      <button type="button" style={confirmButtonStyle} onClick={onAllow}>
        {t('assistant.allow')}
      </button>
      <button type="button" style={confirmButtonStyle} onClick={onDeny}>
        {t('assistant.deny')}
      </button>
    </div>
  );
}

function LevelBar({ level }: { level: number }) {
  const pct = Math.min(100, Math.max(0, level * 100));
  return (
    <div style={levelTrackStyle}>
      <div style={{ ...levelFillStyle, width: `${pct}%` }} />
    </div>
  );
}

function IconButton({
  label,
  active,
  onClick,
  children,
}: {
  label: string;
  active?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      style={{
        ...iconButtonStyle,
        color: active ? 'var(--ol-blue)' : 'var(--ol-ink-3)',
        background: active ? 'rgba(37,99,235,0.12)' : 'transparent',
      }}
    >
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
        {children}
      </svg>
    </button>
  );
}

const shellStyle: CSSProperties = {
  width: '100vw',
  height: '100vh',
  display: 'grid',
  gridTemplateRows: '34px 1fr 52px',
  background: 'rgba(252,253,255,0.92)',
  color: 'var(--ol-ink)',
  fontFamily: 'var(--ol-font-sans)',
  border: '0.5px solid rgba(0,0,0,0.08)',
  borderRadius: 14,
  overflow: 'hidden',
  boxShadow: '0 24px 60px -32px rgba(15,23,42,0.38), 0 0 0 0.5px rgba(255,255,255,0.72) inset',
  backdropFilter: 'blur(28px) saturate(180%)',
  WebkitBackdropFilter: 'blur(28px) saturate(180%)',
};

const toolbarStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  padding: '5px 8px',
  borderBottom: '0.5px solid rgba(0,0,0,0.06)',
};

const iconButtonStyle: CSSProperties = {
  width: 24,
  height: 24,
  display: 'grid',
  placeItems: 'center',
  border: 'none',
  borderRadius: 7,
  cursor: 'default',
};

const contentStyle: CSSProperties = {
  overflowY: 'auto',
  padding: '12px 14px',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
};

const emptyStyle: CSSProperties = {
  margin: 'auto 10px',
  textAlign: 'center',
  color: 'var(--ol-ink-3)',
};

const emptyTitleStyle: CSSProperties = {
  fontSize: 15,
  fontWeight: 700,
  marginBottom: 8,
  color: 'var(--ol-ink)',
};

const emptyDescStyle: CSSProperties = {
  fontSize: 12,
  lineHeight: 1.6,
};

const userBubbleStyle: CSSProperties = {
  alignSelf: 'flex-end',
  maxWidth: '82%',
  padding: '9px 11px',
  borderRadius: 12,
  background: 'var(--ol-blue)',
  color: 'white',
  fontSize: 13,
  lineHeight: 1.5,
  whiteSpace: 'pre-wrap',
};

const assistantBubbleStyle: CSSProperties = {
  alignSelf: 'flex-start',
  maxWidth: '92%',
  padding: '10px 12px',
  borderRadius: 12,
  background: 'rgba(255,255,255,0.72)',
  border: '0.5px solid rgba(0,0,0,0.07)',
  color: 'var(--ol-ink-1)',
  fontSize: 13,
  lineHeight: 1.55,
  overflowWrap: 'anywhere',
};

const recordingStyle: CSSProperties = {
  padding: 12,
  borderRadius: 12,
  background: 'rgba(255,255,255,0.72)',
  border: '0.5px solid rgba(0,0,0,0.07)',
  display: 'grid',
  gap: 9,
};

const recordingTopStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 8,
  fontSize: 12,
  color: 'var(--ol-ink-2)',
};

const recordingDotStyle: CSSProperties = {
  width: 8,
  height: 8,
  borderRadius: 99,
  background: 'var(--ol-rec)',
  boxShadow: '0 0 0 4px rgba(239,68,68,0.12)',
};

const transcriptStyle: CSSProperties = {
  minHeight: 38,
  fontSize: 13,
  lineHeight: 1.5,
  color: 'var(--ol-ink-2)',
  whiteSpace: 'pre-wrap',
};

const levelTrackStyle: CSSProperties = {
  height: 4,
  width: '100%',
  background: 'rgba(0,0,0,0.06)',
  borderRadius: 2,
  overflow: 'hidden',
};

const levelFillStyle: CSSProperties = {
  height: '100%',
  background: 'var(--ol-rec)',
  transition: 'width 0.08s var(--ol-motion-quick)',
};

const thinkingStyle: CSSProperties = {
  padding: 12,
  borderRadius: 12,
  background: 'rgba(255,255,255,0.62)',
  border: '0.5px solid rgba(0,0,0,0.06)',
  color: 'var(--ol-ink-3)',
  display: 'grid',
  gap: 8,
  fontSize: 12,
};

const skeletonStyle: CSSProperties = {
  height: 8,
  width: '86%',
  borderRadius: 4,
  background: 'linear-gradient(90deg, rgba(0,0,0,0.06), rgba(0,0,0,0.025), rgba(0,0,0,0.06))',
};

const toolRowStyle: CSSProperties = {
  alignSelf: 'flex-start',
  padding: '7px 10px',
  borderRadius: 10,
  background: 'rgba(37,99,235,0.08)',
  color: 'var(--ol-blue)',
  fontSize: 12,
};

const confirmStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 7,
  padding: '8px 10px',
  borderRadius: 12,
  background: 'rgba(255,251,235,0.88)',
  border: '0.5px solid rgba(217,119,6,0.22)',
  color: '#7c2d12',
  fontSize: 12,
  flexWrap: 'wrap',
};

const confirmButtonStyle: CSSProperties = {
  border: '0.5px solid rgba(124,45,18,0.22)',
  background: 'rgba(255,255,255,0.55)',
  borderRadius: 7,
  padding: '4px 8px',
  color: '#7c2d12',
  fontSize: 12,
};

const errorStyle: CSSProperties = {
  padding: 10,
  borderRadius: 12,
  background: 'rgba(254,242,242,0.86)',
  border: '0.5px solid rgba(220,38,38,0.18)',
  color: '#991b1b',
  fontSize: 12,
};

const composerStyle: CSSProperties = {
  display: 'grid',
  gridTemplateColumns: '1fr auto',
  gap: 8,
  padding: '8px 10px 10px',
  borderTop: '0.5px solid rgba(0,0,0,0.06)',
};

const inputStyle: CSSProperties = {
  minWidth: 0,
  border: '0.5px solid rgba(0,0,0,0.10)',
  borderRadius: 10,
  padding: '0 11px',
  fontSize: 13,
  background: 'rgba(255,255,255,0.72)',
  outline: 'none',
  color: 'var(--ol-ink)',
};

const sendButtonStyle: CSSProperties = {
  border: 'none',
  borderRadius: 10,
  padding: '0 13px',
  background: 'var(--ol-ink)',
  color: 'white',
  fontSize: 13,
  fontWeight: 600,
};
