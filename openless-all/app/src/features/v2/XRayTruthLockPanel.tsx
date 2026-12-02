import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../../components/Icon';
import {
  computeTruthLockDiff,
  getSessionTrace,
  hasAudioRecording,
  readAudioRecording,
  retranscribeHistoryEntry,
} from '../../lib/ipc';
import type {
  DictationSession,
  PipelineStageKind,
  SessionTraceDag,
  TruthLockAuditResult,
} from '../../lib/types';

interface XRayTruthLockPanelProps {
  sessionId: string;
  rawText: string;
  finalText: string;
  lockedTerms?: string[];
  isTranslation?: boolean;
  compact?: boolean;
  onRetranscribed?: (updated: DictationSession) => void;
}

const DEFAULT_AIR_GAP_PATTERNS: string[] = [];

export function XRayTruthLockPanel({
  sessionId,
  rawText,
  finalText,
  lockedTerms = DEFAULT_AIR_GAP_PATTERNS,
  isTranslation = false,
  compact = false,
  onRetranscribed,
}: XRayTruthLockPanelProps) {
  const { t } = useTranslation();
  const [audit, setAudit] = useState<TruthLockAuditResult | null>(null);
  const [trace, setTrace] = useState<SessionTraceDag | null>(null);
  const [audioReady, setAudioReady] = useState(false);
  const [showDiff, setShowDiff] = useState(!compact);
  const [showTrace, setShowTrace] = useState(false);
  const [retranscribing, setRetranscribing] = useState(false);
  const [playingAudio, setPlayingAudio] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const audioUrlRef = useRef<string | null>(null);

  const stopAudioPlayback = () => {
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current = null;
    }
    if (audioUrlRef.current) {
      URL.revokeObjectURL(audioUrlRef.current);
      audioUrlRef.current = null;
    }
    setPlayingAudio(false);
  };

  useEffect(() => {
    return () => stopAudioPlayback();
  }, [sessionId]);

  useEffect(() => {
    let cancelled = false;
    setToast(null);
    void Promise.all([
      computeTruthLockDiff(rawText || '', finalText || '', lockedTerms, isTranslation),
      sessionId ? getSessionTrace(sessionId) : Promise.resolve(null),
      sessionId ? hasAudioRecording(sessionId) : Promise.resolve(false),
    ])
      .then(([auditRes, traceRes, hasWav]) => {
        if (cancelled) return;
        setAudit(auditRes);
        setTrace(traceRes);
        setAudioReady(hasWav);
      })
      .catch(err => {
        console.warn('[v2] xray load failed', err);
      });
    return () => {
      cancelled = true;
    };
  }, [sessionId, rawText, finalText, lockedTerms, isTranslation]);

  if (!audit && !trace && !audioReady) return null;

  const status = audit?.status ?? trace?.truthLockStatus ?? 'skipped';
  const statusColor =
    status === 'verified'
      ? 'var(--ol-ok)'
      : status === 'warning'
        ? 'var(--ol-warn)'
        : 'var(--ol-ink-3)';
  const statusBg =
    status === 'verified'
      ? 'var(--ol-ok-soft)'
      : status === 'warning'
        ? 'var(--ol-warn-soft)'
        : 'var(--ol-surface-2)';
  const statusLabel =
    status === 'verified'
      ? t('v2.xray.truthVerified')
      : status === 'warning'
        ? t('v2.xray.truthWarning')
        : t('v2.xray.truthSkipped');

  const stageTitle = (stage: PipelineStageKind): string =>
    t(`v2.xray.stage_${stage}`);

  const handleTogglePlayAudio = async () => {
    if (!sessionId) return;
    if (playingAudio) {
      stopAudioPlayback();
      return;
    }
    try {
      const rawBytes = await readAudioRecording(sessionId);
      const src = rawBytes instanceof Uint8Array ? rawBytes : new Uint8Array(rawBytes);
      if (src.byteLength === 0) return;
      const copy = new Uint8Array(src.byteLength);
      copy.set(src);
      stopAudioPlayback();
      const blob = new Blob([copy], { type: 'audio/wav' });
      const url = URL.createObjectURL(blob);
      const el = new Audio(url);
      audioUrlRef.current = url;
      audioRef.current = el;
      setPlayingAudio(true);
      el.onended = () => stopAudioPlayback();
      el.onerror = () => stopAudioPlayback();
      await el.play();
    } catch (err) {
      stopAudioPlayback();
      setToast(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRetranscribe = async () => {
    if (!sessionId || retranscribing) return;
    setRetranscribing(true);
    setToast(null);
    try {
      const updated = await retranscribeHistoryEntry(sessionId);
      setToast(t('v2.xray.retranscribeDone'));
      onRetranscribed?.(updated);
    } catch (err) {
      setToast(err instanceof Error ? err.message : String(err));
    } finally {
      setRetranscribing(false);
    }
  };

  return (
    <div
      style={{
        marginTop: compact ? 8 : 12,
        padding: compact ? '8px 9px' : '11px 13px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
        border: '0.5px solid var(--ol-line)',
        display: 'grid',
        gap: 8,
        fontSize: compact ? 11 : 12,
        fontVariantNumeric: 'tabular-nums',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          <span
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 5,
              padding: '2px 8px',
              borderRadius: 999,
              background: statusBg,
              color: statusColor,
              fontWeight: 600,
              fontSize: compact ? 10.5 : 11.5,
            }}
          >
            <Icon name={status === 'warning' ? 'info' : 'check'} size={12} />
            {statusLabel}
          </span>
          {(audit?.lockedAnchors.length ?? 0) > 0 && (
            <span style={{ color: 'var(--ol-ink-3)', fontSize: 11 }}>
              {t('v2.xray.lockedCount', { count: audit?.lockedAnchors.length ?? 0 })}
            </span>
          )}
          {trace?.warmStreamHit && (
            <span
              style={{
                padding: '2px 7px',
                borderRadius: 999,
                background: 'var(--ol-blue-soft)',
                color: 'var(--ol-blue)',
                fontSize: 10.5,
                fontWeight: 600,
              }}
            >
              {t('v2.xray.warmHit', { ms: trace.preRollMs || 320 })}
            </span>
          )}
          {trace?.airGapEnforced && (
            <span
              style={{
                padding: '2px 7px',
                borderRadius: 999,
                background: 'var(--ol-warn-soft)',
                color: 'var(--ol-warn)',
                fontSize: 10.5,
                fontWeight: 600,
              }}
            >
              {t('v2.xray.airGapBadge', { app: trace.airGapMatchedApp || 'App' })}
            </span>
          )}
          {(trace?.workspaceSymbolsInjected ?? 0) > 0 && !compact && (
            <span style={{ color: 'var(--ol-ink-4)', fontSize: 11 }}>
              {t('v2.xray.symbolsInjected', { count: trace?.workspaceSymbolsInjected ?? 0 })}
            </span>
          )}
        </div>

        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          {(audit?.diffSegments.length ?? 0) > 0 && rawText !== finalText && (
            <button
              type="button"
              onClick={() => setShowDiff(v => !v)}
              style={{
                padding: '3px 8px',
                borderRadius: 6,
                border: '0.5px solid var(--ol-line-strong)',
                background: showDiff ? 'var(--ol-surface)' : 'transparent',
                color: 'var(--ol-ink-2)',
                font: 'inherit',
                fontSize: 11,
                cursor: 'pointer',
              }}
            >
              {showDiff ? t('v2.xray.diffHide') : t('v2.xray.diffShow')}
            </button>
          )}
          {(trace?.stages.length ?? 0) > 0 && (
            <button
              type="button"
              onClick={() => setShowTrace(v => !v)}
              style={{
                padding: '3px 8px',
                borderRadius: 6,
                border: '0.5px solid var(--ol-line-strong)',
                background: showTrace ? 'var(--ol-surface)' : 'transparent',
                color: 'var(--ol-ink-2)',
                font: 'inherit',
                fontSize: 11,
                cursor: 'pointer',
              }}
            >
              {showTrace ? t('v2.xray.traceHide') : t('v2.xray.traceShow')}
            </button>
          )}
          {audioReady && (
            <>
              <button
                type="button"
                onClick={() => void handleTogglePlayAudio()}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 4,
                  padding: '3px 9px',
                  borderRadius: 6,
                  border: '0.5px solid var(--ol-line-strong)',
                  background: playingAudio ? 'var(--ol-surface)' : 'transparent',
                  color: 'var(--ol-ink-2)',
                  font: 'inherit',
                  fontSize: 11,
                  fontWeight: 550,
                  cursor: 'pointer',
                }}
              >
                <Icon name="volume" size={11} />
                {playingAudio ? t('v2.xray.stopAudioBtn') : t('v2.xray.playAudioBtn')}
              </button>
              <button
                type="button"
                disabled={retranscribing}
                onClick={() => void handleRetranscribe()}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 4,
                  padding: '3px 9px',
                  borderRadius: 6,
                  border: '0.5px solid var(--ol-blue)',
                  background: 'var(--ol-blue-soft)',
                  color: 'var(--ol-blue)',
                  font: 'inherit',
                  fontSize: 11,
                  fontWeight: 600,
                  cursor: retranscribing ? 'default' : 'pointer',
                }}
              >
                <Icon name="refresh" size={11} />
                {retranscribing ? t('v2.xray.retranscribing') : t('v2.xray.retranscribeBtn')}
              </button>
            </>
          )}
        </div>
      </div>

      {audit && status === 'warning' && (
        <div style={{ display: 'grid', gap: 3, color: 'var(--ol-warn)', fontSize: 11 }}>
          {audit.missingNumbers.length > 0 && (
            <div>{t('v2.xray.missingNumbers', { items: audit.missingNumbers.join(', ') })}</div>
          )}
          {audit.missingLockedTerms.length > 0 && (
            <div>{t('v2.xray.missingTerms', { items: audit.missingLockedTerms.join(', ') })}</div>
          )}
          {audit.negationDropped && <div>{t('v2.xray.negationDropped')}</div>}
        </div>
      )}

      {toast && (
        <div style={{ fontSize: 11, color: 'var(--ol-blue)', fontWeight: 500 }}>
          {toast}
        </div>
      )}

      {showDiff && audit && audit.diffSegments.length > 0 && rawText !== finalText && (
        <div
          style={{
            padding: '8px 10px',
            borderRadius: 'var(--ol-r-sm)',
            background: 'var(--ol-surface)',
            border: '0.5px solid var(--ol-line)',
            lineHeight: 1.65,
            overflowWrap: 'anywhere',
          }}
        >
          {audit.diffSegments.map((seg, idx) => {
            if (seg.op === 'delete') {
              return (
                <span
                  key={`d-${idx}`}
                  style={{
                    background: 'rgba(220, 38, 38, 0.12)',
                    color: 'var(--ol-err)',
                    textDecoration: 'line-through',
                    padding: '0 2px',
                    borderRadius: 3,
                    marginRight: 1,
                  }}
                >
                  {seg.text}
                </span>
              );
            }
            if (seg.op === 'insert') {
              return (
                <span
                  key={`i-${idx}`}
                  style={{
                    background: 'rgba(22, 163, 74, 0.14)',
                    color: 'var(--ol-ok)',
                    fontWeight: 500,
                    padding: '0 2px',
                    borderRadius: 3,
                    marginRight: 1,
                  }}
                >
                  {seg.text}
                </span>
              );
            }
            return (
              <span key={`e-${idx}`} style={{ color: 'var(--ol-ink-2)' }}>
                {seg.text}
              </span>
            );
          })}
        </div>
      )}

      {showTrace && trace && trace.stages.length > 0 && (
        <div
          style={{
            padding: '8px 10px',
            borderRadius: 'var(--ol-r-sm)',
            background: 'var(--ol-surface)',
            border: '0.5px solid var(--ol-line)',
            display: 'grid',
            gap: 5,
          }}
        >
          {trace.stages.map((span, idx) => {
            const dotColor =
              span.status === 'applied'
                ? 'var(--ol-ok)'
                : span.status === 'blocked'
                  ? 'var(--ol-warn)'
                  : span.status === 'fallback'
                    ? 'var(--ol-blue)'
                    : 'var(--ol-ink-4)';
            return (
              <div
                key={`${span.stage}-${idx}`}
                style={{
                  display: 'grid',
                  gridTemplateColumns: '8px minmax(110px, auto) 1fr auto',
                  alignItems: 'center',
                  gap: 8,
                  fontSize: 11,
                }}
              >
                <span style={{ width: 6, height: 6, borderRadius: 999, background: dotColor }} />
                <span style={{ fontWeight: 600, color: 'var(--ol-ink-2)' }}>
                  {stageTitle(span.stage)}
                </span>
                <span style={{ color: 'var(--ol-ink-3)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {span.summary}
                </span>
                <span style={{ color: 'var(--ol-ink-4)', fontVariantNumeric: 'tabular-nums' }}>
                  {span.durationMs}ms
                </span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
