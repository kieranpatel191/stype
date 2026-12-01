// History.tsx — 接 Tauri 后端 list_history / delete_history_entry / clear_history。
// 真实数据来自 ~/Library/Application Support/OpenLess/history.json。

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../components/Icon';
import { Waveform } from '../components/ui/Waveform';
import { detectOS } from '../components/WindowChrome';
import { XRayTruthLockPanel } from '../features/v2/XRayTruthLockPanel';
import { filterHistorySessions } from '../lib/historyFilters';
import { formatComboLabel } from '../lib/hotkey';
import {
  addCorrectionRule,
  clearHistory,
  deleteHistoryEntries,
  deleteHistoryEntry,
  exportHistoryEntries,
  getStyleMemory,
  insertHistoryEntry,
  insertText,
  isTauri,
  listHistory,
  listSnippets,
  pasteLastResult,
  repolishWithStylePack,
  saveStyleMemory,
  searchHistoryEntries,
  updateHistoryFinalText,
} from '../lib/ipc';
import { commitStyleLearningCandidate } from '../lib/styleLearningActions';
import {
  buildReusableInputRecommendations,
  dismissRecommendation,
  filterRecommendations,
  ignoreRecommendationKind,
  loadRecommendationPrefs,
  saveRecommendationPrefs,
  type RecommendationPrefs,
} from '../lib/recommendations';
import type {
  DictationSession,
  InsertStatus,
  PersonalTermCorrection,
  PolishMode,
  RecommendationCandidate,
  Snippet,
  SnippetDraft,
  StyleEditLearningCandidate,
  StylePackFormatValidationResult,
} from '../lib/types';
import { buildVocabPrefillFromHistory, type VocabPrefillDraft } from '../lib/vocabPrefill';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Btn, Card, PageHeader, Pill } from './_atoms';

function useFilters(): Array<{ id: 'all' | PolishMode; label: string }> {
  const { t } = useTranslation();
  return [
    { id: 'all', label: t('history.filterAll') },
    { id: 'raw', label: t('style.modes.raw.name') },
    { id: 'light', label: t('style.modes.light.name') },
    { id: 'structured', label: t('style.modes.structured.name') },
    { id: 'formal', label: t('style.modes.formal.name') },
  ];
}

function useModeLabel(): Record<PolishMode, string> {
  const { t } = useTranslation();
  return {
    raw: t('style.modes.raw.name'),
    light: t('style.modes.light.name'),
    structured: t('style.modes.structured.name'),
    formal: t('style.modes.formal.name'),
  };
}

