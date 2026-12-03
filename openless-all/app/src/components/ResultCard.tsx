import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { retranscribeHistoryEntry, updateHistoryFinalText } from '../lib/ipc';
import { commitStyleLearningCandidate } from '../lib/styleLearningActions';
import type {
  ContextEvidenceSnapshot,
  ContextUsageSnapshot,
  DictationLatency,
  DictationResultCardPayload,
  StyleEditLearningCandidate,
  StylePackFormatValidationResult,
} from '../lib/types';
import { getResultCardStatusInfo } from '../lib/resultCardStatus';
import { XRayTruthLockPanel } from '../features/v2/XRayTruthLockPanel';
import { Icon } from './Icon';

interface ResultCardProps {
  payload: DictationResultCardPayload;
  onDismiss: () => void;
}

export function ResultCard({ payload, onDismiss }: ResultCardProps) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const [editing, setEditing] = useState(false);
  const [editDraft, setEditDraft] = useState(payload.finalTextPreview || '');
  const [previewDisplay, setPreviewDisplay] = useState(payload.finalTextPreview || '');
  const [candidates, setCandidates] = useState<StyleEditLearningCandidate[]>([]);
  const [savingEdit, setSavingEdit] = useState(false);
  const [quickRetrying, setQuickRetrying] = useState(false);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  const stylePackName = payload.stylePack?.name || t('resultCard.defaultStyle');
  const totalMs = payload.latency?.firstInsertMs ?? payload.latency?.insertDoneMs ?? payload.latency?.totalMs ?? null;
  const chips = useMemo(() => contextChips(payload.contextUsage, t).slice(0, 3), [payload.contextUsage, t]);
  const evidence = useMemo(() => contextEvidenceText(payload.contextEvidence, t), [payload.contextEvidence, t]);
  const sceneRecognitionText = useMemo(() => sceneRecognitionMetaText(payload, t), [payload, t]);
  const latencyBreakdown = useMemo(() => latencyBreakdownText(payload.latency, t), [payload.latency, t]);
  const stylePackFormatText = useMemo(
    () => stylePackFormatValidationText(payload.stylePackFormatValidation, t),
    [payload.stylePackFormatValidation, t],
  );
  const statusInfo = getResultCardStatusInfo(payload.insertStatus);
  const status = t(statusInfo.titleKey);
  const tone = statusTone(statusInfo.tone);

  return (
    <div
      role="status"
      style={{
        position: 'absolute',
        right: 16,
        bottom: 16,
        width: 'min(360px, calc(100% - 32px))',
        zIndex: 30,
        border: '0.5px solid var(--ol-line-strong)',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-glass-bg-strong)',
        boxShadow: 'var(--ol-shadow-soft)',
        color: 'var(--ol-ink)',
        overflow: 'hidden',
        backdropFilter: 'blur(18px)',
      }}
    >
      <button
        type="button"
        onClick={() => setExpanded(value => !value)}
        style={{
          width: '100%',
          padding: '10px 11px',
          border: 0,
          background: 'transparent',
          textAlign: 'left',
          fontFamily: 'inherit',
          cursor: 'default',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
          <span
            style={{
              width: 20,
              height: 20,
              borderRadius: 'var(--ol-r-sm)',
              background: tone.background,
              color: tone.color,
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              flexShrink: 0,
            }}
          >
            <Icon name={statusInfo.icon} size={13} />
          </span>
          <span style={{ minWidth: 0, flex: 1, fontSize: 12.5, fontWeight: 650, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {t('resultCard.summary', {
              status,
              style: stylePackName,
              latency: totalMs == null ? t('resultCard.latencyUnknown') : formatMs(totalMs),
            })}
          </span>
          <span style={{ color: 'var(--ol-ink-4)', display: 'inline-flex', transform: expanded ? 'rotate(180deg)' : undefined }}>
            <Icon name="chevDown" size={14} />
          </span>
        </div>
        {chips.length > 0 && (
          <div style={{ display: 'flex', gap: 6, marginTop: 8, flexWrap: 'wrap' }}>
            {chips.map(chip => (
              <span
                key={chip}
                style={{
                  padding: '3px 6px',
                  borderRadius: 7,
                  border: '0.5px solid var(--ol-line)',
                  background: 'var(--ol-surface-2)',
                  color: 'var(--ol-ink-3)',
                  fontSize: 11,
                  lineHeight: 1.2,
                }}
              >
                {chip}
              </span>
            ))}
          </div>
        )}
      </button>

      {payload.sessionId && payload.insertStatus === 'failed' && (
        <div
          style={{
            padding: '0 11px 9px',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
          }}
        >
          <span style={{ fontSize: 11, color: 'var(--ol-ink-3)' }}>
            {statusNote || t('v2.morph.resultCardRescueHint')}
          </span>
          <button
            type="button"
            disabled={quickRetrying}
            onClick={() => {
              setQuickRetrying(true);
              void retranscribeHistoryEntry(payload.sessionId)
                .then(updated => {
                  setPreviewDisplay(updated.finalText);
                  setStatusNote(t('v2.xray.retranscribeDone'));
                  setExpanded(true);
                })
                .catch(err => {
                  setStatusNote(err instanceof Error ? err.message : String(err));
                })
                .finally(() => setQuickRetrying(false));
            }}
            style={{
              padding: '4px 10px',
              borderRadius: 7,
              border: '0.5px solid var(--ol-warn)',
              background: 'var(--ol-warn-soft)',
              color: 'var(--ol-warn)',
              fontFamily: 'inherit',
              fontSize: 11,
              fontWeight: 600,
              cursor: quickRetrying ? 'not-allowed' : 'pointer',
              flexShrink: 0,
            }}
          >
            {quickRetrying ? t('v2.xray.retranscribing') : t('v2.morph.resultCardQuickRetry')}
          </button>
        </div>
      )}

      {expanded && (
        <div style={{ borderTop: '0.5px solid var(--ol-line)', padding: '10px 11px 11px', fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
          <MetaRow label={t('resultCard.preview')} value={previewDisplay || payload.finalTextPreview || t('history.rawEmpty')} />
          {editing && (
            <div style={{ margin: '6px 0 8px', display: 'grid', gap: 6 }}>
              <textarea
                value={editDraft}
                onChange={e => setEditDraft(e.target.value)}
                rows={2}
                style={{
                  width: '100%',
                  resize: 'vertical',
                  border: '0.5px solid var(--ol-line-strong)',
                  borderRadius: 'var(--ol-r-sm)',
                  background: 'var(--ol-surface-2)',
                  padding: '6px 8px',
                  fontFamily: 'inherit',
                  fontSize: 11.5,
                  color: 'var(--ol-ink)',
                  boxSizing: 'border-box',
                }}
              />
              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 6 }}>
                <button
                  type="button"
                  onClick={() => setEditing(false)}
                  style={{
                    padding: '3px 8px',
                    border: '0.5px solid var(--ol-line)',
                    borderRadius: 6,
                    background: 'var(--ol-surface)',
                    color: 'var(--ol-ink-3)',
                    font: 'inherit',
                    cursor: 'pointer',
                  }}
                >
                  {t('styleLearn.cancelEditBtn')}
                </button>
                <button
                  type="button"
                  disabled={savingEdit || !editDraft.trim()}
                  onClick={() => {
                    void (async () => {
                      setSavingEdit(true);
                      try {
                        const res = await updateHistoryFinalText(payload.sessionId, editDraft.trim());
                        setPreviewDisplay(res.session.finalText);
                        setCandidates(res.candidates);
                        setEditing(false);
                        setStatusNote(t('styleLearn.resultCardEditSaved'));
                      } finally {
                        setSavingEdit(false);
                      }
                    })();
                  }}
                  style={{
                    padding: '3px 8px',
                    border: '0.5px solid var(--ol-blue)',
                    borderRadius: 6,
                    background: 'var(--ol-blue-soft)',
                    color: 'var(--ol-blue)',
                    fontWeight: 600,
                    font: 'inherit',
                    cursor: 'pointer',
                  }}
                >
                  {t('styleLearn.saveEditBtn')}
                </button>
              </div>
            </div>
          )}
          {candidates.length > 0 && (
            <div
              style={{
                margin: '6px 0 8px',
                padding: '7px 8px',
                borderRadius: 'var(--ol-r-sm)',
                background: 'var(--ol-blue-soft)',
                border: '0.5px solid var(--ol-line-strong)',
                display: 'grid',
                gap: 5,
              }}
            >
              <div style={{ fontSize: 11, fontWeight: 650, color: 'var(--ol-ink)' }}>
                {t('styleLearn.learnedTitle')}
              </div>
              {candidates.map((cand, idx) => (
                <div key={`${cand.kind}-${idx}`} style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                  <span style={{ color: 'var(--ol-ink-2)', minWidth: 0, overflowWrap: 'anywhere' }}>{cand.summary}</span>
                  <button
                    type="button"
                    onClick={() => {
                      void (async () => {
                        await commitStyleLearningCandidate(cand);
                        setCandidates(prev => prev.filter(item => item !== cand));
                        setStatusNote(t('styleLearn.appliedToast'));
                      })();
                    }}
                    style={{
                      padding: '2px 7px',
                      borderRadius: 6,
                      border: '0.5px solid var(--ol-blue)',
                      background: 'var(--ol-surface)',
                      color: 'var(--ol-blue)',
                      fontSize: 11,
                      fontWeight: 600,
                      cursor: 'pointer',
                      flexShrink: 0,
                    }}
                  >
                    {cand.kind === 'replacement'
                      ? t('styleLearn.applyReplacement')
                      : cand.kind === 'blockedExpression'
                        ? t('styleLearn.applyBlocked')
                        : t('styleLearn.applyHabit')}
                  </button>
                </div>
              ))}
            </div>
          )}
          {statusNote && (
            <div style={{ fontSize: 11, color: 'var(--ol-ok)', marginBottom: 5 }}>{statusNote}</div>
          )}
          <MetaRow label={t('resultCard.stylePack')} value={stylePackName} />
          {stylePackFormatText && <MetaRow label={t('resultCard.stylePackFormat')} value={stylePackFormatText} />}
          <MetaRow label={t('resultCard.app')} value={payload.appName || payload.appBundleId || t('history.unknownApp')} />
          <MetaRow label={t('resultCard.latency')} value={totalMs == null ? t('resultCard.latencyUnknown') : formatMs(totalMs)} />
          {latencyBreakdown && <MetaRow label={t('resultCard.latencyBreakdown')} value={latencyBreakdown} />}
          <MetaRow label={t('resultCard.status')} value={t(statusInfo.hintKey)} />
          <MetaRow label={t('resultCard.sources')} value={contextChips(payload.contextUsage, t).join(' · ') || t('resultCard.noSources')} />
          {sceneRecognitionText && <MetaRow label={t('resultCard.sceneRecognition')} value={sceneRecognitionText} />}
          {evidence && <MetaRow label={t('resultCard.evidence')} value={evidence} />}
          {payload.sessionId && (
            <XRayTruthLockPanel
              compact
              sessionId={payload.sessionId}
              rawText=""
              finalText={previewDisplay || payload.finalTextPreview || ''}
              onRetranscribed={updated => {
                setPreviewDisplay(updated.finalText);
              }}
            />
          )}
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginTop: 8, gap: 6 }}>
            {payload.sessionId && !editing ? (
              <button
                type="button"
                onClick={() => {
                  setEditDraft(previewDisplay || payload.finalTextPreview || '');
                  setEditing(true);
                }}
                style={{
                  padding: '4px 7px',
                  border: '0.5px solid var(--ol-line)',
                  borderRadius: 7,
                  background: 'var(--ol-surface-2)',
                  color: 'var(--ol-ink-2)',
                  font: 'inherit',
                  cursor: 'pointer',
                }}
              >
                {t('styleLearn.editBtn')}
              </button>
            ) : (
              <span />
            )}
            <button
              type="button"
              onClick={onDismiss}
              style={{
                padding: '4px 7px',
                border: '0.5px solid var(--ol-line)',
                borderRadius: 7,
                background: 'var(--ol-surface)',
                color: 'var(--ol-ink-3)',
                font: 'inherit',
                cursor: 'default',
              }}
            >
              {t('common.close')}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function statusTone(tone: ReturnType<typeof getResultCardStatusInfo>['tone']): { background: string; color: string } {
  // 红色浅底无对应 token(无 err-soft),保留原 rgba;pending 的靛蓝为独立状态色,同样保留。
  if (tone === 'failed') return { background: 'rgba(220,38,38,0.10)', color: 'var(--ol-err)' };
  if (tone === 'fallback') return { background: 'var(--ol-warn-soft)', color: 'var(--ol-warn)' };
  if (tone === 'pending') return { background: 'var(--ol-surface-2)', color: 'var(--ol-ink-2)' };
  return { background: 'var(--ol-blue-soft)', color: 'var(--ol-blue)' };
}

function MetaRow({ label, value }: { label: string; value: string }) {
  return (
    <div style={{ display: 'grid', gridTemplateColumns: '72px minmax(0, 1fr)', gap: 8, marginBottom: 4 }}>
      <span style={{ color: 'var(--ol-ink-4)' }}>{label}</span>
      <span style={{ color: 'var(--ol-ink-2)', overflowWrap: 'anywhere' }}>{value}</span>
    </div>
  );
}

function stylePackFormatValidationText(
  validation: StylePackFormatValidationResult | null | undefined,
  t: ReturnType<typeof useTranslation>['t'],
): string {
  if (!validation) return '';
  if (validation.passed && validation.repairApplied) {
    return t('resultCard.stylePackFormatRepaired', {
      headings: (validation.repairedHeadings ?? []).join(' · '),
    });
  }
  if (validation.passed) {
    return t('resultCard.stylePackFormatPassed', {
      count: validation.requiredHeadings.length,
    });
  }
  return t('resultCard.stylePackFormatMissing', {
    headings: validation.missingHeadings.join(' · '),
  });
}

function contextChips(context: ContextUsageSnapshot | null | undefined, t: ReturnType<typeof useTranslation>['t']): string[] {
  if (!context) return [];
  return [
    context.usedPersonalTerms ? t('resultCard.sourcePersonalTerms') : '',
    context.usedStyleMemory ? t('styleLearn.sourceStyleMemory') : '',
    context.usedSceneRecognition ? t('resultCard.sourceSceneRecognition') : '',
    context.usedStylePack ? t('resultCard.sourceStylePack') : '',
    context.usedAppContext ? t('resultCard.sourceApp') : '',
    context.usedHistoryContext ? t('resultCard.sourceHistory') : '',
    context.usedSelection ? t('resultCard.sourceSelection') : '',
    context.usedClipboard ? t('resultCard.sourceClipboard') : '',
  ].filter(Boolean);
}

function sceneRecognitionMetaText(
  payload: DictationResultCardPayload,
  t: ReturnType<typeof useTranslation>['t'],
): string {
  const route = payload.sceneRecognitionRoute;
  if (!route) return '';
  const summary = route.applied
    ? t('resultCard.sceneRecognitionApplied', {
        style: route.selectedStylePackName,
        confidence: route.confidence,
      })
    : t('resultCard.sceneRecognitionSuggested', {
        style: route.selectedStylePackName,
        confidence: route.confidence,
      });
  const reason = route.reasons?.length ? route.reasons.join(' · ') : '';
  return reason ? `${summary} · ${reason}` : summary;
}

function contextEvidenceText(evidence: ContextEvidenceSnapshot | null | undefined, t: ReturnType<typeof useTranslation>['t']): string {
  if (!evidence) return '';
  return [
    evidence.historyTurnCount > 0 ? t('resultCard.evidenceHistory', { count: evidence.historyTurnCount, minutes: evidence.historyWindowMinutes }) : '',
    evidence.matchedTermCount > 0 ? t('resultCard.evidenceTerms', { count: evidence.matchedTermCount }) : '',
    evidence.appliedCorrectionCount > 0 ? t('resultCard.evidenceCorrections', { count: evidence.appliedCorrectionCount }) : '',
    (evidence.appliedStyleMemoryCount ?? 0) > 0
      ? t('styleLearn.evidenceStyleMemory', { count: evidence.appliedStyleMemoryCount })
      : '',
  ].filter(Boolean).join(' · ');
}

function latencyBreakdownText(latency: DictationLatency | null | undefined, t: ReturnType<typeof useTranslation>['t']): string {
  if (!latency) return '';
  const parts: string[] = [];
  const addMs = (key: string, value: number | null | undefined) => {
    if (typeof value === 'number' && Number.isFinite(value)) {
      parts.push(t(key, { value: formatMs(value) }));
    }
  };
  addMs('resultCard.latencyPreview', latency.firstVisiblePreviewMs);
  addMs('resultCard.latencyAsr', latency.asrFinalMs);
  addMs('resultCard.latencyScene', latency.sceneRouteMs);
  addMs('resultCard.latencyLlmFirst', latency.llmFirstTokenMs);
  addMs('resultCard.latencyLlmDone', latency.llmDoneMs);
  if (latency.streamGuardReason) {
    parts.push(t('resultCard.streamGuard', { reason: latency.streamGuardReason }));
  }
  if (latency.correctionOutcome) {
    parts.push(t('resultCard.correctionOutcome', { outcome: latency.correctionOutcome }));
  }
  return parts.join(' · ');
}

function formatMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}
