import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { detectOS, type OS } from './WindowChrome';
import {
  getCapsuleHostMetrics,
  getCapsuleMessageLayout,
  getCapsulePillMetrics,
} from '../lib/capsuleLayout';
import { MorphDeck } from '../features/liquid-capsule/MorphDeck';
import {
  getSettings,
  invokeOrMock,
  isTauri,
  listenCapsuleMorph,
  listenSnippetConfirmation,
  listenSnippetConfirmationResolved,
  toggleDictationCommandMode,
} from '../lib/ipc';
import type {
  CapsuleMorphPayload,
  CapsulePayload,
  CapsuleState,
  LiveTranscriptMode,
  SnippetConfirmationPayload,
  UserPreferences,
} from '../lib/types';

interface AudioBarsProps {
  level: number;
  commandMode?: boolean;
  holdMode?: boolean;
  airGapActive?: boolean;
}

function AudioBars({ level, commandMode = false, holdMode = false, airGapActive = false }: AudioBarsProps) {
  const envelope = [0.38, 0.72, 1.0, 0.68, 0.9, 0.52, 0.34];
  const hotIndices = new Set([2, 4]);
  const base = 3;
  const max = 18;
  const voice = Math.min(1, Math.max(0, level));
  const silenceGate = 0.012;
  const responseCeiling = 0.34;
  const gatedVoice = Math.min(1, Math.max(0, (voice - silenceGate) / (responseCeiling - silenceGate)));
  const easedVoice = gatedVoice * gatedVoice * (3 - 2 * gatedVoice);
  const visualVoice = Math.pow(easedVoice, 0.44);

  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 3.5,
        width: 44,
        height: max,
      }}
    >
      {envelope.map((env, i) => {
        const isHot = hotIndices.has(i);
        const barColor = commandMode
          ? isHot
            ? '#D97757'
            : 'rgba(255, 255, 255, 0.85)'
          : airGapActive
            ? isHot
              ? '#B45309'
              : '#92400E'
            : isHot || holdMode
              ? 'var(--ol-blue)'
              : 'var(--ol-ink)';
        const barOpacity = isHot ? 0.96 : commandMode ? 0.55 + env * 0.35 : 0.35 + env * 0.45;
        return (
          <span
            key={i}
            style={{
              display: 'inline-block',
              width: 2,
              height: base + (max - base) * visualVoice * env,
              borderRadius: 999,
              background: barColor,
              opacity: barOpacity,
              transformOrigin: 'center',
              transition: 'height 0.16s cubic-bezier(0.22, 1, 0.36, 1)',
            }}
          />
        );
      })}
    </div>
  );
}

interface CenterTextProps {
  os: OS;
  kind: 'default' | 'processing' | 'error';
  text: string;
  color?: string;
}

function CenterText({ os, kind, text, color = 'var(--ol-ink-2)' }: CenterTextProps) {
  const metrics = getCapsulePillMetrics(os);
  const layout = getCapsuleMessageLayout(os, kind);
  return (
    <span
      style={{
        fontSize: 11.5,
        fontWeight: 450,
        color,
        width: '100%',
        maxWidth: metrics.textWidth,
        minWidth: 0,
        textAlign: 'center',
        lineHeight: layout.allowWrap ? 1.25 : 1.15,
        whiteSpace: layout.allowWrap ? 'normal' : 'nowrap',
        overflow: 'hidden',
        textOverflow: 'ellipsis',
        display: '-webkit-box',
        WebkitBoxOrient: 'vertical',
        WebkitLineClamp: layout.lineClamp,
      }}
    >
      {text}
    </span>
  );
}

interface CircleButtonProps {
  variant: 'cancel' | 'confirm';
  enabled: boolean;
  darkSurface?: boolean;
  onClick: () => void;
}