function stylePackLabel(item: DictationSession, modeLabel: Record<PolishMode, string>): string {
  const name = item.stylePack?.name?.trim();
  return name || modeLabel[item.mode] || item.mode;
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

interface HistoryProps {
  onLearnFromHistory?: (draft: VocabPrefillDraft) => void;
  onCreateSnippetDraft?: (draft: SnippetDraft) => void;
  onOpenTranslation?: () => void;
  onOpenStyleMemory?: () => void;
}

type HistoryExportVariant = 'raw' | 'agent' | 'both';
type HistoryNotice = { tone: 'ok' | 'error'; text: string } | null;
interface BrowserExportLabels {
  raw: string;
  agent: string;
  empty: string;
}

export function History({
  onLearnFromHistory,
  onCreateSnippetDraft,
  onOpenTranslation,
  onOpenStyleMemory,
}: HistoryProps = {}) {
  const { t } = useTranslation();
  const os = detectOS();
  const FILTERS = useFilters();
  const MODE_LABEL = useModeLabel();
  const [filter, setFilter] = useState<'all' | PolishMode>('all');
  const [query, setQuery] = useState('');
  const [ftsMatches, setFtsMatches] = useState<DictationSession[] | null>(null);
  const [ftsElapsedMs, setFtsElapsedMs] = useState<string | null>(null);
  const [changedOnly, setChangedOnly] = useState(false);
  const [items, setItems] = useState<DictationSession[]>([]);
  const [snippetItems, setSnippetItems] = useState<Snippet[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [notice, setNotice] = useState<HistoryNotice>(null);
  const [selectionMode, setSelectionMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [exportVariant, setExportVariant] = useState<HistoryExportVariant>('agent');
  const [busyAction, setBusyAction] = useState<'copy' | 'delete' | 'batchDelete' | 'export' | 'reinsert' | 'repolishCurrent' | 'repolishOriginal' | 'repolishCurrentInsert' | 'repolishOriginalInsert' | 'restoreRaw' | 'saveEdit' | null>(null);
  const [editingOutput, setEditingOutput] = useState(false);
  const [editDraft, setEditDraft] = useState('');
  const [editCandidates, setEditCandidates] = useState<StyleEditLearningCandidate[]>([]);
  const [busyRecommendationId, setBusyRecommendationId] = useState<string | null>(null);
  const [recommendationPrefs, setRecommendationPrefs] = useState<RecommendationPrefs>(() => loadRecommendationPrefs());
  const noticeTimerRef = useRef<number | null>(null);
  const { prefs } = useHotkeySettings();

  const showNotice = useCallback((next: NonNullable<HistoryNotice>) => {
    setNotice(next);
    if (noticeTimerRef.current != null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    noticeTimerRef.current = window.setTimeout(() => {
      setNotice(null);
      noticeTimerRef.current = null;
    }, 1800);
  }, []);

  const refresh = useCallback(async () => {
    setLoading(true);
    setLoadError(null);
    try {
      const [data, snippets] = await Promise.all([listHistory(), listSnippets()]);
      setItems(data);
      setSnippetItems(snippets);
      setActionError(null);
      setSelectedId(prev => (prev && data.some(s => s.id === prev) ? prev : data[0]?.id ?? null));
    } catch (error) {
      console.error('[history] failed to load history', error);
      setLoadError(errorMessage(error));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => () => {
    if (noticeTimerRef.current != null) {
      window.clearTimeout(noticeTimerRef.current);
    }
  }, []);

  useEffect(() => {
    const clean = query.trim();
    if (!clean) {
      setFtsMatches(null);
      setFtsElapsedMs(null);
      return undefined;
    }
    let cancelled = false;
    const t0 = performance.now();
    void searchHistoryEntries(clean, 100)
      .then(rows => {
        if (cancelled) return;
        const ms = Math.max(0.1, performance.now() - t0).toFixed(1);
        setFtsMatches(rows);
        setFtsElapsedMs(ms);
      })
      .catch(() => {
        if (!cancelled) {
          setFtsMatches(null);
          setFtsElapsedMs(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [query, items.length]);

  const filtered = useMemo(
    () =>
      ftsMatches && query.trim()
        ? filterHistorySessions(ftsMatches, { mode: filter, query: '', changedOnly })
        : filterHistorySessions(items, { mode: filter, query, changedOnly }),
    [items, ftsMatches, filter, query, changedOnly],
  );
  const item = useMemo(
    () => filtered.find(s => s.id === selectedId) || filtered[0],
    [filtered, selectedId],
  );
  const selectedItems = useMemo(
    () => filtered.filter(s => selectedIds.has(s.id)),
    [filtered, selectedIds],
  );
  const selectedCount = selectedItems.length;

  useEffect(() => {
    setSelectedIds(prev => {
      const visibleIds = new Set(filtered.map(s => s.id));
      const next = new Set(Array.from(prev).filter(id => visibleIds.has(id)));
      return next.size === prev.size ? prev : next;
    });
  }, [filtered]);

  useEffect(() => {
    setSelectedId(current => current && filtered.some(s => s.id === current)
      ? current
      : filtered[0]?.id ?? null);
  }, [filtered]);

  useEffect(() => {
    setEditingOutput(false);
    setEditCandidates([]);
  }, [item?.id]);

  const onStartEditOutput = () => {
    if (!item) return;
    setEditDraft(item.finalText);
    setEditingOutput(true);
  };

  const onSaveEditOutput = async () => {
    if (!item || !editDraft.trim()) return;
    setBusyAction('saveEdit');
    try {
      const result = await updateHistoryFinalText(item.id, editDraft);
      setItems(prev => prev.map(s => (s.id === result.session.id ? result.session : s)));
      setEditingOutput(false);
      setEditCandidates(result.candidates);
      showNotice({ tone: 'ok', text: t('styleLearn.editSavedToast') });
    } catch (error) {
      showNotice({ tone: 'error', text: errorMessage(error) });
    } finally {
      setBusyAction(null);
    }
  };

  const onApplyEditCandidate = async (candidate: StyleEditLearningCandidate) => {
    try {
      await commitStyleLearningCandidate(candidate);
      setEditCandidates(prev => prev.filter(c => c !== candidate));
      showNotice({ tone: 'ok', text: t('styleLearn.appliedToast') });
    } catch (error) {
      showNotice({ tone: 'error', text: errorMessage(error) });
    }
  };
  const personalCorrections = item?.personalTermCorrections ?? [];
  const personalCorrectionCount = Math.max(
    item?.personalTermCorrectionCount ?? 0,
    personalCorrections.length,
  );
  const visiblePersonalCorrections = personalCorrections.slice(0, 4);
  const hiddenPersonalCorrectionCount = Math.max(
    0,
    personalCorrections.length - visiblePersonalCorrections.length,
  );
  const sceneRecognitionRoute = item?.sceneRecognitionRoute ?? null;
  const stylePackFormatValidation = item?.stylePackFormatValidation ?? null;
  const stylePackFormatValidationSummary = stylePackFormatValidationText(stylePackFormatValidation, t);
  const learningDraft = useMemo(
    () => item && personalCorrectionCount === 0
      ? buildVocabPrefillFromHistory(item)
      : null,
    [item, personalCorrectionCount],
  );
  const recommendations = useMemo(
    () => filterRecommendations(
      buildReusableInputRecommendations({ history: items, snippets: snippetItems, prefs }),
      recommendationPrefs,
    ).slice(0, 3),
    [items, prefs, recommendationPrefs, snippetItems],
  );

  const onClear = async () => {
    if (items.length === 0) return;
    if (!confirm(t('history.confirmClear', { count: items.length }))) return;
    setActionError(null);
    try {
      await clearHistory();
      setItems([]);
      setSelectedId(null);
      setSelectedIds(new Set());
      setSelectionMode(false);
      showNotice({ tone: 'ok', text: t('history.clearSuccess', { count: items.length }) });
    } catch (error) {
      console.error('[history] failed to clear history', error);
      setActionError(t('history.clearFailed', { err: errorMessage(error) }));
      showNotice({ tone: 'error', text: t('history.clearFailed', { err: errorMessage(error) }) });
    }
  };

  const onDelete = async () => {
    if (!item) return;
    const deletedId = item.id;
    setActionError(null);
    setBusyAction('delete');
    try {
      await deleteHistoryEntry(deletedId);
      setItems(prev => prev.filter(s => s.id !== deletedId));
      setSelectedId(current => (current === deletedId ? null : current));
      setSelectedIds(prev => {
        const next = new Set(prev);
        next.delete(deletedId);
        return next;
      });
      showNotice({ tone: 'ok', text: t('history.deleteSuccess') });
    } catch (error) {
      console.error('[history] failed to delete history entry', error);
      setActionError(t('history.deleteFailed', { err: errorMessage(error) }));
      showNotice({ tone: 'error', text: t('history.deleteFailed', { err: errorMessage(error) }) });
    } finally {
      setBusyAction(null);
    }
  };

  const onCopy = async () => {
    if (!item) return;
    setBusyAction('copy');
    try {
      await navigator.clipboard?.writeText(item.finalText);
      showNotice({ tone: 'ok', text: t('history.copySuccess') });
    } catch (error) {
      showNotice({ tone: 'error', text: t('history.copyFailed', { err: errorMessage(error) }) });
    } finally {
      window.setTimeout(() => setBusyAction(current => current === 'copy' ? null : current), 900);
    }
  };

  const insertStatusNotice = useCallback((status: InsertStatus) => {
    switch (status) {
      case 'inserted':
        return t('history.reinsertInserted');
      case 'pasteSent':
        return t('history.reinsertPasteSent');
      case 'copiedFallback':
        return t('history.reinsertCopiedFallback', { shortcut: os === 'mac' ? '⌘V' : 'Ctrl+V' });
      case 'failed':
      default:
        return t('history.reinsertFailed');
    }
  }, [os, t]);

  const onReinsert = async () => {
    if (!item) return;
    setBusyAction('reinsert');
    setActionError(null);
    try {
      const status = await insertHistoryEntry(item.id);
      showNotice({ tone: status === 'failed' ? 'error' : 'ok', text: insertStatusNotice(status) });
    } catch (error) {
      const message = errorMessage(error);
      setActionError(t('history.reinsertFailedWithError', { err: message }));
      showNotice({ tone: 'error', text: t('history.reinsertFailedWithError', { err: message }) });
    } finally {
      setBusyAction(null);
    }
  };

  const copyTextToClipboard = async (text: string) => {
    if (!navigator.clipboard) throw new Error('clipboard unavailable');
    await navigator.clipboard.writeText(text);
  };

  const onRestoreRaw = async () => {
    if (!item) return;
    setBusyAction('restoreRaw');
    setActionError(null);
    try {
      await copyTextToClipboard(item.rawTranscript || '');
      showNotice({ tone: 'ok', text: t('history.restoreRawCopied') });
    } catch (error) {
      setActionError(t('history.copyFailed', { err: errorMessage(error) }));
    } finally {
      setBusyAction(null);
    }
  };

  const onRepolish = async (
    strategy: 'currentStylePack' | 'originalStylePack',
    target: 'copy' | 'insert' = 'copy',
  ) => {
    if (!item) return;
    if (strategy === 'originalStylePack' && !item.stylePack?.id) {
      setActionError(t('history.originalStyleMissing'));
      return;
    }
    const action = strategy === 'currentStylePack'
      ? target === 'insert' ? 'repolishCurrentInsert' : 'repolishCurrent'
      : target === 'insert' ? 'repolishOriginalInsert' : 'repolishOriginal';
    setBusyAction(action);
    setActionError(null);
    try {
      const text = await repolishWithStylePack(
        item.rawTranscript,
        item.mode,
        item.stylePack?.id ?? null,
        strategy,
      );
      if (target === 'insert') {
        const status = await insertText(text);
        showNotice({ tone: status === 'failed' ? 'error' : 'ok', text: insertStatusNotice(status) });
      } else {
        await copyTextToClipboard(text);
        showNotice({ tone: 'ok', text: t(strategy === 'currentStylePack' ? 'history.repolishCurrentCopied' : 'history.repolishOriginalCopied') });
      }
    } catch (error) {
      const message = errorMessage(error);
      setActionError(message.includes('stylePackUnavailable')
        ? t('history.originalStyleUnavailable')
        : target === 'insert'
          ? t('history.reinsertFailedWithError', { err: message })
          : t('history.copyFailed', { err: message }));
    } finally {
      setBusyAction(null);
    }
  };

  const toggleSelectionMode = () => {
    setSelectionMode(current => {
      if (current) {
        setSelectedIds(new Set());
      }
      return !current;
    });
  };

  const toggleSelected = (id: string) => {
    setSelectedIds(prev => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const selectAllFiltered = () => {
    setSelectedIds(new Set(filtered.map(s => s.id)));
  };

  const clearSelected = () => {
    setSelectedIds(new Set());
  };

  const onBatchDelete = async () => {
    if (selectedCount === 0) return;
    if (!confirm(t('history.confirmDeleteSelected', { count: selectedCount }))) return;
    const ids = selectedItems.map(s => s.id);
    setActionError(null);
    setBusyAction('batchDelete');
    try {
      const removed = await deleteHistoryEntries(ids);
      setItems(prev => prev.filter(s => !ids.includes(s.id)));
      setSelectedIds(new Set());
      setSelectedId(current => current && ids.includes(current) ? null : current);
      showNotice({ tone: 'ok', text: t('history.deleteSelectedSuccess', { count: removed }) });
    } catch (error) {
      console.error('[history] failed to delete selected history entries', error);
      const message = t('history.deleteFailed', { err: errorMessage(error) });
      setActionError(message);
      showNotice({ tone: 'error', text: message });
    } finally {
      setBusyAction(null);
    }
  };

  const onBatchExport = async () => {
    if (selectedCount === 0) return;
    setActionError(null);
    setBusyAction('export');
    try {
      if (isTauri) {
        const { save } = await import('@tauri-apps/plugin-dialog');
        const targetPath = await save({
          defaultPath: defaultHistoryExportFileName(exportVariant),
          filters: [{ name: 'Markdown', extensions: ['md'] }],
        });
        if (!targetPath) return;
        const exported = await exportHistoryEntries(
          selectedItems.map(s => s.id),
          exportVariant,
          targetPath,
        );
        showNotice({ tone: 'ok', text: t('history.exportSuccess', { count: exported }) });
      } else {
        downloadHistoryExport(selectedItems, exportVariant, {
          raw: t('history.rawLabel'),
          agent: t('history.exportVariant.agent'),
          empty: t('history.rawEmpty'),
        });
        showNotice({ tone: 'ok', text: t('history.exportSuccess', { count: selectedCount }) });
      }
    } catch (error) {
      console.error('[history] failed to export selected history entries', error);
      const message = t('history.exportFailed', { err: errorMessage(error) });
      setActionError(message);
      showNotice({ tone: 'error', text: message });
    } finally {
      setBusyAction(null);
    }
  };

  const onLearnCommonPhrase = () => {
    if (!learningDraft || !onLearnFromHistory) return;
    onLearnFromHistory(learningDraft);
  };

  const persistRecommendationPrefs = (next: RecommendationPrefs) => {
    setRecommendationPrefs(next);
    saveRecommendationPrefs(next);
  };

  const onDismissRecommendation = (candidate: RecommendationCandidate) => {
    persistRecommendationPrefs(dismissRecommendation(recommendationPrefs, candidate.id));
  };

  const onIgnoreRecommendationKind = (candidate: RecommendationCandidate) => {
    persistRecommendationPrefs(ignoreRecommendationKind(recommendationPrefs, candidate.kind));
  };

  const onAcceptRecommendation = async (candidate: RecommendationCandidate) => {
    setBusyRecommendationId(candidate.id);
    try {
      if (candidate.kind === 'reuseLastResult') {
        const status = await pasteLastResult();
        showNotice({ tone: status === 'failed' ? 'error' : 'ok', text: insertStatusNotice(status) });
      } else if (candidate.kind === 'createSnippet' && candidate.draftSnippet && onCreateSnippetDraft) {
        onCreateSnippetDraft(candidate.draftSnippet);
        showNotice({ tone: 'ok', text: t('recommendations.createSnippetOpened') });
      } else if (candidate.kind === 'translationTarget' && onOpenTranslation) {
        onOpenTranslation();
        showNotice({ tone: 'ok', text: t('recommendations.translationOpened') });
      } else if (candidate.kind === 'styleMemory' && onOpenStyleMemory) {
        onOpenStyleMemory();
        showNotice({ tone: 'ok', text: t('recommendations.styleMemoryOpened') });
      } else {
        showNotice({ tone: 'ok', text: t('recommendations.futureAction') });
      }
      persistRecommendationPrefs(dismissRecommendation(recommendationPrefs, candidate.id));
    } catch (error) {
      showNotice({ tone: 'error', text: t('recommendations.acceptFailed', { err: errorMessage(error) }) });
    } finally {
      setBusyRecommendationId(null);
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%', minHeight: 0 }}>
      <PageHeader
        kicker={t('history.kicker')}
        title={t('history.title')}
        desc={t('history.desc')}
        right={
          <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <Btn
              icon={selectionMode ? 'x' : 'check'}
              variant={selectionMode ? 'soft' : 'ghost'}
              size="sm"
              onClick={toggleSelectionMode}
            >
              {selectionMode ? t('history.doneSelecting') : t('history.selectMode')}
            </Btn>
            <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void refresh()}>{t('common.refresh')}</Btn>
            <Btn icon="trash" variant="ghost" size="sm" onClick={onClear}>{t('common.clear')}</Btn>
          </div>
        }
      />
      {recommendations.length > 0 && (
        <RecommendationStrip
          candidates={recommendations}
          busyId={busyRecommendationId}
          onAccept={candidate => { void onAcceptRecommendation(candidate); }}
          onEdit={candidate => { void onAcceptRecommendation(candidate); }}
          onDismiss={onDismissRecommendation}
          onIgnoreKind={onIgnoreRecommendationKind}
        />
      )}
      <div style={{ display: 'grid', gridTemplateColumns: '300px 1fr', gap: 14, flex: 1, minHeight: 0 }}>
        <Card padding={0} style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
          <div style={{ padding: '12px 14px', borderBottom: '0.5px solid var(--ol-line)' }}>
            <div style={{
              display: 'flex', alignItems: 'center', gap: 6,
              padding: '6px 10px', fontSize: 12,
              border: '0.5px solid var(--ol-line-strong)', borderRadius: 'var(--ol-r-md)',
              background: 'var(--ol-surface-2)', color: 'var(--ol-ink-3)',
            }}>
              <Icon name="search" size={12} />
              <input
                value={query}
                onChange={event => setQuery(event.target.value)}
                placeholder={t('history.searchPlaceholder')}
                style={{
                  flex: 1,
                  minWidth: 0,
                  border: 0,
                  outline: 'none',
                  background: 'transparent',
                  color: 'var(--ol-ink-2)',
                  fontFamily: 'inherit',
                  fontSize: 12,
                }}
              />
              {query && (
                <button
                  type="button"
                  aria-label={t('history.clearSearch')}
                  onClick={() => setQuery('')}
                  style={{
                    border: 0,
                    background: 'transparent',
                    color: 'var(--ol-ink-4)',
                    display: 'inline-flex',
                    alignItems: 'center',
                    padding: 2,
                    cursor: 'pointer',
                  }}
                >
                  <Icon name="x" size={12} />
                </button>
              )}
            </div>
            <div style={{ marginTop: 7, display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, fontSize: 11, color: 'var(--ol-ink-4)' }}>
              <span>{t('history.summary', { total: items.length, shown: filtered.length })}</span>
              {ftsElapsedMs && (
                <span
                  style={{
                    padding: '1px 7px',
                    borderRadius: 999,
                    background: 'var(--ol-blue-soft)',
                    color: 'var(--ol-accent-text)',
                    fontFamily: 'var(--ol-font-mono)',
                    fontSize: 10,
                    fontWeight: 600,
                    fontVariantNumeric: 'tabular-nums',
                  }}
                >
                  {t('v2.omniHub.ftsBadge', { ms: ftsElapsedMs })}
                </span>
              )}
            </div>
            <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap', marginTop: 10 }}>
              {FILTERS.map(f => (
                <button
                  key={f.id}
                  onClick={() => setFilter(f.id)}
                  style={{
                    padding: '3px 9px', fontSize: 11, borderRadius: 999,
                    border: '0.5px solid ' + (filter === f.id ? 'var(--ol-ink)' : 'var(--ol-line-strong)'),
                    background: filter === f.id ? 'var(--ol-ink)' : 'transparent',
                    color: filter === f.id ? 'var(--ol-white)' : 'var(--ol-ink-3)',
                    cursor: 'default', fontFamily: 'inherit', fontWeight: 500,
                    transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
                  }}
                >{f.label}</button>
              ))}
              <button
                type="button"
                onClick={() => setChangedOnly(v => !v)}
                style={{
                  padding: '3px 9px', fontSize: 11, borderRadius: 999,
                  border: '0.5px solid ' + (changedOnly ? 'var(--ol-blue)' : 'var(--ol-line-strong)'),
                  background: changedOnly ? 'var(--ol-blue-soft)' : 'transparent',
                  color: changedOnly ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)',
                  cursor: 'default', fontFamily: 'inherit', fontWeight: 500,
                  transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
                }}
              >
                {t('history.changedOnly')}
              </button>
            </div>
            {selectionMode && (
              <div style={{ marginTop: 10, padding: 10, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line)' }}>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, marginBottom: 9 }}>
                  <span style={{ fontSize: 11.5, color: 'var(--ol-ink-3)' }}>
                    {t('history.selectedCount', { count: selectedCount })}
                  </span>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <button type="button" onClick={selectAllFiltered} style={textButtonStyle}>
                      {t('history.selectAllShown')}
                    </button>
                    <button type="button" onClick={clearSelected} style={textButtonStyle}>
                      {t('history.clearSelection')}
                    </button>
                  </div>
                </div>
                <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 4, marginBottom: 8 }}>
                  {(['raw', 'agent', 'both'] as HistoryExportVariant[]).map(variant => (
                    <button
                      key={variant}
                      type="button"
                      onClick={() => setExportVariant(variant)}
                      style={{
                        padding: '5px 6px',
                        borderRadius: 'var(--ol-r-md)',
                        border: '0.5px solid ' + (exportVariant === variant ? 'var(--ol-blue)' : 'var(--ol-line-strong)'),
                        background: exportVariant === variant ? 'var(--ol-blue-soft)' : 'transparent',
                        color: exportVariant === variant ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)',
                        fontFamily: 'inherit',
                        fontSize: 11,
                        fontWeight: 600,
                        cursor: 'pointer',
                      }}
                    >
                      {t(`history.exportVariant.${variant}`)}
                    </button>
                  ))}
                </div>
                <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
                  <Btn icon="archive" size="sm" variant="ghost" onClick={onBatchExport} disabled={selectedCount === 0 || busyAction === 'export'}>
                    {busyAction === 'export' ? t('history.exporting') : t('history.exportSelected')}
                  </Btn>
                  <Btn icon="trash" size="sm" variant="ghost" onClick={onBatchDelete} disabled={selectedCount === 0 || busyAction === 'batchDelete'}>
                    {busyAction === 'batchDelete' ? t('history.deleting') : t('history.deleteSelected')}
                  </Btn>
                </div>
              </div>
            )}
          </div>
          <div className="ol-thinscroll" style={{ flex: 1, overflow: 'auto', padding: 6 }}>
            {notice && (
              <div style={{
                margin: 8,
                padding: '8px 10px',
                borderRadius: 'var(--ol-r-md)',
                background: notice.tone === 'ok' ? 'var(--ol-ok-soft)' : 'rgba(239,68,68,0.08)',
                color: notice.tone === 'ok' ? 'var(--ol-ok)' : 'var(--ol-err)',
                fontSize: 12,
                lineHeight: 1.45,
              }}>
                {notice.text}
              </div>
            )}
            {actionError && (
              <div style={{ margin: 8, padding: '9px 10px', borderRadius: 'var(--ol-r-md)', background: 'rgba(239,68,68,0.08)', color: 'var(--ol-err)', fontSize: 12, lineHeight: 1.45 }}>
                {actionError}
              </div>
            )}
            {loading && <div style={{ padding: 16, fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>}
            {!loading && loadError && (
              <div style={{ padding: 16, fontSize: 12, color: 'var(--ol-ink-4)', display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: 10 }}>
                <span>{t('history.loadFailed', { err: loadError })}</span>
                <Btn size="sm" variant="ghost" onClick={() => void refresh()}>{t('history.retry')}</Btn>
              </div>
            )}
            {!loading && !loadError && filtered.length === 0 && (
              <div style={{ padding: 16, fontSize: 12, color: 'var(--ol-ink-4)' }}>
                {items.length === 0
                  ? t('history.empty', { trigger: prefs ? formatComboLabel(prefs.dictationHotkey) : '' })
                  : t('history.noMatches')}
              </div>
            )}
            {!loadError && filtered.map(s => {
              const checked = selectedIds.has(s.id);
              return (
                <button
                  key={s.id}
                  onClick={() => {
                    setSelectedId(s.id);
                    if (selectionMode) toggleSelected(s.id);
                  }}
                  style={{
                    width: '100%', padding: '10px 12px', textAlign: 'left',
                    display: 'flex', gap: 8,
                    border: 0, borderRadius: 'var(--ol-r-md)',
                    background: checked
                      ? 'var(--ol-blue-soft)'
                      : selectedId === s.id
                        ? 'var(--ol-surface-2)'
                        : 'transparent',
                    boxShadow: selectedId === s.id ? 'inset 2px 0 0 var(--ol-blue)' : 'none',
                    cursor: 'default', fontFamily: 'inherit', marginBottom: 1,
                    transition: 'background 0.16s var(--ol-motion-quick), box-shadow 0.18s var(--ol-motion-soft), transform 0.12s var(--ol-motion-quick)',
                  }}
                >
                  {selectionMode && (
                    <span
                      aria-hidden="true"
                      style={{
                        flexShrink: 0,
                        width: 16,
                        height: 16,
                        marginTop: 1,
                        borderRadius: 5,
                        border: '0.5px solid ' + (checked ? 'var(--ol-blue)' : 'var(--ol-line-strong)'),
                        background: checked ? 'var(--ol-blue)' : 'var(--ol-surface)',
                        color: 'var(--ol-white)',
                        display: 'inline-flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                      }}
                    >
                      {checked && <Icon name="check" size={11} />}
                    </span>
                  )}
                  {/* 装饰声纹前缀:与 Overview 最近听写一致的声纹语言(固定序列,不表达真实音频) */}
                  <Waveform bars={10} height={12} style={{ marginTop: 3 }} />
                  <span style={{ minWidth: 0, flex: 1, display: 'flex', flexDirection: 'column', gap: 4 }}>
                    <span style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
                      <span style={{ fontSize: 11, fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-ink-3)' }}>
                        {formatTime(s.createdAt)}
                      </span>
                      <span style={{ fontSize: 10, color: 'var(--ol-ink-4)', fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums' }}>
                        {formatDuration(s.durationMs, t)}
                      </span>
                    </span>
                    <span style={{ fontSize: 12, color: 'var(--ol-ink-2)', lineHeight: 1.45, display: '-webkit-box', WebkitLineClamp: 2, WebkitBoxOrient: 'vertical', overflow: 'hidden' }}>
                      {s.finalText.split('\n')[0]}
                    </span>
                    <span><Pill size="sm" tone={s.mode === 'raw' ? 'outline' : 'default'}>{stylePackLabel(s, MODE_LABEL)}</Pill></span>
                  </span>
                </button>
              );
            })}
          </div>
        </Card>

        <Card padding={20} className="ol-thinscroll" style={{ overflow: 'auto' }}>
          {item ? (
            <>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 14 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                  <span style={{ fontSize: 13, fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-ink-3)' }}>{formatTime(item.createdAt)}</span>
                  <Pill size="sm" tone="default">{stylePackLabel(item, MODE_LABEL)}</Pill>
                  <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{formatDuration(item.durationMs, t)}</span>
                </div>
                <div style={{ display: 'flex', gap: 6 }}>
                  <Btn icon="copy" variant="ghost" size="sm" onClick={() => void onCopy()} disabled={busyAction === 'copy'}>
                    {busyAction === 'copy' ? t('common.copied') : t('common.copy')}
                  </Btn>
                  <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void onReinsert()} disabled={busyAction === 'reinsert'}>
                    {busyAction === 'reinsert' ? t('common.loading') : t('history.reinsert')}
                  </Btn>
                  <Btn icon="trash" variant="ghost" size="sm" onClick={() => void onDelete()} disabled={busyAction === 'delete'}>
                    {busyAction === 'delete' ? t('history.deleting') : t('common.delete')}
                  </Btn>
                </div>
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
                <div style={{ padding: 14, border: '0.5px solid var(--ol-line)', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)' }}>
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 10 }}>
                    <Pill size="sm" tone="outline">{t('history.rawLabel')}</Pill>
                    {/* 原文就地复制:底部"还原原文"太难发现,这里给对称入口 */}
                    <Btn icon="copy" variant="ghost" size="sm" onClick={() => void onRestoreRaw()} disabled={!item.rawTranscript || busyAction === 'restoreRaw'}>
                      {busyAction === 'restoreRaw' ? t('common.copied') : t('common.copy')}
                    </Btn>
                  </div>
                  <p style={{ margin: 0, fontSize: 13, lineHeight: 1.7, color: 'var(--ol-ink-2)', whiteSpace: 'pre-wrap' }}>
                    {item.rawTranscript || t('history.rawEmpty')}
                  </p>
                </div>
                <div style={{ padding: 14, border: '0.5px solid var(--ol-blue)', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-blue-soft)' }}>
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, marginBottom: 10 }}>
                    <Pill size="sm" tone="blue">{stylePackLabel(item, MODE_LABEL)}</Pill>
                    {!editingOutput && (
                      <Btn size="sm" variant="ghost" onClick={onStartEditOutput}>
                        {t('styleLearn.editBtn')}
                      </Btn>
                    )}
                  </div>
                  {editingOutput ? (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                      <textarea
                        value={editDraft}
                        onChange={e => setEditDraft(e.target.value)}
                        rows={4}
                        style={{
                          width: '100%',
                          resize: 'vertical',
                          borderRadius: 'var(--ol-r-sm)',
                          border: '0.5px solid var(--ol-blue)',
                          background: 'var(--ol-surface)',
                          color: 'var(--ol-ink)',
                          padding: '8px 10px',
                          fontFamily: 'inherit',
                          fontSize: 13,
                          lineHeight: 1.65,
                        }}
                      />
                      <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
                        <Btn size="sm" variant="ghost" onClick={() => setEditingOutput(false)} disabled={busyAction === 'saveEdit'}>
                          {t('styleLearn.cancelEditBtn')}
                        </Btn>
                        <Btn size="sm" variant="blue" onClick={() => void onSaveEditOutput()} disabled={busyAction === 'saveEdit' || !editDraft.trim()}>
                          {busyAction === 'saveEdit' ? t('common.loading') : t('styleLearn.saveEditBtn')}
                        </Btn>
                      </div>
                    </div>
                  ) : (
                    <p style={{ margin: 0, fontSize: 13, lineHeight: 1.7, color: 'var(--ol-ink)', whiteSpace: 'pre-line' }}>
                      {item.finalText}
                    </p>
                  )}
                </div>
              </div>
              {editCandidates.length > 0 && (
                <div style={{ marginTop: 12, padding: '12px 14px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', border: '0.5px solid var(--ol-line)' }}>
                  <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>
                    {t('styleLearn.learnedTitle')}
                  </div>
                  <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 2, marginBottom: 10 }}>
                    {t('styleLearn.learnedDesc')}
                  </div>
                  <div style={{ display: 'grid', gap: 8 }}>
                    {editCandidates.map((cand, idx) => (
                      <div
                        key={`${cand.kind}-${cand.summary}-${idx}`}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 8,
                          padding: '8px 10px',
                          borderRadius: 'var(--ol-r-md)',
                          background: 'var(--ol-surface)',
                        }}
                      >
                        <Pill size="sm" tone={cand.kind === 'replacement' ? 'dark' : cand.kind === 'blockedExpression' ? 'outline' : 'blue'}>
                          {cand.kind === 'replacement'
                            ? t('styleLearn.kindReplacement')
                            : cand.kind === 'blockedExpression'
                              ? t('styleLearn.kindBlocked')
                              : cand.scopeApp
                                ? t('styleLearn.kindScopedHabit', { app: cand.scopeApp })
                                : t('styleLearn.kindGlobalHabit')}
                        </Pill>
                        <span style={{ flex: 1, minWidth: 0, fontSize: 12.5, color: 'var(--ol-ink)', overflowWrap: 'anywhere' }}>
                          {cand.summary}
                        </span>
                        <Btn size="sm" variant="blue" onClick={() => void onApplyEditCandidate(cand)}>
                          {cand.kind === 'replacement'
                            ? t('styleLearn.applyReplacement')
                            : cand.kind === 'blockedExpression'
                              ? t('styleLearn.applyBlocked')
                              : t('styleLearn.applyHabit')}
                        </Btn>
                        <Btn size="sm" variant="ghost" onClick={() => setEditCandidates(prev => prev.filter(c => c !== cand))}>
                          {t('styleLearn.cancelEditBtn')}
                        </Btn>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 12 }}>
                <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void onRepolish('originalStylePack')} disabled={!item.stylePack?.id || busyAction === 'repolishOriginal'}>
                  {busyAction === 'repolishOriginal' ? t('common.loading') : t('history.repolishOriginal')}
                </Btn>
                <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void onRepolish('originalStylePack', 'insert')} disabled={!item.stylePack?.id || busyAction === 'repolishOriginalInsert'}>
                  {busyAction === 'repolishOriginalInsert' ? t('common.loading') : t('history.repolishOriginalInsert')}
                </Btn>
                <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void onRepolish('currentStylePack')} disabled={busyAction === 'repolishCurrent'}>
                  {busyAction === 'repolishCurrent' ? t('common.loading') : t('history.repolishCurrent')}
                </Btn>
                <Btn icon="refresh" variant="ghost" size="sm" onClick={() => void onRepolish('currentStylePack', 'insert')} disabled={busyAction === 'repolishCurrentInsert'}>
                  {busyAction === 'repolishCurrentInsert' ? t('common.loading') : t('history.repolishCurrentInsert')}
                </Btn>
                <Btn icon="copy" variant="ghost" size="sm" onClick={() => void onRestoreRaw()} disabled={busyAction === 'restoreRaw'}>
                  {busyAction === 'restoreRaw' ? t('common.copied') : t('history.restoreRaw')}
                </Btn>
              </div>
              <XRayTruthLockPanel
                sessionId={item.id}
                rawText={item.rawTranscript}
                finalText={item.finalText}
                lockedTerms={(item.personalTermCorrections ?? []).map(c => c.to)}
                onRetranscribed={updated => {
                  setItems(prev => prev.map(s => (s.id === updated.id ? updated : s)));
                }}
              />
              {sceneRecognitionRoute && (
                <div style={{ marginTop: 12, padding: '9px 11px', borderRadius: 'var(--ol-r-md)', border: '0.5px solid var(--ol-blue-ring)', background: 'var(--ol-blue-soft)', color: 'var(--ol-ink)', fontSize: 12, lineHeight: 1.5 }}>
                  <div>
                    {sceneRecognitionRoute.applied
                      ? t('resultCard.sceneRecognitionApplied', {
                        style: sceneRecognitionRoute.selectedStylePackName,
                        confidence: sceneRecognitionRoute.confidence,
                      })
                      : t('resultCard.sceneRecognitionSuggested', {
                        style: sceneRecognitionRoute.selectedStylePackName,
                        confidence: sceneRecognitionRoute.confidence,
                      })}
                  </div>
                  {sceneRecognitionRoute.reasons.length > 0 && (
                    <div style={{ marginTop: 3, color: 'var(--ol-ink-3)' }}>
                      {sceneRecognitionRoute.reasons.join(' · ')}
                    </div>
                  )}
                </div>
              )}
              {stylePackFormatValidationSummary && (
                <div style={{
                  marginTop: 12,
                  padding: '9px 11px',
                  borderRadius: 'var(--ol-r-md)',
                  border: stylePackFormatValidation?.passed
                    ? '0.5px solid rgba(22,163,74,0.28)'
                    : '0.5px solid rgba(217,119,6,0.34)',
                  background: stylePackFormatValidation?.passed
                    ? 'var(--ol-ok-soft)'
                    : 'var(--ol-warn-soft)',
                  color: 'var(--ol-ink)',
                  fontSize: 12,
                  lineHeight: 1.5,
                }}>
                  <div>{t('resultCard.stylePackFormat')}</div>
                  <div style={{ marginTop: 3, color: 'var(--ol-ink-3)' }}>
                    {stylePackFormatValidationSummary}
                  </div>
                </div>
              )}
              {personalCorrectionCount > 0 && (
                <div style={{ marginTop: 12, padding: '9px 11px', borderRadius: 'var(--ol-r-md)', border: '0.5px solid var(--ol-blue)', background: 'var(--ol-blue-soft)', color: 'var(--ol-ink)', fontSize: 12, lineHeight: 1.5 }}>
                  <div>{t('history.personalCorrectionSummary', { count: personalCorrectionCount })}</div>
                  <div style={{ marginTop: 2, color: 'var(--ol-ink-3)' }}>
                    {t('history.currentApp', { app: item.appName || item.appBundleId || t('history.unknownApp') })}
                  </div>
                  {visiblePersonalCorrections.length > 0 && (
                    <div style={{ marginTop: 7, display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                      {visiblePersonalCorrections.map((correction, index) => (
                        <span
                          key={`${correction.from}-${correction.to}-${index}`}
                          title={[
                            t('history.correctionTitle', { phrase: correction.phrase }),
                            t('history.correctionScope', { scope: formatCorrectionScope(correction, t) }),
                          ].join('\n')}
                          style={{
                            maxWidth: '100%',
                            padding: '5px 8px',
                            borderRadius: 'var(--ol-r-md)',
                            border: '0.5px solid var(--ol-blue-ring)',
                            background: 'var(--ol-surface)',
                            color: 'var(--ol-ink-2)',
                            overflowWrap: 'anywhere',
                          }}
                        >
                          “{correction.from}” → “{correction.to}”
                          <span style={{ display: 'block', marginTop: 2, color: 'var(--ol-ink-4)', fontSize: 11 }}>
                            {t('history.correctionInlineMeta', {
                              phrase: correction.phrase,
                              scope: formatCorrectionScope(correction, t),
                            })}
                          </span>
                        </span>
                      ))}
                      {hiddenPersonalCorrectionCount > 0 && (
                        <span style={{ color: 'var(--ol-ink-4)', padding: '3px 0' }}>
                          {t('history.hiddenCorrections', { count: hiddenPersonalCorrectionCount })}
                        </span>
                      )}
                    </div>
                  )}
                </div>
              )}
              {learningDraft && (
                <div style={{ marginTop: 10, padding: '9px 11px', borderRadius: 'var(--ol-r-md)', border: '0.5px solid var(--ol-line)', background: 'var(--ol-surface-2)', color: 'var(--ol-ink-3)', fontSize: 12, lineHeight: 1.5, display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}>
                  <span>{learningDraft.extraction === 'changedSegment'
                    ? t('history.learningChanged', { wrong: learningDraft.wrongTranscript, phrase: learningDraft.phrase })
                    : t('history.learningGeneric')}</span>
                  {onLearnFromHistory && (
                    <Btn size="sm" variant="ghost" onClick={onLearnCommonPhrase}>
                      {t('history.prefillCommonPhrase')}
                    </Btn>
                  )}
                </div>
              )}
              <div style={{ marginTop: 18, paddingTop: 14, borderTop: '0.5px solid var(--ol-line-soft)', display: 'flex', gap: 18, fontSize: 11, color: 'var(--ol-ink-4)', flexWrap: 'wrap' }}>
                {item.appName && <span>{t('history.insertedTo')} <b style={{ color: 'var(--ol-ink-2)' }}>{item.appName}</b></span>}
                {item.appProfileLabel && (
                  <span>{t('history.appProfile')} <b style={{ color: 'var(--ol-ink-2)' }}>{item.appProfileLabel}</b></span>
                )}
                <span>{t('history.chars', { count: item.finalText.length })}</span>
                {item.dictionaryEntryCount != null && item.dictionaryEntryCount > 0 && (
                  <span>{t('history.vocabHits', { count: item.dictionaryEntryCount })}</span>
                )}
                {(item.contextEvidence?.appliedStyleMemoryCount ?? 0) > 0 && (
                  <span style={{ color: 'var(--ol-accent-text)', fontWeight: 500 }}>
                    {t('styleLearn.historyStyleMemoryHits', { count: item.contextEvidence?.appliedStyleMemoryCount })}
                  </span>
                )}
                <span>{
                  item.insertStatus === 'inserted'
                    ? t('history.inserted')
                    : item.insertStatus === 'pasteSent'
                      ? t('history.pasteSent')
                    : item.insertStatus === 'copiedFallback'
                      ? t('history.copiedFallback', { shortcut: os === 'mac' ? '⌘V' : 'Ctrl+V' })
                      : t('history.insertFailed')
                }</span>
              </div>
            </>
          ) : (
            <div style={{ padding: 40, textAlign: 'center', fontSize: 13, color: 'var(--ol-ink-4)' }}>
              {loading ? t('common.loading') : loadError ? t('history.loadFailed', { err: loadError }) : t('history.selectHint')}
            </div>
          )}
        </Card>
      </div>
    </div>
  );
}

function RecommendationStrip({
  candidates,
  busyId,
  onAccept,
  onEdit,
  onDismiss,
  onIgnoreKind,
}: {
  candidates: RecommendationCandidate[];
  busyId: string | null;
  onAccept: (candidate: RecommendationCandidate) => void;
  onEdit: (candidate: RecommendationCandidate) => void;
  onDismiss: (candidate: RecommendationCandidate) => void;
  onIgnoreKind: (candidate: RecommendationCandidate) => void;
}) {
  const { t } = useTranslation();
  return (
    <Card padding={12} style={{ marginTop: -12, marginBottom: 14, flexShrink: 0 }}>
      <div style={{ display: 'flex', alignItems: 'flex-start', gap: 10 }}>
        <Pill tone="blue" size="sm">{t('recommendations.badge')}</Pill>
        <div style={{ flex: 1, minWidth: 0, display: 'grid', gap: 9 }}>
          {candidates.map(candidate => {
            const busy = busyId === candidate.id;
            return (
              <div
                key={candidate.id}
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'minmax(0, 1fr) auto',
                  gap: 12,
                  alignItems: 'center',
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 7, minWidth: 0 }}>
                    <span style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {candidate.title}
                    </span>
                    <Pill tone="outline" size="sm">{candidate.confidence}%</Pill>
                  </div>
                  <div style={{ marginTop: 3, fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>
                    {candidate.reasonSummary}
                    {candidate.sourceEvidence.apps.length > 0
                      ? ` · ${candidate.sourceEvidence.apps.join(' / ')}`
                      : ''}
                  </div>
                  <div style={{ marginTop: 2, fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.45 }}>
                    {candidate.safetySummary}
                  </div>
                </div>
                <div style={{ display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap', justifyContent: 'flex-end' }}>
                  <Btn size="sm" variant="blue" onClick={() => onAccept(candidate)} disabled={busy}>
                    {busy ? t('common.loading') : t('recommendations.accept')}
                  </Btn>
                  {candidate.draftSnippet && (
                    <Btn size="sm" variant="ghost" onClick={() => onEdit(candidate)} disabled={busy}>
                      {t('recommendations.editAccept')}
                    </Btn>
                  )}
                  <Btn size="sm" variant="soft" onClick={() => onDismiss(candidate)} disabled={busy}>
                    {t('recommendations.dismiss')}
                  </Btn>
                  <Btn size="sm" variant="ghost" onClick={() => onIgnoreKind(candidate)} disabled={busy}>
                    {t('recommendations.ignoreKind')}
                  </Btn>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </Card>
  );
}

const textButtonStyle = {
  padding: 0,
  border: 0,
  background: 'transparent',
  color: 'var(--ol-accent-text)',
  fontFamily: 'inherit',
  fontSize: 11,
  fontWeight: 600,
  cursor: 'pointer',
};

function defaultHistoryExportFileName(variant: HistoryExportVariant): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  return `stype-history-${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${variant}.md`;
}

function downloadHistoryExport(
  items: DictationSession[],
  variant: HistoryExportVariant,
  labels: BrowserExportLabels,
) {
  const content = formatHistoryExportForBrowser(items, variant, labels);
  const blob = new Blob([content], { type: 'text/markdown;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = defaultHistoryExportFileName(variant);
  link.click();
  URL.revokeObjectURL(url);
}

function formatHistoryExportForBrowser(
  items: DictationSession[],
  variant: HistoryExportVariant,
  labels: BrowserExportLabels,
): string {
  return [
    '# Stype History Export',
    '',
    `Exported at: ${new Date().toISOString()}`,
    `Entries: ${items.length}`,
    '',
    ...items.map((item, index) => [
      `## ${index + 1}. ${item.createdAt}`,
      '',
      `Mode: ${item.mode}`,
      item.stylePack?.name ? `Style Pack: ${item.stylePack.name}` : '',
      item.stylePack?.id ? `Style Pack ID: ${item.stylePack.id}` : '',
      item.sceneRecognitionRoute ? [
        `Scene Recognition: ${item.sceneRecognitionRoute.applied ? 'applied' : 'suggested'}`,
        `Scene Recognition Pack: ${item.sceneRecognitionRoute.selectedStylePackName}`,
        `Scene Recognition Pack ID: ${item.sceneRecognitionRoute.selectedStylePackId}`,
        `Scene Recognition Confidence: ${item.sceneRecognitionRoute.confidence}%`,
        item.sceneRecognitionRoute.reasons.length > 0
          ? `Scene Recognition Reasons: ${item.sceneRecognitionRoute.reasons.join(' / ')}`
          : '',
      ].filter(Boolean).join('\n') : '',
      item.appName ? `App: ${item.appName}` : '',
      '',
      variant === 'raw' || variant === 'both' ? `### ${labels.raw}\n\n${item.rawTranscript || labels.empty}` : '',
      variant === 'both' ? '' : '',
      variant === 'agent' || variant === 'both' ? `### ${labels.agent}\n\n${item.finalText || labels.empty}` : '',
      '',
      '---',
      '',
    ].filter(Boolean).join('\n')),
  ].join('\n');
}

function errorMessage(error: unknown): string {
  if (typeof error === 'string') return error;
  if (error instanceof Error) return error.message;
  return String(error);
}

function formatCorrectionScope(correction: PersonalTermCorrection, t: ReturnType<typeof useTranslation>['t']): string {
  const matchers = correction.appMatchers ?? [];
  if (matchers.some(item => ['*', 'global', '全局'].includes(item.trim().toLowerCase()))) {
    return t('history.globalScope');
  }
  return matchers.length > 0 ? matchers.join(' / ') : t('history.globalScope');
}

function formatTime(iso: string): string {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  const now = new Date();
  const sameDay = d.toDateString() === now.toDateString();
  const pad = (n: number) => String(n).padStart(2, '0');
  if (sameDay) return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  return `${d.getMonth() + 1}/${d.getDate()} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatDuration(ms: number | null, t: ReturnType<typeof useTranslation>['t']): string {
  if (ms == null || ms <= 0) return '—';
  const sec = ms / 1000;
  if (sec < 60) return t('common.durationSeconds', { value: sec.toFixed(1) });
  return t('common.durationMinutes', { value: (sec / 60).toFixed(1) });
}
