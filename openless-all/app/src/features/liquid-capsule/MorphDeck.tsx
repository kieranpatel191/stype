import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { OS } from '../../components/WindowChrome';
import {
  capsuleAcceptLearnedEdit,
  capsuleApplySurgicalEdit,
  capsuleDiscardSurgicalEdit,
  capsuleOfflineRescueRetry,
  capsuleRefineSurgicalEdit,
  capsuleRevertXrayToRaw,
  openExternal,
  openMainWindowToLocalAsr,
} from '../../lib/ipc';
import { renderQaMarkdown } from '../../lib/qaMarkdown';
import type { CapsuleMorphPayload } from '../../lib/types';

interface MorphDeckProps {
  os: OS;
  morph: CapsuleMorphPayload;
  bottomOffset: number;
  onDismissLocal: () => void;
}

function SparkIcon() {
  return (
    <svg width="13" height="13" viewBox="0 0 16 16" fill="none" style={{ flexShrink: 0 }}>
      <path
        d="M8 1.6L9.55 6.45L14.4 8L9.55 9.55L8 14.4L6.45 9.55L1.6 8L6.45 6.45L8 1.6Z"
        fill="#16A34A"
      />
    </svg>
  );
}

function MicMiniIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 16 16" fill="none" style={{ flexShrink: 0 }}>
      <rect x="5.5" y="2" width="5" height="8" rx="2.5" stroke="currentColor" strokeWidth="1.4" />
      <path
        d="M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.2"
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinecap="round"
      />
    </svg>
  );
}

function CopyMiniIcon({ copied }: { copied: boolean }) {
  if (copied) {
    return (
      <svg width="12" height="12" viewBox="0 0 16 16" fill="none" style={{ flexShrink: 0 }}>
        <path
          d="M3.2 8.4L6.5 11.6L12.8 4.8"
          stroke="#16A34A"
          strokeWidth="1.6"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }
  return (
    <svg width="12" height="12" viewBox="0 0 16 16" fill="none" style={{ flexShrink: 0 }}>
      <rect x="5.5" y="5.5" width="7.5" height="7.5" rx="1.8" stroke="currentColor" strokeWidth="1.35" />
      <path
        d="M10.5 3.5H4.8A1.8 1.8 0 0 0 3 5.3V11"
        stroke="currentColor"
        strokeWidth="1.35"
        strokeLinecap="round"
      />
    </svg>
  );
}

function CloseMiniIcon() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
      <path d="M2 2l6 6M8 2L2 8" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </svg>
  );
}