function CircleButton({ variant, enabled, darkSurface = false, onClick }: CircleButtonProps) {
  const { t } = useTranslation();
  const isCancel = variant === 'cancel';
  return (
    <button
      type="button"
      onClick={enabled ? onClick : undefined}
      aria-label={isCancel ? t('common.cancel') : t('settings.shortcuts.confirm')}
      disabled={!enabled}
      style={{
        width: 26,
        height: 26,
        borderRadius: 999,
        background: darkSurface
          ? isCancel
            ? 'rgba(255, 255, 255, 0.10)'
            : '#FFFFFF'
          : isCancel
            ? '#F3F3F5'
            : '#1D1D1F',
        color: darkSurface
          ? isCancel
            ? 'rgba(255, 255, 255, 0.88)'
            : '#1D1D1F'
          : isCancel
            ? '#424245'
            : '#FFFFFF',
        border: 'none',
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        cursor: enabled ? 'pointer' : 'not-allowed',
        opacity: enabled ? 1 : 0.38,
        flexShrink: 0,
        padding: 0,
        transition: 'opacity 0.16s var(--ol-motion-soft), background 0.16s var(--ol-motion-quick)',
      }}
    >
      {isCancel ? (
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
          <path d="M2 2l6 6M8 2L2 8" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
        </svg>
      ) : (
        <svg width="11" height="11" viewBox="0 0 12 12" fill="none">
          <path d="M2.5 6.2l2.3 2.3 4.7-5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      )}
    </button>
  );
}

interface SceneRecognitionNoticePayload {
  stylePackName: string;
  confidence: number;
  applied: boolean;
  suggested: boolean;
  shortcutLabel?: string | null;
}

interface SceneRecognitionNotice {
  text: string;
  confidence: number;
}

interface SnippetHitNotice {
  id: string;
  name: string;
  triggerPhrase: string;
}

interface LiveTranscriptPayload {
  text: string;
  rawText?: string;
  personalTermCorrectionCount?: number;
}

function latestCaptionText(text: string): string {
  const trimmed = text.replace(/\s+/g, ' ').trim();
  if (!trimmed) return '';
  if (trimmed.length <= 68) return trimmed;
  return `…${trimmed.slice(-66)}`;
}

interface PillProps {
  os: OS;
  state: CapsuleState;
  level: number;
  insertedChars: number;
  message?: string;
  liveTranscript?: string;
  captionBottom: number | string;
  commandMode?: boolean;
  holdMode?: boolean;
  translation?: boolean;
  airGapActive?: boolean;
  modeLabel?: string;
  onToggleMode?: () => void;
  onCancel: () => void;
  onConfirm: () => void;
}

function Pill({
  os,
  state,
  level,
  insertedChars,
  message,
  liveTranscript,
  captionBottom,
  commandMode = false,
  holdMode = false,
  translation = false,
  airGapActive = false,
  modeLabel,
  onToggleMode,
  onCancel,
  onConfirm,
}: PillProps) {
  const { t } = useTranslation();
  const metrics = getCapsulePillMetrics(os);
  const processingLayout = getCapsuleMessageLayout(os, 'processing');
  const enabled = state === 'recording';
  const liveCaption = latestCaptionText(liveTranscript ?? '');
  const [presentedCaption, setPresentedCaption] = useState(liveCaption);
  const [captionLeaving, setCaptionLeaving] = useState(false);

  useEffect(() => {
    if (state === 'recording' && liveCaption) {
      setPresentedCaption(liveCaption);
      setCaptionLeaving(false);
      return undefined;
    }
    if (!presentedCaption) return undefined;

    setCaptionLeaving(true);
    const timer = window.setTimeout(() => {
      setPresentedCaption('');
      setCaptionLeaving(false);
    }, 180);
    return () => window.clearTimeout(timer);
  }, [liveCaption, presentedCaption, state]);

  const showCaptionContent = presentedCaption.length > 0;

  const [shineFast, setShineFast] = useState(true);
  useEffect(() => {
    if (state === 'transcribing' || state === 'polishing') {
      setShineFast(true);
      const timer = setTimeout(() => setShineFast(false), 2000);
      return () => clearTimeout(timer);
    }
    setShineFast(true);
    return undefined;
  }, [state]);

  let center: JSX.Element;
  if (state === 'recording') {
    center = <AudioBars level={level} commandMode={commandMode} holdMode={holdMode} airGapActive={airGapActive} />;
  } else {
    switch (state) {
      case 'transcribing':
      case 'polishing':
        center = message ? (
          <CenterText os={os} kind="processing" text={message} color={commandMode ? 'rgba(255, 255, 255, 0.88)' : airGapActive ? '#78350F' : 'var(--ol-ink-2)'} />
        ) : (
          <div
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              padding: '0 4px',
              width: '100%',
              maxWidth: metrics.textWidth,
              minWidth: 0,
              justifyContent: 'center',
              animation: 'cap-state-enter 220ms var(--ol-motion-soft) both',
            }}
          >
            <span
              style={{
                fontSize: 12.5,
                fontWeight: 450,
                letterSpacing: '0.01em',
                paddingBlock: 1,
                color: commandMode ? '#F5F5F7' : 'var(--ol-ink-2)',
                backgroundImage: commandMode
                  ? 'linear-gradient(100deg, rgba(255,255,255,0.85) 0%, rgba(255,255,255,0.85) 34%, #D97757 50%, rgba(255,255,255,0.85) 66%, rgba(255,255,255,0.85) 100%)'
                  : 'linear-gradient(100deg, var(--ol-ink) 0%, var(--ol-ink) 35%, var(--ol-blue) 50%, var(--ol-ink) 65%, var(--ol-ink) 100%)',
                backgroundSize: '220% auto',
                WebkitBackgroundClip: 'text',
                backgroundClip: 'text',
                WebkitTextFillColor: 'transparent',
                animation: `cap-shine ${shineFast ? '0.9s' : '2.4s'} linear infinite`,
                minWidth: 0,
                textAlign: 'center',
                lineHeight: processingLayout.allowWrap ? 1.3 : 1.25,
                whiteSpace: processingLayout.allowWrap ? 'normal' : 'nowrap',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                display: '-webkit-box',
                WebkitBoxOrient: 'vertical',
                WebkitLineClamp: processingLayout.lineClamp,
              }}
            >
              {commandMode ? t('v2.capsule.commandProcessing') : t('capsule.thinking')}
            </span>
          </div>
        );
        break;
      case 'done':
        center = (
          <CenterText
            os={os}
            kind="default"
            text={message || t('capsule.inserted', { count: insertedChars })}
            color={commandMode ? 'rgba(255, 255, 255, 0.9)' : 'var(--ol-ink-2)'}
          />
        );
        break;
      case 'cancelled':
        center = (
          <CenterText
            os={os}
            kind="default"
            text={t('capsule.cancelled')}
            color={commandMode ? 'rgba(255, 255, 255, 0.72)' : 'var(--ol-ink-3)'}
          />
        );
        break;
      case 'error':
        center = <CenterText os={os} kind="error" text={message || t('capsule.error')} color="var(--ol-err)" />;
        break;
      default:
        center = <AudioBars level={0} />;
    }
  }

  const ambient = state === 'recording' ? Math.min(1, Math.max(0, level)) : 0;
  const scale = os === 'win' ? 1 : 1 + ambient * 0.012;
  const shadowAlpha = 0.12 + ambient * 0.06;
  const showInlineMode = os !== 'win' && Boolean(modeLabel) && (state === 'recording' || state === 'polishing');
  const dotColor = airGapActive
    ? '#B45309'
    : commandMode
      ? '#D97757'
      : translation || holdMode
        ? 'var(--ol-blue)'
        : 'var(--ol-ok)';

  return (
    <>
      {showCaptionContent && (
        <div
          aria-hidden={!showCaptionContent}
          style={{
            position: 'absolute',
            left: '50%',
            bottom: captionBottom,
            width: 'calc(100% - 36px)',
            maxWidth: 420,
            transform: 'translateX(-50%)',
            pointerEvents: 'none',
            display: 'flex',
            justifyContent: 'center',
            zIndex: 2,
          }}
        >
          <div
            aria-label={presentedCaption}
            style={{
              maxWidth: '100%',
              padding: '7px 14px',
              borderRadius: 11,
              background: commandMode ? 'rgba(34, 34, 36, 0.90)' : 'rgba(255, 255, 255, 0.94)',
              backdropFilter: 'blur(24px) saturate(160%)',
              WebkitBackdropFilter: 'blur(24px) saturate(160%)',
              boxShadow: commandMode
                ? '0 8px 22px rgba(0, 0, 0, 0.32), 0 0 0 0.5px rgba(255, 255, 255, 0.14)'
                : '0 6px 18px rgba(0, 0, 0, 0.08), 0 0 0 0.5px rgba(0, 0, 0, 0.08)',
              color: commandMode ? 'rgba(255, 255, 255, 0.94)' : '#1D1D1F',
              fontFamily: 'var(--ol-font-sans)',
              fontSize: 12.5,
              fontWeight: 400,
              lineHeight: 1.48,
              textAlign: 'center',
              overflow: 'hidden',
              display: '-webkit-box',
              WebkitBoxOrient: 'vertical',
              WebkitLineClamp: 2,
              wordBreak: 'break-word',
              opacity: captionLeaving ? 0 : 1,
              transform: captionLeaving ? 'translateY(3px)' : 'translateY(0)',
              animation: captionLeaving ? 'none' : 'cap-caption-in .24s cubic-bezier(.16,1,.3,1) both',
              transition: 'opacity .16s ease-out, transform .18s ease-out',
            }}
          >
            {presentedCaption}
          </div>
        </div>
      )}

      <div
        style={{
          display: 'inline-flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 8,
          padding: '0 7px',
          minWidth: os === 'win' ? metrics.width : showInlineMode ? 228 : 168,
          maxWidth: os === 'win' ? metrics.width : 300,
          height: metrics.height,
          boxSizing: metrics.boxSizing,
          borderRadius: 999,
          background: commandMode
            ? 'rgba(28, 28, 30, 0.92)'
            : airGapActive
              ? 'rgba(255, 248, 232, 0.96)'
              : 'rgba(255, 255, 255, 0.94)',
          backdropFilter: 'blur(28px) saturate(170%)',
          WebkitBackdropFilter: 'blur(28px) saturate(170%)',
          boxShadow: commandMode
            ? `0 12px 30px rgba(0, 0, 0, ${(0.34 + ambient * 0.08).toFixed(3)}), 0 0 0 0.5px rgba(255, 255, 255, 0.14)`
            : airGapActive
              ? `0 10px 28px rgba(146, 64, 14, ${(0.14 + ambient * 0.06).toFixed(3)}), 0 0 0 1px rgba(180, 83, 9, 0.34)`
              : `0 10px 26px rgba(0, 0, 0, ${shadowAlpha.toFixed(3)}), 0 0 0 0.5px rgba(0, 0, 0, 0.09)`,
          color: commandMode ? '#F5F5F7' : airGapActive ? '#78350F' : '#1D1D1F',
          fontFamily: 'var(--ol-font-sans)',
          transform: `scale(${scale.toFixed(4)})`,
          transformOrigin: 'center',
          transition: 'transform 0.08s var(--ol-motion-quick), box-shadow 0.16s var(--ol-motion-quick), background 0.18s var(--ol-motion-soft)',
          willChange: 'transform, box-shadow',
        }}
      >
        <CircleButton variant="cancel" enabled={enabled} darkSurface={commandMode} onClick={onCancel} />

        {showInlineMode && (
          <button
            type="button"
            onClick={onToggleMode}
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 5,
              padding: '0 9px 0 2px',
              borderRight: commandMode
                ? '0.5px solid rgba(255, 255, 255, 0.14)'
                : airGapActive
                  ? '0.5px solid rgba(180, 83, 9, 0.22)'
                  : '0.5px solid rgba(0, 0, 0, 0.10)',
              fontSize: 11.5,
              fontWeight: airGapActive ? 550 : 400,
              color: commandMode ? 'rgba(255, 255, 255, 0.88)' : airGapActive ? '#92400E' : '#424245',
              whiteSpace: 'nowrap',
              cursor: 'pointer',
              background: 'transparent',
            }}
          >
            <span
              style={{
                width: 5,
                height: 5,
                borderRadius: '50%',
                background: dotColor,
                flexShrink: 0,
              }}
            />
            <span>{modeLabel}</span>
          </button>
        )}

        <div style={{ flex: 1, minWidth: 0, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
          {center}
        </div>

        <CircleButton variant="confirm" enabled={enabled} darkSurface={commandMode} onClick={onConfirm} />
      </div>
    </>
  );
}

