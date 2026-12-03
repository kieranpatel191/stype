import { useState } from 'react';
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
import type { CapsuleMorphPayload } from '../../lib/types';

interface MorphDeckProps {
  os: OS;
  morph: CapsuleMorphPayload;
  bottomOffset: number;
  onDismissLocal: () => void;
}

export function MorphDeck({ os, morph, bottomOffset, onDismissLocal }: MorphDeckProps) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [revertedToast, setRevertedToast] = useState(false);
  const [citationsOpen, setCitationsOpen] = useState(false);
  const [actionErr, setActionErr] = useState<string | null>(null);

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
            background: 'rgba(255, 255, 255, 0.96)',
            backdropFilter: 'blur(24px) saturate(175%)',
            WebkitBackdropFilter: 'blur(24px) saturate(175%)',
            boxShadow: '0 8px 24px rgba(0, 0, 0, 0.12), 0 0 0 0.5px rgba(0, 0, 0, 0.10)',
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
              background: 'var(--ol-blue)',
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
    return (
      <div
        style={{
          position: 'absolute',
          left: '50%',
          bottom: bottomOffset,
          transform: 'translateX(-50%)',
          width: 'calc(100% - 28px)',
          maxWidth: os === 'win' ? 440 : 508,
          zIndex: 7,
          pointerEvents: 'auto',
          animation: 'cap-caption-in .24s cubic-bezier(.16,1,.3,1) both',
        }}
      >
        <div
          style={{
            maxHeight: os === 'win' ? 196 : 220,
            boxSizing: 'border-box',
            padding: '10px 12px',
            borderRadius: 14,
            background: 'rgba(255, 255, 255, 0.97)',
            backdropFilter: 'blur(28px) saturate(180%)',
            WebkitBackdropFilter: 'blur(28px) saturate(180%)',
            boxShadow: '0 14px 36px rgba(0, 0, 0, 0.15), 0 0 0 0.5px rgba(0, 0, 0, 0.10)',
            fontFamily: 'var(--ol-font-sans)',
            color: '#1D1D1F',
            display: 'flex',
            flexDirection: 'column',
            gap: 7,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0, flex: 1 }}>
              <span style={{ fontSize: 12, color: '#D97757', flexShrink: 0 }}>✦</span>
              <span style={{ fontSize: 11.5, fontWeight: 650, flexShrink: 0 }}>
                {t('v2.morph.cmdCardTitle')}
              </span>
              {morph.instruction && (
                <span
                  style={{
                    fontSize: 11,
                    color: '#6E6E73',
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                    whiteSpace: 'nowrap',
                  }}
                >
                  · {morph.instruction}
                </span>
              )}
            </div>
            {hasCitations && (
              <button
                type="button"
                onClick={() => setCitationsOpen(v => !v)}
                style={{
                  padding: '2px 8px',
                  borderRadius: 999,
                  border: '0.5px solid rgba(0, 0, 0, 0.10)',
                  background: 'rgba(242, 242, 247, 0.92)',
                  color: '#1D1D1F',
                  fontFamily: 'inherit',
                  fontSize: 10.5,
                  fontWeight: 550,
                  cursor: 'pointer',
                  flexShrink: 0,
                  fontVariantNumeric: 'tabular-nums',
                }}
              >
                {t('v2.morph.citationsBadge', { count: morph.citations.length })} {citationsOpen ? '▴' : '▾'}
              </button>
            )}
          </div>

          {hasCitations && citationsOpen && (
            <div style={{ display: 'flex', gap: 5, flexWrap: 'wrap' }}>
              {morph.citations.map((cite, idx) => (
                <button
                  key={`${cite.domain}-${idx}`}
                  type="button"
                  onClick={() => void openExternal(cite.url)}
                  title={cite.snippet}
                  style={{
                    maxWidth: 220,
                    padding: '2px 7px',
                    borderRadius: 6,
                    border: '0.5px solid rgba(0, 0, 0, 0.08)',
                    background: '#F5F5F7',
                    color: '#3A3A3C',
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

          <div
            className="ol-thinscroll"
            style={{
              maxHeight: citationsOpen ? 68 : os === 'win' ? 88 : 108,
              overflowY: 'auto',
              padding: '7px 9px',
              borderRadius: 9,
              background: 'rgba(242, 242, 247, 0.88)',
              fontSize: 12,
              lineHeight: 1.55,
              color: '#1D1D1F',
              whiteSpace: 'pre-wrap',
              wordBreak: 'break-word',
            }}
          >
            {morph.outputText}
          </div>

          {actionErr && <div style={{ fontSize: 11, color: '#DC2626' }}>{actionErr}</div>}

          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => {
                  setBusy('refine');
                  setActionErr(null);
                  void capsuleRefineSurgicalEdit()
                    .then(() => onDismissLocal())
                    .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                    .finally(() => setBusy(null));
                }}
                style={{
                  padding: '4px 9px',
                  borderRadius: 7,
                  border: '0.5px solid rgba(0, 0, 0, 0.10)',
                  background: '#FFFFFF',
                  color: '#1D1D1F',
                  fontFamily: 'inherit',
                  fontSize: 11,
                  fontWeight: 550,
                  cursor: busy ? 'not-allowed' : 'pointer',
                }}
              >
                {t('v2.morph.btnFollowUpVoice')}
              </button>
              <button
                type="button"
                onClick={() => {
                  void navigator.clipboard.writeText(morph.outputText).then(() => {
                    setCopied(true);
                    window.setTimeout(() => setCopied(false), 1500);
                  });
                }}
                style={{
                  padding: '4px 8px',
                  borderRadius: 7,
                  border: '0.5px solid rgba(0, 0, 0, 0.08)',
                  background: 'rgba(242, 242, 247, 0.9)',
                  color: '#424245',
                  fontFamily: 'inherit',
                  fontSize: 11,
                  fontWeight: 500,
                  cursor: 'pointer',
                }}
              >
                {copied ? t('v2.morph.btnCopied') : t('v2.morph.btnCopy')}
              </button>
            </div>

            <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => {
                  void capsuleDiscardSurgicalEdit();
                  onDismissLocal();
                }}
                style={{
                  padding: '4px 9px',
                  borderRadius: 7,
                  border: '0.5px solid rgba(0, 0, 0, 0.09)',
                  background: 'transparent',
                  color: '#6E6E73',
                  fontFamily: 'inherit',
                  fontSize: 11,
                  fontWeight: 500,
                  cursor: busy ? 'not-allowed' : 'pointer',
                }}
              >
                {t('common.close')}
              </button>
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => {
                  setBusy('insert');
                  setActionErr(null);
                  void capsuleApplySurgicalEdit()
                    .then(() => onDismissLocal())
                    .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                    .finally(() => setBusy(null));
                }}
                style={{
                  padding: '4px 12px',
                  borderRadius: 7,
                  border: 0,
                  background: '#1D1D1F',
                  color: '#FFFFFF',
                  fontFamily: 'inherit',
                  fontSize: 11.5,
                  fontWeight: 600,
                  cursor: busy ? 'not-allowed' : 'pointer',
                }}
              >
                {busy === 'insert' ? t('v2.morph.applyingReplace') : t('v2.morph.btnInsertCleanCursor')}
              </button>
            </div>
          </div>
        </div>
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
            background: 'rgba(255, 255, 255, 0.95)',
            backdropFilter: 'blur(24px) saturate(170%)',
            WebkitBackdropFilter: 'blur(24px) saturate(170%)',
            boxShadow: '0 8px 22px rgba(0, 0, 0, 0.10), 0 0 0 0.5px rgba(0, 0, 0, 0.09)',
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
            background: 'rgba(255, 250, 240, 0.97)',
            backdropFilter: 'blur(28px) saturate(175%)',
            WebkitBackdropFilter: 'blur(28px) saturate(175%)',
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
  return (
    <div
      style={{
        position: 'absolute',
        left: '50%',
        bottom: bottomOffset,
        transform: 'translateX(-50%)',
        width: 'calc(100% - 28px)',
        maxWidth: os === 'win' ? 440 : 504,
        zIndex: 7,
        pointerEvents: 'auto',
        animation: 'cap-caption-in .24s cubic-bezier(.16,1,.3,1) both',
      }}
    >
      <div
        style={{
          maxHeight: os === 'win' ? 182 : 206,
          boxSizing: 'border-box',
          padding: '10px 12px',
          borderRadius: 14,
          background: 'rgba(255, 255, 255, 0.96)',
          backdropFilter: 'blur(28px) saturate(180%)',
          WebkitBackdropFilter: 'blur(28px) saturate(180%)',
          boxShadow: '0 14px 36px rgba(0, 0, 0, 0.14), 0 0 0 0.5px rgba(0, 0, 0, 0.10)',
          fontFamily: 'var(--ol-font-sans)',
          color: '#1D1D1F',
          display: 'flex',
          flexDirection: 'column',
          gap: 7,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0, flex: 1 }}>
            <span style={{ width: 6, height: 6, borderRadius: '50%', background: '#D97757', flexShrink: 0 }} />
            <span style={{ fontSize: 11.5, fontWeight: 650, flexShrink: 0 }}>
              {t('v2.morph.diffTitle')}
            </span>
            {morph.instruction && (
              <span
                style={{
                  fontSize: 11,
                  color: '#6E6E73',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                · {morph.instruction}
              </span>
            )}
          </div>
          <div
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              fontSize: 11,
              fontWeight: 600,
              fontVariantNumeric: 'tabular-nums',
              flexShrink: 0,
            }}
          >
            <span style={{ color: '#B91C1C' }}>−{morph.diff.deletedChars}</span>
            <span style={{ color: '#047857' }}>+{morph.diff.insertedChars}</span>
          </div>
        </div>

        <div
          className="ol-thinscroll"
          style={{
            maxHeight: os === 'win' ? 82 : 102,
            overflowY: 'auto',
            padding: '7px 9px',
            borderRadius: 9,
            background: 'rgba(242, 242, 247, 0.88)',
            fontSize: 12,
            lineHeight: 1.55,
            whiteSpace: 'pre-wrap',
            wordBreak: 'break-word',
          }}
        >
          {morph.diff.spans.map((span, idx) => {
            if (span.kind === 'delete') {
              return (
                <span
                  key={idx}
                  style={{
                    background: 'rgba(220, 38, 38, 0.11)',
                    color: '#991B1B',
                    textDecoration: 'line-through',
                    borderRadius: 3,
                    padding: '0 1.5px',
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
                    background: 'rgba(5, 150, 105, 0.14)',
                    color: '#065F46',
                    fontWeight: 500,
                    borderRadius: 3,
                    padding: '0 1.5px',
                  }}
                >
                  {span.text}
                </span>
              );
            }
            return (
              <span key={idx} style={{ color: '#3A3A3C' }}>
                {span.text}
              </span>
            );
          })}
        </div>

        {actionErr && (
          <div style={{ fontSize: 11, color: '#DC2626' }}>{actionErr}</div>
        )}

        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => {
                setBusy('refine');
                setActionErr(null);
                void capsuleRefineSurgicalEdit()
                  .then(() => onDismissLocal())
                  .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                  .finally(() => setBusy(null));
              }}
              style={{
                padding: '4px 9px',
                borderRadius: 7,
                border: '0.5px solid rgba(0, 0, 0, 0.10)',
                background: '#FFFFFF',
                color: '#1D1D1F',
                fontFamily: 'inherit',
                fontSize: 11,
                fontWeight: 550,
                cursor: busy ? 'not-allowed' : 'pointer',
              }}
            >
              {t('v2.morph.btnRefineVoice')}
            </button>
            <button
              type="button"
              onClick={() => {
                void navigator.clipboard.writeText(morph.proposedText).then(() => {
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1500);
                });
              }}
              style={{
                padding: '4px 8px',
                borderRadius: 7,
                border: '0.5px solid rgba(0, 0, 0, 0.08)',
                background: 'rgba(242, 242, 247, 0.9)',
                color: '#424245',
                fontFamily: 'inherit',
                fontSize: 11,
                fontWeight: 500,
                cursor: 'pointer',
              }}
            >
              {copied ? t('v2.morph.btnCopied') : t('v2.morph.btnCopy')}
            </button>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => {
                void capsuleDiscardSurgicalEdit();
                onDismissLocal();
              }}
              style={{
                padding: '4px 9px',
                borderRadius: 7,
                border: '0.5px solid rgba(0, 0, 0, 0.09)',
                background: 'transparent',
                color: '#6E6E73',
                fontFamily: 'inherit',
                fontSize: 11,
                fontWeight: 500,
                cursor: busy ? 'not-allowed' : 'pointer',
              }}
            >
              {t('v2.morph.btnDiscard')}
            </button>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => {
                setBusy('apply');
                setActionErr(null);
                void capsuleApplySurgicalEdit()
                  .then(() => onDismissLocal())
                  .catch(err => setActionErr(err instanceof Error ? err.message : String(err)))
                  .finally(() => setBusy(null));
              }}
              style={{
                padding: '4px 12px',
                borderRadius: 7,
                border: 0,
                background: '#1D1D1F',
                color: '#FFFFFF',
                fontFamily: 'inherit',
                fontSize: 11.5,
                fontWeight: 600,
                cursor: busy ? 'not-allowed' : 'pointer',
              }}
            >
              {busy === 'apply' ? t('v2.morph.applyingReplace') : t('v2.morph.btnApplyReplace')}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