export function MorphDeck({ os, morph, bottomOffset, onDismissLocal }: MorphDeckProps) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [revertedToast, setRevertedToast] = useState(false);
  const [citationsOpen, setCitationsOpen] = useState(false);
  const [actionErr, setActionErr] = useState<string | null>(null);
  const [hasMoreBelow, setHasMoreBelow] = useState(false);
  const bodyScrollRef = useRef<HTMLDivElement | null>(null);

  const syncScrollFade = useCallback(() => {
    const el = bodyScrollRef.current;
    if (!el) {
      setHasMoreBelow(false);
      return;
    }
    const remaining = el.scrollHeight - el.scrollTop - el.clientHeight;
    setHasMoreBelow(remaining > 6);
  }, []);

  useEffect(() => {
    setCopied(false);
    setCitationsOpen(false);
    setActionErr(null);
    const frame = window.requestAnimationFrame(syncScrollFade);
    return () => window.cancelAnimationFrame(frame);
  }, [morph, syncScrollFade]);

  const renderedCommandHtml = useMemo(() => {
    if (morph.kind !== 'commandCard') return '';
    return renderQaMarkdown(morph.outputText);
  }, [morph]);

  const confirmShortcutLabel = os === 'win' ? 'Alt+↵' : '⌥↩';

  const handleConfirmSheet = useCallback(() => {
    if (busy !== null) return;
    setBusy('confirm');
    setActionErr(null);
    void capsuleApplySurgicalEdit()
      .then(() => onDismissLocal())
      .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
      .finally(() => setBusy(null));
  }, [busy, onDismissLocal]);

  const handleDismissSheet = useCallback(() => {
    if (busy !== null) return;
    void capsuleDiscardSurgicalEdit();
    onDismissLocal();
  }, [busy, onDismissLocal]);

  useEffect(() => {
    if (morph.kind !== 'commandCard' && morph.kind !== 'surgicalDiff') return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        handleDismissSheet();
      } else if (e.key === 'Enter' && !e.shiftKey) {
        const sel = window.getSelection()?.toString() ?? '';
        if (!sel) {
          e.preventDefault();
          handleConfirmSheet();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [morph.kind, handleConfirmSheet, handleDismissSheet]);

  if (morph.kind === 'none') {
    return null;
  }

  if (morph.kind === 'learnedEdit') {
    const label =
      morph.wrong && morph.right
        ? t('v2.morph.learnedPair', { wrong: morph.wrong, right: morph.right })
        : morph.summary;
    return (
      <div
        style={{
          position: 'absolute',
          left: '50%',
          bottom: bottomOffset,
          transform: 'translateX(-50%)',
          maxWidth: os === 'win' ? 436 : 504,
          zIndex: 6,
          pointerEvents: 'auto',
          animation: 'cap-caption-in .22s cubic-bezier(.16,1,.3,1) both',
        }}
      >
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 8,
            minHeight: 32,
            padding: '3px 6px 3px 12px',
            borderRadius: 999,
            background: '#FFFFFF',
            boxShadow: '0 10px 26px rgba(15, 23, 42, 0.14), 0 0 0 0.5px rgba(15, 23, 42, 0.10)',
            fontFamily: 'var(--ol-font-sans)',
            fontSize: 11.5,
            color: '#1D1D1F',
            whiteSpace: 'nowrap',
          }}
        >
          <span
            style={{
              width: 6,
              height: 6,
              borderRadius: '50%',
              background: '#16A34A',
              flexShrink: 0,
            }}
          />
          <span style={{ maxWidth: 290, overflow: 'hidden', textOverflow: 'ellipsis' }}>
            {label}
          </span>
          <button
            type="button"
            disabled={busy !== null}
            onClick={() => {
              setBusy('learn');
              void capsuleAcceptLearnedEdit(morph.editId)
                .then(() => onDismissLocal())
                .catch(() => onDismissLocal())
                .finally(() => setBusy(null));
            }}
            style={{
              padding: '3px 10px',
              borderRadius: 999,
              border: 0,
              background: '#1D1D1F',
              color: '#FFFFFF',
              fontFamily: 'inherit',
              fontSize: 11,
              fontWeight: 600,
              cursor: busy ? 'not-allowed' : 'pointer',
            }}
          >
            {t('v2.morph.btnAcceptLearned')}
          </button>
          <button
            type="button"
            aria-label={t('common.close')}
            onClick={() => {
              void capsuleDiscardSurgicalEdit();
              onDismissLocal();
            }}
            style={{
              width: 22,
              height: 22,
              borderRadius: '50%',
              border: 0,
              background: 'transparent',
              color: '#6E6E73',
              fontSize: 13,
              cursor: 'pointer',
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
            }}
          >
            ×
          </button>
        </div>
      </div>
    );
  }

  if (morph.kind === 'commandCard') {
    const hasCitations = morph.citations.length > 0;
    const headerPrompt = morph.instruction?.trim() || t('v2.morph.cmdCardTitle');
    return (
      <div
        style={{
          position: 'absolute',
          left: '50%',
          bottom: bottomOffset,
          transform: 'translateX(-50%)',
          width: 'calc(100% - 32px)',
          maxWidth: os === 'win' ? 452 : 484,
          zIndex: 7,
          pointerEvents: 'auto',
          animation: 'cap-caption-in .22s cubic-bezier(.16,1,.3,1) both',
        }}
      >
        <div
          style={{
            maxHeight: os === 'win' ? 320 : 344,
            boxSizing: 'border-box',
            borderRadius: 16,
            background: '#FFFFFF',
            boxShadow:
              '0 20px 44px -12px rgba(15, 23, 42, 0.22), 0 4px 14px rgba(15, 23, 42, 0.08), 0 0 0 0.5px rgba(15, 23, 42, 0.11)',
            fontFamily: 'var(--ol-font-sans)',
            color: '#101828',
            display: 'flex',
            flexDirection: 'column',
            overflow: 'hidden',
          }}
        >
          {/* 1. Quiet Single-Line Context Header */}
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
              padding: '9px 10px 8px 14px',
              borderBottom: '0.5px solid rgba(15, 23, 42, 0.06)',
              flexShrink: 0,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 7, minWidth: 0, flex: 1 }}>
              <SparkIcon />
              <span
                title={headerPrompt}
                style={{
                  fontSize: 12,
                  fontWeight: 450,
                  color: '#667085',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {headerPrompt}
              </span>
            </div>

            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 5, flexShrink: 0 }}>
              {hasCitations && (
                <button
                  type="button"
                  onClick={() => {
                    setCitationsOpen(v => !v);
                    window.requestAnimationFrame(syncScrollFade);
                  }}
                  style={{
                    padding: '2px 8px',
                    borderRadius: 999,
                    border: 'none',
                    background: '#F2F4F7',
                    color: '#344054',
                    fontFamily: 'inherit',
                    fontSize: 11,
                    fontWeight: 500,
                    cursor: 'pointer',
                    fontVariantNumeric: 'tabular-nums',
                  }}
                >
                  {t('v2.morph.citationsBadge', { count: morph.citations.length })}{' '}
                  {citationsOpen ? '▴' : '▾'}
                </button>
              )}
              <button
                type="button"
                className="stype-sheet-close"
                aria-label={t('common.close')}
                title={`${t('common.close')} (Esc)`}
                onClick={handleDismissSheet}
              >
                <CloseMiniIcon />
              </button>
            </div>
          </div>

          {hasCitations && citationsOpen && (
            <div
              style={{
                display: 'flex',
                gap: 5,
                flexWrap: 'wrap',
                padding: '7px 14px',
                background: '#F9FAFB',
                borderBottom: '0.5px solid rgba(15, 23, 42, 0.05)',
                flexShrink: 0,
              }}
            >
              {morph.citations.map((cite, idx) => (
                <button
                  key={`${cite.domain}-${idx}`}
                  type="button"
                  onClick={() => void openExternal(cite.url)}
                  title={cite.snippet}
                  style={{
                    maxWidth: 220,
                    padding: '2px 8px',
                    borderRadius: 6,
                    border: '0.5px solid rgba(15, 23, 42, 0.08)',
                    background: '#FFFFFF',
                    color: '#344054',
                    fontFamily: 'inherit',
                    fontSize: 10.5,
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                    whiteSpace: 'nowrap',
                    cursor: 'pointer',
                  }}
                >
                  {cite.domain} · {cite.title}
                </button>
              ))}
            </div>
          )}

          {/* 2. De-Boxed Editorial Reading Canvas (Sanitized Structured Markdown) */}
          <div
            ref={bodyScrollRef}
            onScroll={syncScrollFade}
            className="ol-thinscroll stype-ai-sheet-md"
            style={{
              maxHeight: citationsOpen ? 168 : os === 'win' ? 198 : 228,
              overflowY: 'auto',
              padding: '12px 16px 14px',
              WebkitMaskImage: hasMoreBelow
                ? 'linear-gradient(to bottom, #000 calc(100% - 18px), transparent 100%)'
                : 'none',
              maskImage: hasMoreBelow
                ? 'linear-gradient(to bottom, #000 calc(100% - 18px), transparent 100%)'
                : 'none',
            }}
            onClick={e => {
              const anchor = (e.target as HTMLElement | null)?.closest('a');
              if (anchor) {
                e.preventDefault();
                const href = anchor.getAttribute('href');
                if (href) void openExternal(href);
              }
            }}
            dangerouslySetInnerHTML={{ __html: renderedCommandHtml }}
          />

          {actionErr && (
            <div style={{ padding: '0 16px 6px', fontSize: 11, color: '#DC2626' }}>{actionErr}</div>
          )}

          {/* 3. Clean Action Bar: Borderless Ghost Tools on Left, Single Confident CTA on Right */}
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
              padding: '7px 10px 8px 10px',
              background: '#FAFAFC',
              borderTop: '0.5px solid rgba(15, 23, 42, 0.06)',
              flexShrink: 0,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 2 }}>
              <button
                type="button"
                className="stype-ghost-btn"
                disabled={busy !== null}
                onClick={() => {
                  setBusy('refine');
                  setActionErr(null);
                  void capsuleRefineSurgicalEdit()
                    .then(() => onDismissLocal())
                    .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                    .finally(() => setBusy(null));
                }}
              >
                <MicMiniIcon />
                <span>{t('v2.morph.btnFollowUpVoice')}</span>
              </button>

              <button
                type="button"
                className="stype-ghost-btn"
                onClick={() => {
                  void navigator.clipboard.writeText(morph.outputText).then(() => {
                    setCopied(true);
                    window.setTimeout(() => setCopied(false), 1500);
                  });
                }}
                style={{ color: copied ? '#16A34A' : undefined }}
              >
                <CopyMiniIcon copied={copied} />
                <span>{copied ? t('v2.morph.btnCopied') : t('v2.morph.btnCopy')}</span>
              </button>
            </div>

            <button
              type="button"
              className="stype-primary-cta"
              disabled={busy !== null}
              onClick={handleConfirmSheet}
            >
              <span>
                {busy === 'confirm' ? t('v2.morph.applyingReplace') : t('v2.morph.btnInsertCleanCursor')}
              </span>
              {busy !== 'confirm' && (
                <span className="stype-cta-kbd">{confirmShortcutLabel}</span>
              )}
            </button>
          </div>
        </div>
        <MorphSheetStyles />
      </div>
    );
  }

  if (morph.kind === 'xrayToast') {
    const summaryText = revertedToast
      ? t('v2.morph.xrayRevertedDone')
      : morph.autoGuarded
        ? t('v2.morph.xrayAutoGuarded')
        : morph.lockedCount > 0
          ? t('v2.morph.xrayLockedCount', { count: morph.lockedCount })
          : t('v2.morph.xrayPolishedWith', { style: morph.styleLabel });

    return (
      <div
        style={{
          position: 'absolute',
          left: '50%',
          bottom: bottomOffset,
          transform: 'translateX(-50%)',
          maxWidth: os === 'win' ? 430 : 496,
          zIndex: 6,
          pointerEvents: 'auto',
          animation: 'cap-caption-in .22s cubic-bezier(.16,1,.3,1) both',
        }}
      >
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 8,
            minHeight: 30,
            padding: morph.canRevertRaw && !revertedToast ? '3px 5px 3px 11px' : '4px 12px',
            borderRadius: 999,
            background: '#FFFFFF',
            boxShadow: '0 8px 22px rgba(15, 23, 42, 0.12), 0 0 0 0.5px rgba(15, 23, 42, 0.09)',
            fontFamily: 'var(--ol-font-sans)',
            fontSize: 11.5,
            color: '#1D1D1F',
            whiteSpace: 'nowrap',
          }}
        >
          <span
            style={{
              width: 6,
              height: 6,
              borderRadius: '50%',
              background: morph.autoGuarded ? '#D97706' : '#059669',
              flexShrink: 0,
            }}
          />
          <span
            style={{
              maxWidth: 320,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              fontVariantNumeric: 'tabular-nums',
            }}
          >
            {summaryText}
          </span>
          {morph.canRevertRaw && !revertedToast && (
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => {
                setBusy('revert');
                void capsuleRevertXrayToRaw()
                  .then(() => {
                    setRevertedToast(true);
                    window.setTimeout(() => {
                      setRevertedToast(false);
                      onDismissLocal();
                    }, 900);
                  })
                  .catch(() => onDismissLocal())
                  .finally(() => setBusy(null));
              }}
              style={{
                padding: '3px 9px',
                borderRadius: 999,
                border: '0.5px solid rgba(0, 0, 0, 0.10)',
                background: '#F3F3F6',
                color: '#1D1D1F',
                fontFamily: 'inherit',
                fontSize: 11,
                fontWeight: 550,
                cursor: busy ? 'not-allowed' : 'pointer',
              }}
            >
              {t('v2.morph.btnRevertRaw')}
            </button>
          )}
        </div>
      </div>
    );
  }

  if (morph.kind === 'offlineRescue') {
    const durationSec = Math.max(0.5, morph.durationMs / 1000).toFixed(1);
    return (
      <div
        style={{
          position: 'absolute',
          left: '50%',
          bottom: bottomOffset,
          transform: 'translateX(-50%)',
          width: 'calc(100% - 28px)',
          maxWidth: os === 'win' ? 436 : 488,
          zIndex: 7,
          pointerEvents: 'auto',
          animation: 'cap-caption-in .24s cubic-bezier(.16,1,.3,1) both',
        }}
      >
        <div
          style={{
            padding: '11px 13px',
            borderRadius: 14,
            background: '#FFFBF2',
            boxShadow: '0 14px 34px rgba(120, 53, 15, 0.16), 0 0 0 1px rgba(180, 83, 9, 0.24)',
            fontFamily: 'var(--ol-font-sans)',
            color: '#451A03',
            display: 'grid',
            gap: 8,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
              <span style={{ width: 7, height: 7, borderRadius: '50%', background: '#D97706', flexShrink: 0 }} />
              <span style={{ fontSize: 12, fontWeight: 650, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {t('v2.morph.rescueTitle')}
              </span>
            </div>
            <span
              style={{
                padding: '1px 7px',
                borderRadius: 999,
                background: 'rgba(217, 119, 6, 0.12)',
                color: '#92400E',
                fontSize: 10.5,
                fontWeight: 600,
                fontVariantNumeric: 'tabular-nums',
                flexShrink: 0,
              }}
            >
              {durationSec}s WAV
            </span>
          </div>

          <div style={{ fontSize: 11.5, color: '#78350F', lineHeight: 1.45 }}>
            {actionErr || morph.errorTitle || t('v2.morph.rescueVaultHint')}
          </div>

          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => {
                void capsuleDiscardSurgicalEdit();
                onDismissLocal();
              }}
              style={{
                padding: '5px 10px',
                borderRadius: 8,
                border: '0.5px solid rgba(120, 53, 15, 0.18)',
                background: 'rgba(255, 255, 255, 0.72)',
                color: '#78350F',
                fontFamily: 'inherit',
                fontSize: 11.5,
                fontWeight: 500,
                cursor: busy ? 'not-allowed' : 'pointer',
              }}
            >
              {t('common.close')}
            </button>

            {morph.localModelReady ? (
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => {
                  setBusy('rescue');
                  setActionErr(null);
                  void capsuleOfflineRescueRetry()
                    .then(() => onDismissLocal())
                    .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                    .finally(() => setBusy(null));
                }}
                style={{
                  padding: '5px 12px',
                  borderRadius: 8,
                  border: 0,
                  background: '#B45309',
                  color: '#FFFFFF',
                  fontFamily: 'inherit',
                  fontSize: 11.5,
                  fontWeight: 600,
                  cursor: busy ? 'not-allowed' : 'pointer',
                }}
              >
                {busy === 'rescue' ? t('v2.morph.retryingOffline') : t('v2.morph.btnRetryOffline')}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => {
                  void openMainWindowToLocalAsr();
                  void capsuleDiscardSurgicalEdit();
                  onDismissLocal();
                }}
                style={{
                  padding: '5px 12px',
                  borderRadius: 8,
                  border: 0,
                  background: '#1D1D1F',
                  color: '#FFFFFF',
                  fontFamily: 'inherit',
                  fontSize: 11.5,
                  fontWeight: 600,
                  cursor: 'pointer',
                }}
              >
                {t('v2.morph.btnOpenOfflineSetup')}
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  // morph.kind === 'surgicalDiff'
  const diffHeaderPrompt = morph.instruction?.trim() || t('v2.morph.diffTitle');
  return (
    <div
      style={{
        position: 'absolute',
        left: '50%',
        bottom: bottomOffset,
        transform: 'translateX(-50%)',
        width: 'calc(100% - 32px)',
        maxWidth: os === 'win' ? 452 : 484,
        zIndex: 7,
        pointerEvents: 'auto',
        animation: 'cap-caption-in .22s cubic-bezier(.16,1,.3,1) both',
      }}
    >
      <div
        style={{
          maxHeight: os === 'win' ? 308 : 332,
          boxSizing: 'border-box',
          borderRadius: 16,
          background: '#FFFFFF',
          boxShadow:
            '0 20px 44px -12px rgba(15, 23, 42, 0.22), 0 4px 14px rgba(15, 23, 42, 0.08), 0 0 0 0.5px rgba(15, 23, 42, 0.11)',
          fontFamily: 'var(--ol-font-sans)',
          color: '#101828',
          display: 'flex',
          flexDirection: 'column',
          overflow: 'hidden',
        }}
      >
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            padding: '9px 10px 8px 14px',
            borderBottom: '0.5px solid rgba(15, 23, 42, 0.06)',
            flexShrink: 0,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 7, minWidth: 0, flex: 1 }}>
            <SparkIcon />
            <span
              title={diffHeaderPrompt}
              style={{
                fontSize: 12,
                fontWeight: 450,
                color: '#667085',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
            >
              {diffHeaderPrompt}
            </span>
          </div>

          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexShrink: 0 }}>
            <div
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                fontSize: 11,
                fontWeight: 600,
                fontVariantNumeric: 'tabular-nums',
              }}
            >
              <span style={{ color: '#DC2626' }}>−{morph.diff.deletedChars}</span>
              <span style={{ color: '#16A34A' }}>+{morph.diff.insertedChars}</span>
            </div>
            <button
              type="button"
              className="stype-sheet-close"
              aria-label={t('common.close')}
              title={`${t('common.close')} (Esc)`}
              onClick={handleDismissSheet}
            >
              <CloseMiniIcon />
            </button>
          </div>
        </div>

        <div
          ref={bodyScrollRef}
          onScroll={syncScrollFade}
          className="ol-thinscroll"
          style={{
            maxHeight: os === 'win' ? 188 : 216,
            overflowY: 'auto',
            padding: '12px 16px 14px',
            fontSize: 13,
            lineHeight: 1.62,
            whiteSpace: 'pre-wrap',
            wordBreak: 'break-word',
            WebkitMaskImage: hasMoreBelow
              ? 'linear-gradient(to bottom, #000 calc(100% - 18px), transparent 100%)'
              : 'none',
            maskImage: hasMoreBelow
              ? 'linear-gradient(to bottom, #000 calc(100% - 18px), transparent 100%)'
              : 'none',
          }}
        >
          {morph.diff.spans.map((span, idx) => {
            if (span.kind === 'delete') {
              return (
                <span
                  key={idx}
                  style={{
                    background: 'rgba(220, 38, 38, 0.10)',
                    color: '#B91C1C',
                    textDecoration: 'line-through',
                    borderRadius: 3,
                    padding: '0 2px',
                  }}
                >
                  {span.text}
                </span>
              );
            }
            if (span.kind === 'insert') {
              return (
                <span
                  key={idx}
                  style={{
                    background: 'rgba(22, 163, 74, 0.13)',
                    color: '#15803D',
                    fontWeight: 500,
                    borderRadius: 3,
                    padding: '0 2px',
                  }}
                >
                  {span.text}
                </span>
              );
            }
            return (
              <span key={idx} style={{ color: '#344054' }}>
                {span.text}
              </span>
            );
          })}
        </div>

        {actionErr && (
          <div style={{ padding: '0 16px 6px', fontSize: 11, color: '#DC2626' }}>{actionErr}</div>
        )}

        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            padding: '7px 10px 8px 10px',
            background: '#FAFAFC',
            borderTop: '0.5px solid rgba(15, 23, 42, 0.06)',
            flexShrink: 0,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 2 }}>
            <button
              type="button"
              className="stype-ghost-btn"
              disabled={busy !== null}
              onClick={() => {
                setBusy('refine');
                setActionErr(null);
                void capsuleRefineSurgicalEdit()
                  .then(() => onDismissLocal())
                  .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                  .finally(() => setBusy(null));
              }}
            >
              <MicMiniIcon />
              <span>{t('v2.morph.btnRefineVoice')}</span>
            </button>

            <button
              type="button"
              className="stype-ghost-btn"
              onClick={() => {
                void navigator.clipboard.writeText(morph.proposedText).then(() => {
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1500);
                });
              }}
              style={{ color: copied ? '#16A34A' : undefined }}
            >
              <CopyMiniIcon copied={copied} />
              <span>{copied ? t('v2.morph.btnCopied') : t('v2.morph.btnCopy')}</span>
            </button>
          </div>

          <button
            type="button"
            className="stype-primary-cta"
            disabled={busy !== null}
            onClick={handleConfirmSheet}
          >
            <span>
              {busy === 'confirm' ? t('v2.morph.applyingReplace') : t('v2.morph.btnApplyReplace')}
            </span>
            {busy !== 'confirm' && (
              <span className="stype-cta-kbd">{confirmShortcutLabel}</span>
            )}
          </button>
        </div>
      </div>
      <MorphSheetStyles />
    </div>
  );
}