const EXIT_ANIM_MS = 320;
const INITIAL_VISIBLE_STATE: CapsuleState = isTauri ? 'idle' : 'recording';

export function Capsule() {
  const { t } = useTranslation();
  const os = detectOS();
  const metrics = getCapsulePillMetrics(os);
  const [state, setState] = useState<CapsuleState>(INITIAL_VISIBLE_STATE);
  const [level, setLevel] = useState<number>(isTauri ? 0 : 0.6);
  const [insertedChars, setInsertedChars] = useState<number>(0);
  const [message, setMessage] = useState<string | undefined>();
  const [translation, setTranslation] = useState<boolean>(false);
  const [showLiveTranscript, setShowLiveTranscript] = useState<boolean>(true);
  const [liveTranscriptMode, setLiveTranscriptMode] = useState<LiveTranscriptMode>('smart');
  const [liveTranscript, setLiveTranscript] = useState<string>(
    isTauri ? '' : '双行中文实时流式字幕拥有充足的顶部净空，绝不再发生削顶或重叠。',
  );
  const [sceneNotice, setSceneNotice] = useState<SceneRecognitionNotice | null>(null);
  const [snippetNotice, setSnippetNotice] = useState<SnippetHitNotice | null>(null);
  const stateRef = useRef<CapsuleState>(INITIAL_VISIBLE_STATE);
  const sceneNoticeTimer = useRef<number | null>(null);
  const snippetNoticeTimer = useRef<number | null>(null);
  const [leaving, setLeaving] = useState<boolean>(false);
  const [lastVisibleState, setLastVisibleState] = useState<CapsuleState>(INITIAL_VISIBLE_STATE);
  const [bgPolishingCount, setBgPolishingCount] = useState<number>(0);
  const [clipboardAttached, setClipboardAttached] = useState<boolean>(false);
  const [clipboardImageAttached, setClipboardImageAttached] = useState<boolean>(false);
  const [commandMode, setCommandMode] = useState<boolean>(false);
  const [selectionAttached, setSelectionAttached] = useState<boolean>(false);
  const [gestureHint, setGestureHint] = useState<string>('handsFree');
  const [airGapActive, setAirGapActive] = useState<boolean>(false);
  const [morph, setMorph] = useState<CapsuleMorphPayload>({ kind: 'none' });
  const hostMetrics = getCapsuleHostMetrics(os, translation);

  useEffect(() => {
    return () => {
      if (sceneNoticeTimer.current !== null) {
        window.clearTimeout(sceneNoticeTimer.current);
        sceneNoticeTimer.current = null;
      }
      if (snippetNoticeTimer.current !== null) {
        window.clearTimeout(snippetNoticeTimer.current);
        snippetNoticeTimer.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    void getSettings()
      .then(prefs => {
        if (!cancelled) {
          const show = prefs.showLiveTranscript ?? true;
          setShowLiveTranscript(show);
          setLiveTranscriptMode(show ? (prefs.liveTranscriptMode ?? 'smart') : 'off');
        }
      })
      .catch(error => console.warn('[capsule] load live transcript setting failed', error));
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen<CapsulePayload>('capsule:state', event => {
        const p = event.payload;
        const previousState = stateRef.current;
        stateRef.current = p.state;
        setState(p.state);
        setLevel(p.level ?? 0);
        setMessage(p.message ?? undefined);
        if (p.insertedChars != null) setInsertedChars(p.insertedChars);
        setTranslation(p.translation === true);
        setBgPolishingCount(p.backgroundPolishingCount ?? 0);
        setClipboardAttached(p.liveClipboardAttached === true);
        setClipboardImageAttached(p.liveClipboardImageAttached === true);
        setCommandMode(p.commandMode === true);
        setSelectionAttached(p.selectionAttached === true);
        setGestureHint(p.gestureHint ?? 'handsFree');
        setAirGapActive(p.airGapActive === true);
        if (p.state !== 'recording' || previousState !== 'recording') setLiveTranscript('');
      });
      if (cancelled) handle();
      else unlisten = handle;
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let unlistenTranscript: (() => void) | undefined;
    let unlistenPrefs: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const transcriptHandle = await listen<LiveTranscriptPayload>('dictation:partial-transcript', event => {
        if (stateRef.current !== 'recording') return;
        setLiveTranscript(event.payload.text ?? '');
      });
      const prefsHandle = await listen<UserPreferences>('prefs:changed', event => {
        const enabled = event.payload.showLiveTranscript ?? true;
        const mode: LiveTranscriptMode = enabled ? (event.payload.liveTranscriptMode ?? 'smart') : 'off';
        setShowLiveTranscript(enabled);
        setLiveTranscriptMode(mode);
        if (!enabled || mode === 'off') setLiveTranscript('');
      });
      if (cancelled) {
        transcriptHandle();
        prefsHandle();
      } else {
        unlistenTranscript = transcriptHandle;
        unlistenPrefs = prefsHandle;
      }
    })().catch(error => console.warn('[capsule] live transcript listener setup failed', error));
    return () => {
      cancelled = true;
      unlistenTranscript?.();
      unlistenPrefs?.();
    };
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen<SceneRecognitionNoticePayload>('scene-recognition:notice', event => {
        const payload = event.payload;
        const stylePackName = (payload.stylePackName || '').trim();
        if (!stylePackName) return;
        const prefix = payload.applied
          ? t('capsule.sceneRecognitionApplied')
          : t('capsule.sceneRecognitionSuggested');
        const shortcut = !payload.applied && payload.shortcutLabel
          ? ` · ${payload.shortcutLabel}`
          : '';
        setSceneNotice({
          text: `${prefix}「${stylePackName}」${shortcut}`,
          confidence: payload.confidence,
        });
        if (sceneNoticeTimer.current !== null) {
          window.clearTimeout(sceneNoticeTimer.current);
        }
        sceneNoticeTimer.current = window.setTimeout(() => {
          setSceneNotice(null);
          sceneNoticeTimer.current = null;
        }, 2400);
      });
      if (cancelled) handle();
      else unlisten = handle;
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [t]);

  useEffect(() => {
    if (!isTauri) return;
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenSnippetConfirmation((payload: SnippetConfirmationPayload) => {
      setSnippetNotice({
        id: payload.id,
        name: payload.snippet.name,
        triggerPhrase: payload.triggerPhrase,
      });
      if (snippetNoticeTimer.current !== null) {
        window.clearTimeout(snippetNoticeTimer.current);
      }
      snippetNoticeTimer.current = window.setTimeout(() => {
        setSnippetNotice(current => current?.id === payload.id ? null : current);
        snippetNoticeTimer.current = null;
      }, 12000);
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
    if (!isTauri) return;
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenSnippetConfirmationResolved(payload => {
      setSnippetNotice(current => current?.id === payload.id ? null : current);
      if (snippetNoticeTimer.current !== null) {
        window.clearTimeout(snippetNoticeTimer.current);
        snippetNoticeTimer.current = null;
      }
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
    if (!isTauri) return;
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void listenCapsuleMorph(payload => {
      setMorph(payload);
    }).then(unlisten => {
      if (disposed) unlisten();
      else cleanup = unlisten;
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  const morphActive = morph.kind !== 'none';

  useEffect(() => {
    if (state !== 'idle' || morphActive) {
      if (leaving) setLeaving(false);
      if (state !== 'idle') setLastVisibleState(state);
      return undefined;
    }
    if (lastVisibleState === 'idle') return undefined;
    setLeaving(true);
    const timer = setTimeout(() => {
      setLeaving(false);
      setLastVisibleState('idle');
    }, EXIT_ANIM_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state, morphActive]);

  const onCancel = () => {
    void invokeOrMock<void>('cancel_dictation', undefined, () => undefined);
  };

  const onConfirm = () => {
    void invokeOrMock<void>('stop_dictation', undefined, () => undefined);
  };

  if (state === 'idle' && !leaving && !morphActive) {
    return <div style={{ width: 0, height: 0 }} />;
  }

  const renderedState: CapsuleState =
    state !== 'idle'
      ? state
      : morph.kind === 'offlineRescue'
        ? 'error'
        : morphActive
          ? 'done'
          : lastVisibleState;
  const trimmedLive = liveTranscript.trim();
  const smartCaptionTriggered =
    liveTranscriptMode === 'always'
    || (liveTranscriptMode === 'smart'
      && (commandMode || translation || trimmedLive.length >= 18));
  const liveTranscriptVisible =
    !leaving
    && !morphActive
    && showLiveTranscript
    && liveTranscriptMode !== 'off'
    && smartCaptionTriggered
    && renderedState === 'recording'
    && trimmedLive.length > 0;

  // Single concise inline mode label — zero stacked floating top pill, zero AI-slop emojis
  const inlineModeLabel = airGapActive
    ? `🔒 ${t('v2.capsule.airGapActive')}`
    : translation
      ? t('capsule.translating')
      : commandMode
        ? selectionAttached
          ? t('v2.capsule.trackCommandSelection')
          : t('v2.capsule.trackCommand')
        : bgPolishingCount > 0
          ? t('flowTurbo.capsuleBgPolishing', { count: bgPolishingCount })
          : clipboardImageAttached
            ? t('flowTurbo.capsuleImageProtected')
            : clipboardAttached
              ? t('flowTurbo.capsuleClipboardAttached')
              : selectionAttached
                ? t('v2.capsule.trackSelectionHint')
                : gestureHint === 'holdToSend'
                  ? t('v2.capsule.trackHold')
                  : t('v2.capsule.trackExpress');

  const bottomAnchor = os === 'win' ? hostMetrics.bottomInset : hostMetrics.bottomInset;
  const captionBottomOffset = bottomAnchor + metrics.height + 12;

  return (
    <div
      style={{
        width: '100%',
        height: '100%',
        position: 'relative',
        display: 'flex',
        alignItems: 'flex-end',
        justifyContent: 'center',
        paddingLeft: hostMetrics.horizontalInset,
        paddingRight: hostMetrics.horizontalInset,
        paddingBottom: bottomAnchor,
        boxSizing: hostMetrics.boxSizing,
        background: 'transparent',
        animation: leaving
          ? 'capsule-out .32s cubic-bezier(.55,.06,.68,.19) forwards'
          : 'capsule-in .34s cubic-bezier(.16,.86,.32,1.12) both',
        transformOrigin: 'center bottom',
        willChange: 'transform, opacity',
      }}
    >
      {/* Morphing Liquid Capsule deck (Surgical Red/Green Diff, Offline Rescue, X-Ray Revert Pill) */}
      <MorphDeck
        os={os}
        morph={morph}
        bottomOffset={captionBottomOffset}
        onDismissLocal={() => setMorph({ kind: 'none' })}
      />

      {/* Scene recognition transient toast — only shown when no live transcript or morph deck is occupying caption space */}
      {sceneNotice && !liveTranscriptVisible && !morphActive && (
        <div
          style={{
            position: 'absolute',
            left: '50%',
            bottom: captionBottomOffset,
            transform: 'translateX(-50%)',
            pointerEvents: 'none',
            zIndex: 3,
          }}
        >
          <div
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              padding: '4px 11px',
              borderRadius: 999,
              fontSize: 11,
              fontWeight: 450,
              color: '#1D1D1F',
              background: 'rgba(255, 255, 255, 0.94)',
              backdropFilter: 'blur(20px) saturate(160%)',
              WebkitBackdropFilter: 'blur(20px) saturate(160%)',
              boxShadow: '0 6px 18px rgba(0,0,0,0.08), 0 0 0 0.5px rgba(0,0,0,0.08)',
              whiteSpace: 'nowrap',
            }}
          >
            <span style={{ width: 5, height: 5, borderRadius: 999, background: 'var(--ol-blue)' }} />
            <span>{sceneNotice.text}</span>
            <span style={{ color: 'var(--ol-ink-4)' }}>{sceneNotice.confidence}%</span>
          </div>
        </div>
      )}

      {/* Right-side snippet match card */}
      {snippetNotice && (
        <div
          style={{
            position: 'absolute',
            left: '50%',
            bottom: bottomAnchor,
            transform: 'translateX(128px)',
            pointerEvents: 'none',
          }}
        >
          <div
            style={{
              width: 176,
              minHeight: 40,
              boxSizing: 'border-box',
              display: 'flex',
              alignItems: 'center',
              gap: 8,
              padding: '6px 10px',
              borderRadius: 10,
              color: 'var(--ol-ink)',
              background: 'rgba(255, 255, 255, 0.94)',
              backdropFilter: 'blur(22px) saturate(160%)',
              WebkitBackdropFilter: 'blur(22px) saturate(160%)',
              boxShadow: '0 8px 22px rgba(0, 0, 0, 0.10), 0 0 0 0.5px rgba(0, 0, 0, 0.08)',
            }}
          >
            <span
              style={{
                width: 6,
                height: 6,
                borderRadius: 999,
                background: 'var(--ol-blue)',
                flexShrink: 0,
              }}
            />
            <div style={{ minWidth: 0, flex: 1 }}>
              <div
                style={{
                  fontSize: 11,
                  fontWeight: 500,
                  color: 'var(--ol-ink)',
                  whiteSpace: 'nowrap',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                }}
              >
                {t('capsule.snippetMatched', { name: snippetNotice.name })}
              </div>
              <div
                style={{
                  marginTop: 1,
                  fontSize: 10,
                  color: 'var(--ol-ink-4)',
                  whiteSpace: 'nowrap',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                }}
              >
                {snippetNotice.triggerPhrase
                  ? t('capsule.snippetTrigger', { trigger: snippetNotice.triggerPhrase })
                  : t('capsule.snippetConfirmHint')}
              </div>
            </div>
          </div>
        </div>
      )}

      <Pill
        os={os}
        state={renderedState}
        level={leaving ? 0 : level}
        insertedChars={insertedChars}
        message={message}
        liveTranscript={liveTranscriptVisible ? liveTranscript : undefined}
        captionBottom={captionBottomOffset}
        commandMode={commandMode}
        holdMode={gestureHint === 'holdToSend'}
        translation={translation}
        airGapActive={airGapActive}
        modeLabel={inlineModeLabel}
        onToggleMode={() => {
          void toggleDictationCommandMode().then(next => setCommandMode(next));
        }}
        onCancel={onCancel}
        onConfirm={onConfirm}
      />

      <style>{`
        @keyframes capsule-in {
          from { opacity: 0; transform: scaleX(.22) scaleY(.96); }
          to   { opacity: 1; transform: scaleX(1)   scaleY(1); }
        }
        @keyframes capsule-out {
          from { opacity: 1; transform: scaleX(1)   translateY(0); }
          to   { opacity: 0; transform: scaleX(.22) translateY(6px); }
        }
        @keyframes cap-shine {
          0%   { background-position: 200% center; }
          100% { background-position: -200% center; }
        }
        @keyframes cap-state-enter {
          from { opacity: 0; transform: translateY(2px); }
          to   { opacity: 1; transform: translateY(0); }
        }
        @keyframes cap-caption-in {
          from { opacity: 0; transform: translateY(3px); }
          to   { opacity: 1; transform: translateY(0); }
        }
      `}</style>
    </div>
  );
}