function MorphSheetStyles() {
  return (
    <style>{`
      .stype-sheet-close {
        width: 24px;
        height: 24px;
        border-radius: 999px;
        border: none;
        background: transparent;
        color: #98A2B3;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        cursor: pointer;
        padding: 0;
        transition: background 0.14s ease, color 0.14s ease;
      }
      .stype-sheet-close:hover {
        background: #F2F4F7;
        color: #344054;
      }
      .stype-ghost-btn {
        display: inline-flex;
        align-items: center;
        gap: 5px;
        padding: 5px 9px;
        border-radius: 8px;
        border: none;
        background: transparent;
        color: #475467;
        font-family: inherit;
        font-size: 11.5px;
        font-weight: 500;
        cursor: pointer;
        transition: background 0.14s ease, color 0.14s ease;
      }
      .stype-ghost-btn:hover:not(:disabled) {
        background: rgba(15, 23, 42, 0.055);
        color: #101828;
      }
      .stype-ghost-btn:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
      .stype-primary-cta {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        padding: 5px 12px;
        border-radius: 9px;
        border: none;
        background: #16A34A;
        color: #FFFFFF;
        font-family: inherit;
        font-size: 12px;
        font-weight: 600;
        cursor: pointer;
        box-shadow: 0 1px 2px rgba(22, 163, 74, 0.24);
        transition: background 0.14s ease, transform 0.1s ease;
      }
      .stype-primary-cta:hover:not(:disabled) {
        background: #15803D;
      }
      .stype-primary-cta:disabled {
        opacity: 0.55;
        cursor: not-allowed;
      }
      .stype-cta-kbd {
        font-size: 10.5px;
        font-weight: 500;
        letter-spacing: 0.02em;
        padding: 1px 5px;
        border-radius: 4px;
        background: rgba(255, 255, 255, 0.22);
        color: rgba(255, 255, 255, 0.96);
      }
      .stype-ai-sheet-md {
        font-size: 13px;
        line-height: 1.62;
        color: #1D2939;
        word-break: break-word;
      }
      .stype-ai-sheet-md > *:first-child {
        margin-top: 0 !important;
      }
      .stype-ai-sheet-md > *:last-child {
        margin-bottom: 0 !important;
      }
      .stype-ai-sheet-md h1 {
        font-size: 14.5px;
        font-weight: 650;
        color: #101828;
        margin: 10px 0 6px;
        line-height: 1.38;
        letter-spacing: -0.01em;
      }
      .stype-ai-sheet-md h2 {
        font-size: 13.5px;
        font-weight: 600;
        color: #1D2939;
        margin: 10px 0 5px;
        line-height: 1.4;
      }
      .stype-ai-sheet-md h3,
      .stype-ai-sheet-md h4 {
        font-size: 13px;
        font-weight: 600;
        color: #344054;
        margin: 8px 0 4px;
        line-height: 1.42;
      }
      .stype-ai-sheet-md p {
        margin: 0 0 8px;
      }
      .stype-ai-sheet-md ul,
      .stype-ai-sheet-md ol {
        margin: 0 0 8px;
        padding-left: 18px;
      }
      .stype-ai-sheet-md li {
        margin: 3px 0;
      }
      .stype-ai-sheet-md strong {
        font-weight: 600;
        color: #101828;
      }
      .stype-ai-sheet-md code {
        font-family: var(--ol-font-mono);
        font-size: 11.5px;
        padding: 1.5px 5px;
        border-radius: 5px;
        background: #F2F4F7;
        color: #1D2939;
      }
      .stype-ai-sheet-md pre {
        margin: 6px 0 8px;
        padding: 9px 11px;
        border-radius: 8px;
        background: #F8FAFC;
        border: 0.5px solid rgba(15, 23, 42, 0.07);
        overflow-x: auto;
      }
      .stype-ai-sheet-md pre code {
        padding: 0;
        background: transparent;
      }
      .stype-ai-sheet-md blockquote {
        margin: 6px 0 8px;
        padding: 2px 0 2px 10px;
        border-left: 2px solid #D0D5DD;
        color: #475467;
      }
      .stype-ai-sheet-md a {
        color: #16A34A;
        text-decoration: none;
      }
      .stype-ai-sheet-md a:hover {
        text-decoration: underline;
      }
    `}</style>
  );
}
