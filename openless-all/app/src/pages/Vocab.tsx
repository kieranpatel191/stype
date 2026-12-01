// Vocab.tsx — 接 Tauri 后端 list_vocab / add_vocab / remove_vocab / set_vocab_enabled。
// 数据落地到 ~/Library/Application Support/OpenLess/dictionary.json（与 Swift 同名）。

import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  addCorrectionRule,
  addVocab,
  isTauri,
  listCorrectionRules,
  listVocab,
  removeCorrectionRule,
  removeVocab,
  setCorrectionRuleEnabled,
  setVocabEnabled,
} from '../lib/ipc';
import type { CorrectionRule, DictionaryEntry, TermPriority, VocabPreset } from '../lib/types';
import type { VocabPrefillDraft } from '../lib/vocabPrefill';
import { DEFAULT_VOCAB_PRESETS, loadVocabPresets, persistVocabPresets } from '../lib/vocabPresets';
import { LexiconMigrationCard } from '../features/v2/LexiconMigrationCard';
import { Btn, Card, Collapsible, PageHeader } from './_atoms';

const NEW_PRESET_DRAFT_ID = '__new__';
const NUM_TOKEN = '{num}';

function isSupportedCorrectionRule(pattern: string, replacement: string) {
  const tokenCount = pattern.split(NUM_TOKEN).length - 1;
  if (!pattern) return false;
  if (tokenCount > 1) return false;
  if (replacement.includes(NUM_TOKEN) && tokenCount === 0) return false;
  if (tokenCount === 1) {
    const [prefix, suffix] = pattern.split(NUM_TOKEN);
    return Boolean(prefix || suffix);
  }
  return true;
}

function splitMultiValueDraft(value: string): string[] {
  return Array.from(new Set(value.split(/[,\n，]/).map(s => s.trim()).filter(Boolean)));
}

interface VocabConflictDetail {
  source: string;
  phrases: string[];
  scope: {
    global: boolean;
    appMatchers: string[];
  };
}

function buildConflictDetailsByEntry(entries: DictionaryEntry[]): Map<string, VocabConflictDetail[]> {
  const bySource = new Map<string, Array<{ id: string; phrase: string; source: string; appMatchers: string[] }>>();
  for (const entry of entries) {
    if (!entry.enabled) continue;
    const phrase = entry.phrase.trim();
    if (!phrase) continue;
    const sources = [...(entry.wrongTranscripts ?? []), ...(entry.pronunciationAliases ?? [])];
    for (const source of sources) {
      const normalized = source.trim().toLowerCase();
      if (!normalized || normalized === phrase.toLowerCase()) continue;
      const bucket = bySource.get(normalized) ?? [];
      bucket.push({ id: entry.id, phrase, source: source.trim(), appMatchers: entry.appMatchers ?? [] });
      bySource.set(normalized, bucket);
    }
  }

  const result = new Map<string, VocabConflictDetail[]>();
  for (const bucket of bySource.values()) {
    for (const item of bucket) {
      const conflicts = bucket.filter(other =>
        other.id !== item.id
        && other.phrase.toLowerCase() !== item.phrase.toLowerCase()
        && scopesOverlap(item.appMatchers, other.appMatchers)
      );
      if (conflicts.length > 0) {
        const details = result.get(item.id) ?? [];
        details.push({
          source: item.source,
          phrases: Array.from(new Set(conflicts.map(other => other.phrase))),
          scope: buildConflictScope(item.appMatchers, conflicts.flatMap(other => other.appMatchers)),
        });
        result.set(item.id, details);
      }
    }
  }
  return result;
}

function scopesOverlap(a: string[], b: string[]): boolean {
  const left = a.map(item => item.trim().toLowerCase()).filter(Boolean);
  const right = b.map(item => item.trim().toLowerCase()).filter(Boolean);
  if (left.length === 0 || right.length === 0) return true;
  if (left.some(isGlobalMatcher) || right.some(isGlobalMatcher)) return true;
  return left.some(item => right.includes(item));
}

function isGlobalMatcher(value: string): boolean {
  return value === '*' || value === 'global' || value === '全局';
}

function buildConflictScope(a: string[], b: string[]): VocabConflictDetail['scope'] {
  const left = a.map(item => item.trim()).filter(Boolean);
  const right = b.map(item => item.trim()).filter(Boolean);
  if (
    left.length === 0
    || right.length === 0
    || left.some(item => isGlobalMatcher(item.toLowerCase()))
    || right.some(item => isGlobalMatcher(item.toLowerCase()))
  ) {
    return { global: true, appMatchers: [] };
  }
  return { global: false, appMatchers: Array.from(new Set([...left, ...right])) };
}

interface VocabProps {
  prefillDraft?: VocabPrefillDraft | null;
  onPrefillConsumed?: () => void;
}

export function Vocab({ prefillDraft, onPrefillConsumed }: VocabProps = {}) {
  const { t } = useTranslation();
  const [entries, setEntries] = useState<DictionaryEntry[]>([]);
  const [loading, setLoading] = useState(true);

  const [error, setError] = useState<string | null>(null);
  const [presets, setPresets] = useState<VocabPreset[]>(DEFAULT_VOCAB_PRESETS);
  const [selectedPresetIds, setSelectedPresetIds] = useState<string[]>([]);
  const [editingPresetId, setEditingPresetId] = useState<string | null>(null);
  const [presetNameDraft, setPresetNameDraft] = useState('');
  const [presetPhrasesDraft, setPresetPhrasesDraft] = useState('');
  const [correctionRules, setCorrectionRules] = useState<CorrectionRule[]>([]);
  const [rulePatternDraft, setRulePatternDraft] = useState('');
  const [ruleReplacementDraft, setRuleReplacementDraft] = useState('');
  const [phraseDraft, setPhraseDraft] = useState('');
  const [pronunciationDraft, setPronunciationDraft] = useState('');
  const [wrongTranscriptDraft, setWrongTranscriptDraft] = useState('');
  const [appMatcherDraft, setAppMatcherDraft] = useState('');
  const [priorityDraft, setPriorityDraft] = useState<TermPriority>('normal');
  const [prefillNotice, setPrefillNotice] = useState(false);
  const [prefillSourceApp, setPrefillSourceApp] = useState('');
  const [prefillExtraction, setPrefillExtraction] = useState<VocabPrefillDraft['extraction'] | null>(null);
  const conflictDetailsByEntry = useMemo(() => buildConflictDetailsByEntry(entries), [entries]);
  const conflictCount = conflictDetailsByEntry.size;

  const refresh = async () => {
    try {
      setError(null);
      const data = await listVocab();
      setEntries(data);
    } catch (e) {
      // 之前没 try/catch,后端 decode 失败时 spinner 永久卡死。
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  };

  const refreshCorrectionRules = async () => {
    try {
      const data = await listCorrectionRules();
      setCorrectionRules(data);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const refreshAll = () => {
    void refresh();
    void refreshCorrectionRules();
  };

  useEffect(() => {
    refreshAll();
    void loadVocabPresets()
      .then(setPresets)
      .catch(err => setError(err instanceof Error ? err.message : String(err)));
    // 订阅后端 vocab:updated：每段口述结束、record_hits 触发后由 coordinator 推送。
    // Vocab 页面打开期间能即时看到命中数累加，无需切到其他 tab 再切回。
    if (!isTauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen('vocab:updated', () => {
        void refresh();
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
    if (!prefillDraft) return;
    setPhraseDraft(prefillDraft.phrase ?? '');
    setWrongTranscriptDraft(prefillDraft.wrongTranscript ?? '');
    setPronunciationDraft('');
    setAppMatcherDraft(prefillDraft.appMatcher ?? '');
    setPriorityDraft(prefillDraft.priority ?? 'normal');
    setPrefillNotice(prefillDraft.source === 'history');
    setPrefillSourceApp(prefillDraft.appMatcher ?? '');
    setPrefillExtraction(prefillDraft.extraction ?? null);
    setError(null);
    onPrefillConsumed?.();
  }, [prefillDraft]);

  const onAdd = async () => {
    const phrase = phraseDraft.trim();
    if (!phrase) return;
    try {
      await addVocab(phrase, {
        pronunciationAliases: splitMultiValueDraft(pronunciationDraft),
        wrongTranscripts: splitMultiValueDraft(wrongTranscriptDraft),
        appMatchers: splitMultiValueDraft(appMatcherDraft),
        priority: priorityDraft,
      });
      setPhraseDraft('');
      setPronunciationDraft('');
      setWrongTranscriptDraft('');
      setAppMatcherDraft('');
      setPriorityDraft('normal');
      setPrefillNotice(false);
      setPrefillSourceApp('');
      setPrefillExtraction(null);
      void refresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      void onAdd();
    }
  };

  const onAddCorrectionRule = async () => {
    const pattern = rulePatternDraft.trim();
    if (!pattern) return;
    const replacement = ruleReplacementDraft.trim();
    if (!isSupportedCorrectionRule(pattern, replacement)) {
      setError(t('vocab.corrections.invalid'));
      return;
    }
    try {
      const rule = await addCorrectionRule(pattern, replacement);
      setCorrectionRules(prev => [rule, ...prev]);
      setRulePatternDraft('');
      setRuleReplacementDraft('');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onRemoveCorrectionRule = async (id: string) => {
    try {
      await removeCorrectionRule(id);
      setCorrectionRules(prev => prev.filter(r => r.id !== id));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onToggleCorrectionRule = async (rule: CorrectionRule) => {
    const next = !rule.enabled;
    setCorrectionRules(prev => prev.map(r => (r.id === rule.id ? { ...r, enabled: next } : r)));
    try {
      await setCorrectionRuleEnabled(rule.id, next);
    } catch (err) {
      setCorrectionRules(prev => prev.map(r => (r.id === rule.id ? { ...r, enabled: rule.enabled } : r)));
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onRemove = async (id: string) => {
    await removeVocab(id);
    setEntries(prev => prev.filter(e => e.id !== id));
  };

  const onToggle = async (entry: DictionaryEntry) => {
    const next = !entry.enabled;
    // 乐观更新 UI；后端失败时回滚 + 让用户看到错误，避免 UI 显示「已禁用」但 ASR/polish
    // 仍在注入此词条造成的诡异状态。issue #60。
    setEntries(prev => prev.map(e => (e.id === entry.id ? { ...e, enabled: next } : e)));
    try {
      await setVocabEnabled(entry.id, next);
    } catch (err) {
      setEntries(prev => prev.map(e => (e.id === entry.id ? { ...e, enabled: entry.enabled } : e)));
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const togglePreset = (id: string) => {
    setSelectedPresetIds(prev => (prev.includes(id) ? prev.filter(x => x !== id) : [...prev, id]));
  };

  const startEditPreset = (preset: VocabPreset) => {
    setEditingPresetId(preset.id);
    setPresetNameDraft(preset.name);
    setPresetPhrasesDraft(preset.phrases.join(', '));
  };

  const savePreset = async () => {
    if (!editingPresetId) return;
    const name = presetNameDraft.trim();
    if (!name) return;
    const phrases = Array.from(
      new Set(
        presetPhrasesDraft
          .split(/[,\n]/)
          .map(s => s.trim())
          .filter(Boolean),
      ),
    );
    const next =
      editingPresetId === NEW_PRESET_DRAFT_ID
        ? [...presets, { id: `user-${Date.now()}`, name, phrases }]
        : presets.map(p => (p.id === editingPresetId ? { ...p, name, phrases } : p));
    try {
      await persistVocabPresets(next);
      setPresets(next);
      setEditingPresetId(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const createPreset = () => {
    setEditingPresetId(NEW_PRESET_DRAFT_ID);
    setPresetNameDraft(t('vocab.presets.newPreset'));
    setPresetPhrasesDraft('');
  };

  const applySelectedPresets = async () => {
    const selected = presets.filter(p => selectedPresetIds.includes(p.id));
    if (selected.length === 0) return;
    const byPhrase = new Map<string, DictionaryEntry[]>();
    const addedPhrases = new Set<string>();
    for (const entry of entries) {
      const key = entry.phrase.trim().toLowerCase();
      if (!byPhrase.has(key)) byPhrase.set(key, []);
      byPhrase.get(key)?.push(entry);
    }
    let failures = 0;
    for (const p of selected) {
      for (const phrase of p.phrases) {
        const key = phrase.trim().toLowerCase();
        if (addedPhrases.has(key)) continue;
        const existing = byPhrase.get(key) || [];
        if (existing.length === 0) {
          try {
            await addVocab(phrase);
            addedPhrases.add(key);
          } catch {
            failures += 1;
          }
          continue;
        }
        for (const item of existing) {
          if (!item.enabled) {
            try {
              await setVocabEnabled(item.id, true);
            } catch {
              failures += 1;
            }
          }
        }
      }
    }
    await refresh();
    if (failures > 0) {
      setError(t('vocab.presets.applyFailed', { count: failures }));
    }
  };

  return (
    <>
      <PageHeader
        kicker={t('vocab.kicker')}
        title={t('vocab.title')}
        desc={t('vocab.desc')}
        right={
          <div style={{ display: 'flex', gap: 8 }}>
            <Btn icon="refresh" variant="ghost" size="sm" onClick={refreshAll}>{t('common.refresh')}</Btn>
          </div>
        }
      />
      <LexiconMigrationCard onImported={refreshAll} />
      <Card padding={0}>
        <Collapsible
          embedded
          title={t('vocab.presets.title')}
          desc={t('vocab.presets.tip')}
        >
          <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
            {presets.map(p => (
              <button
                key={p.id}
                onClick={() => togglePreset(p.id)}
                style={{
                  border: '0.5px solid var(--ol-line-strong)',
                  borderRadius: 999,
                  padding: '4px 10px',
                  fontSize: 12,
                  background: selectedPresetIds.includes(p.id) ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
                }}
              >
                {p.name}
              </button>
            ))}
            <Btn size="sm" variant="ghost" onClick={createPreset}>{t('vocab.presets.create')}</Btn>
            <Btn size="sm" variant="primary" onClick={applySelectedPresets}>{t('vocab.presets.apply')}</Btn>
          </div>
          {editingPresetId && (
            <div style={{ marginTop: 10, display: 'grid', gap: 8 }}>
              <input value={presetNameDraft} onChange={e => setPresetNameDraft(e.target.value)} placeholder={t('vocab.presets.namePlaceholder')} />
              <textarea value={presetPhrasesDraft} onChange={e => setPresetPhrasesDraft(e.target.value)} placeholder={t('vocab.presets.wordsPlaceholder')} rows={3} />
              <div style={{ display: 'flex', gap: 8 }}>
                <Btn size="sm" variant="primary" onClick={() => void savePreset()}>{t('vocab.presets.save')}</Btn>
                <Btn size="sm" variant="ghost" onClick={() => setEditingPresetId(null)}>{t('common.cancel')}</Btn>
              </div>
            </div>
          )}
          {!editingPresetId && presets.length > 0 && (
            <div style={{ marginTop: 10, display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              {presets.map(p => (
                <Btn key={`${p.id}-edit`} size="sm" variant="ghost" onClick={() => startEditPreset(p)}>
                  {t('vocab.presets.edit', { name: p.name })}
                </Btn>
              ))}
            </div>
          )}
        </Collapsible>
        <Collapsible
          embedded
          title={t('vocab.corrections.title')}
          desc={t('vocab.corrections.tip')}
        >
          <div style={{ display: 'grid', gap: 10 }}>
            <div style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 1fr) auto minmax(0, 1fr) auto', gap: 8, alignItems: 'center' }}>
              <input
                value={rulePatternDraft}
                onChange={e => setRulePatternDraft(e.target.value)}
                placeholder={t('vocab.corrections.patternPlaceholder')}
                style={{ height: 32, padding: '0 10px', border: '0.5px solid var(--ol-line-strong)', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)' }}
              />
              <span style={{ color: 'var(--ol-ink-4)', fontSize: 12 }}>→</span>
              <input
                value={ruleReplacementDraft}
                onChange={e => setRuleReplacementDraft(e.target.value)}
                placeholder={t('vocab.corrections.replacementPlaceholder')}
                style={{ height: 32, padding: '0 10px', border: '0.5px solid var(--ol-line-strong)', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)' }}
              />
              <Btn size="sm" variant="primary" onClick={() => void onAddCorrectionRule()}>{t('common.add')}</Btn>
            </div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, minHeight: correctionRules.length ? undefined : 20 }}>
              {correctionRules.length === 0 && (
                <span style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('vocab.corrections.empty')}</span>
              )}
              {correctionRules.map(rule => (
                <CorrectionRuleChip
                  key={rule.id}
                  rule={rule}
                  onToggle={() => void onToggleCorrectionRule(rule)}
                  onRemove={() => void onRemoveCorrectionRule(rule.id)}
                />
              ))}
            </div>
          </div>
        </Collapsible>
        <Collapsible
          embedded
          defaultOpen
          title={t('vocab.commonPhrases.title')}
          desc={t('vocab.commonPhrases.desc')}
        >
          {prefillNotice && (
            <PrefillConfirmationPanel
              phrase={phraseDraft}
              wrongTranscript={wrongTranscriptDraft}
              appMatcher={appMatcherDraft}
              sourceApp={prefillSourceApp}
              priority={priorityDraft}
              extraction={prefillExtraction}
              onSetCurrentAppScope={() => {
                if (prefillSourceApp) setAppMatcherDraft(prefillSourceApp);
              }}
              onSetGlobalScope={() => setAppMatcherDraft('*')}
              onSetHighPriority={() => setPriorityDraft('high')}
              onDismiss={() => setPrefillNotice(false)}
              onSave={() => void onAdd()}
            />
          )}
          <div style={{ display: 'grid', gap: 10 }}>
            <div style={{ display: 'grid', gridTemplateColumns: 'minmax(160px, 1fr) minmax(160px, 1fr)', gap: 10 }}>
              <label style={{ display: 'grid', gap: 5, fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.phraseLabel')}
                <input
                  value={phraseDraft}
                  placeholder={t('vocab.commonPhrases.phrasePlaceholder')}
                  onChange={e => setPhraseDraft(e.target.value)}
                  onKeyDown={onKeyDown}
                  style={{
                    height: 36, padding: '0 12px',
                    border: '0.5px solid var(--ol-line-strong)',
                    borderRadius: 'var(--ol-r-md)', fontSize: 13,
                    fontFamily: 'inherit', outline: 'none',
                    background: 'var(--ol-surface-2)',
                  }}
                />
              </label>
              <label style={{ display: 'grid', gap: 5, fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.priorityLabel')}
                <select
                  value={priorityDraft}
                  onChange={e => setPriorityDraft(e.target.value as TermPriority)}
                  style={{
                    height: 36, padding: '0 12px',
                    border: '0.5px solid var(--ol-line-strong)',
                    borderRadius: 'var(--ol-r-md)', fontSize: 13,
                    fontFamily: 'inherit', outline: 'none',
                    background: 'var(--ol-surface-2)',
                    color: 'var(--ol-ink)',
                  }}
                >
                  <option value="normal">{t('vocab.commonPhrases.priorityNormal')}</option>
                  <option value="high">{t('vocab.commonPhrases.priorityHigh')}</option>
                </select>
              </label>
            </div>
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 10 }}>
              <label style={{ display: 'grid', gap: 5, fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.pronunciationLabel')}
                <textarea
                  value={pronunciationDraft}
                  onChange={e => setPronunciationDraft(e.target.value)}
                  placeholder={t('vocab.commonPhrases.pronunciationPlaceholder')}
                  rows={3}
                  style={{
                    padding: '8px 10px',
                    border: '0.5px solid var(--ol-line-strong)',
                    borderRadius: 'var(--ol-r-md)', fontSize: 13,
                    fontFamily: 'inherit', outline: 'none',
                    background: 'var(--ol-surface-2)',
                    resize: 'vertical',
                  }}
                />
              </label>
              <label style={{ display: 'grid', gap: 5, fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.wrongTranscriptLabel')}
                <textarea
                  value={wrongTranscriptDraft}
                  onChange={e => setWrongTranscriptDraft(e.target.value)}
                  placeholder={t('vocab.commonPhrases.wrongTranscriptPlaceholder')}
                  rows={3}
                  style={{
                    padding: '8px 10px',
                    border: '0.5px solid var(--ol-line-strong)',
                    borderRadius: 'var(--ol-r-md)', fontSize: 13,
                    fontFamily: 'inherit', outline: 'none',
                    background: 'var(--ol-surface-2)',
                    resize: 'vertical',
                  }}
                />
              </label>
              <label style={{ display: 'grid', gap: 5, fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.appMatchersLabel')}
                <textarea
                  value={appMatcherDraft}
                  onChange={e => setAppMatcherDraft(e.target.value)}
                  placeholder={t('vocab.commonPhrases.appMatchersPlaceholder')}
                  rows={3}
                  style={{
                    padding: '8px 10px',
                    border: '0.5px solid var(--ol-line-strong)',
                    borderRadius: 'var(--ol-r-md)', fontSize: 13,
                    fontFamily: 'inherit', outline: 'none',
                    background: 'var(--ol-surface-2)',
                    resize: 'vertical',
                  }}
                />
              </label>
            </div>
            <div style={{ display: 'flex', justifyContent: 'space-between', gap: 10, alignItems: 'center' }}>
              <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
                {priorityDraft === 'high' && !appMatcherDraft.trim()
                  ? t('vocab.commonPhrases.highPriorityHint')
                  : t('vocab.commonPhrases.multiValueHint')}
              </span>
              <Btn variant="primary" icon="plus" onClick={onAdd}>{t('common.add')}</Btn>
            </div>
          </div>
          {conflictCount > 0 && (
            <div style={{ marginTop: 12, padding: '9px 11px', borderRadius: 'var(--ol-r-md)', border: '0.5px solid rgba(239,68,68,0.32)', background: 'rgba(239,68,68,0.07)', color: 'var(--ol-ink-2)', fontSize: 12, lineHeight: 1.5 }}>
              {t('vocab.commonPhrases.conflictNotice', { count: conflictCount })}
            </div>
          )}
          <div style={{ marginTop: 12, display: 'flex', flexWrap: 'wrap', gap: 8, minHeight: 80 }}>
            {loading && <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>}
            {!loading && error && (
              <div style={{ fontSize: 12, color: 'var(--ol-err)', lineHeight: 1.6 }}>
                {t('vocab.loadFailed', { err: error })}
              </div>
            )}
            {!loading && !error && entries.length === 0 && (
              <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>
                {t('vocab.commonPhrases.empty')}
              </div>
            )}
            {!error && entries.map(e => (
              <VocabChip
                key={e.id}
                entry={e}
                conflictDetails={conflictDetailsByEntry.get(e.id) ?? []}
                onRemove={() => onRemove(e.id)}
                onToggle={() => onToggle(e)}
              />
            ))}
          </div>
        </Collapsible>
      </Card>
      <style>{`
        @keyframes ol-chip-in {
          from { opacity: 0; transform: scale(.92); filter: blur(5px); }
          to   { opacity: 1; transform: scale(1); filter: blur(0); }
        }
      `}</style>
    </>
  );
}

interface CorrectionRuleChipProps {
  rule: CorrectionRule;
  onToggle: () => void;
  onRemove: () => void;
}

function CorrectionRuleChip({ rule, onToggle, onRemove }: CorrectionRuleChipProps) {
  const { t } = useTranslation();
  const enabled = rule.enabled;
  return (
    <span
      style={{
        display: 'inline-flex', alignItems: 'center', gap: 6,
        padding: '5px 8px 5px 10px',
        borderRadius: 999,
        border: '0.5px solid var(--ol-line-strong)',
        background: enabled ? 'var(--ol-surface)' : 'var(--ol-surface-2)',
        opacity: enabled ? 1 : 0.55,
        fontSize: 12,
        fontFamily: 'var(--ol-font-mono)',
      }}
    >
      <button
        onClick={onToggle}
        title={enabled ? t('vocab.corrections.tipDisabled') : t('vocab.corrections.tipEnabled')}
        style={{ background: 'transparent', border: 0, padding: 0, color: 'inherit', fontFamily: 'inherit', cursor: 'default' }}
      >
        {rule.pattern} → {rule.replacement}
      </button>
      <button
        onClick={onRemove}
        aria-label={t('vocab.corrections.removeAria')}
        style={{ width: 18, height: 18, borderRadius: 999, border: 0, background: 'var(--ol-line-soft)', color: 'var(--ol-ink-4)', cursor: 'default' }}
      >
        ×
      </button>
    </span>
  );
}

interface PrefillConfirmationPanelProps {
  phrase: string;
  wrongTranscript: string;
  appMatcher: string;
  sourceApp: string;
  priority: TermPriority;
  extraction: VocabPrefillDraft['extraction'] | null;
  onSetCurrentAppScope: () => void;
  onSetGlobalScope: () => void;
  onSetHighPriority: () => void;
  onDismiss: () => void;
  onSave: () => void;
}

function PrefillConfirmationPanel({
  phrase,
  wrongTranscript,
  appMatcher,
  sourceApp,
  priority,
  extraction,
  onSetCurrentAppScope,
  onSetGlobalScope,
  onSetHighPriority,
  onDismiss,
  onSave,
}: PrefillConfirmationPanelProps) {
  const { t } = useTranslation();
  const scopeLabel = formatPrefillScope(appMatcher, t);
  const currentAppLabel = sourceApp || t('vocab.commonPhrases.prefillCard.currentAppMissing');
  return (
    <div
      style={{
        marginBottom: 12,
        padding: 14,
        borderRadius: 'var(--ol-r-md)',
        border: '0.5px solid var(--ol-blue-ring)',
        background: 'linear-gradient(180deg, var(--ol-blue-soft), var(--ol-surface))',
        color: 'var(--ol-ink)',
        boxShadow: 'var(--ol-shadow-sm)',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 14, marginBottom: 12 }}>
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 13.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 4 }}>
            {t('vocab.commonPhrases.prefillCard.title')}
          </div>
          <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, maxWidth: 680 }}>
            {extraction === 'fullText'
              ? t('vocab.commonPhrases.prefillCard.descFull')
              : t('vocab.commonPhrases.prefillCard.descChanged')}
          </div>
        </div>
        <button
          onClick={onDismiss}
          style={{ border: 0, background: 'transparent', color: 'var(--ol-ink-4)', fontSize: 12, cursor: 'default', flexShrink: 0 }}
        >
          {t('vocab.commonPhrases.prefillDismiss')}
        </button>
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 8, marginBottom: 12 }}>
        <PrefillField label={t('vocab.commonPhrases.prefillCard.correctLabel')} value={phrase || t('vocab.commonPhrases.prefillCard.emptyValue')} strong />
        <PrefillField label={t('vocab.commonPhrases.prefillCard.wrongLabel')} value={wrongTranscript || t('vocab.commonPhrases.prefillCard.emptyWrong')} />
        <PrefillField label={t('vocab.commonPhrases.prefillCard.scopeLabel')} value={scopeLabel} />
      </div>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, flexWrap: 'wrap' }}>
        <div style={{ display: 'flex', gap: 7, flexWrap: 'wrap' }}>
          <Btn size="sm" variant="ghost" onClick={onSetCurrentAppScope} disabled={!sourceApp}>
            {t('vocab.commonPhrases.prefillCard.currentAppScope', { app: currentAppLabel })}
          </Btn>
          <Btn size="sm" variant="ghost" onClick={onSetGlobalScope}>
            {t('vocab.commonPhrases.prefillCard.globalScope')}
          </Btn>
          <Btn size="sm" variant={priority === 'high' ? 'soft' : 'ghost'} onClick={onSetHighPriority}>
            {priority === 'high'
              ? t('vocab.commonPhrases.prefillCard.highPriorityOn')
              : t('vocab.commonPhrases.prefillCard.highPriority')}
          </Btn>
        </div>
        <Btn size="sm" variant="primary" icon="check" onClick={onSave}>
          {t('vocab.commonPhrases.prefillCard.save')}
        </Btn>
      </div>
    </div>
  );
}

function PrefillField({ label, value, strong = false }: { label: string; value: string; strong?: boolean }) {
  return (
    <div
      style={{
        minWidth: 0,
        border: '0.5px solid var(--ol-blue-ring)',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface)',
        padding: '8px 9px',
      }}
    >
      <div style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', marginBottom: 4 }}>{label}</div>
      <div
        style={{
          fontSize: 13,
          fontWeight: strong ? 700 : 600,
          color: strong ? 'var(--ol-ink)' : 'var(--ol-ink-2)',
          overflowWrap: 'anywhere',
          lineHeight: 1.35,
        }}
      >
        {value}
      </div>
    </div>
  );
}

function formatPrefillScope(appMatcher: string, t: ReturnType<typeof useTranslation>['t']): string {
  const value = appMatcher.trim();
  if (!value || value === '*') return t('vocab.commonPhrases.globalScope');
  return value;
}

interface VocabChipProps {
  entry: DictionaryEntry;
  conflictDetails: VocabConflictDetail[];
  onRemove: () => void;
  onToggle: () => void;
}

function VocabChip({ entry, conflictDetails, onRemove, onToggle }: VocabChipProps) {
  const { t } = useTranslation();
  const enabled = entry.enabled;
  const pronunciationAliases = entry.pronunciationAliases ?? [];
  const wrongTranscripts = entry.wrongTranscripts ?? [];
  const appMatchers = entry.appMatchers ?? [];
  const conflictSources = Array.from(new Set(conflictDetails.map(detail => detail.source)));
  const summary = [
    pronunciationAliases.length > 0 ? t('vocab.commonPhrases.summaryPronunciation', { values: pronunciationAliases.join(' / ') }) : '',
    wrongTranscripts.length > 0 ? t('vocab.commonPhrases.summaryWrongTranscript', { values: wrongTranscripts.join(' / ') }) : '',
    appMatchers.length > 0 ? t('vocab.commonPhrases.summaryApp', { values: appMatchers.join(' / ') }) : '',
    entry.priority === 'high' ? t('vocab.commonPhrases.summaryHighPriority') : '',
    conflictSources.length > 0 ? t('vocab.commonPhrases.summaryConflict', { values: conflictSources.join(' / ') }) : '',
  ].filter(Boolean).join('\n');
  return (
    <div
      style={{
        // 父 flex 容器 minHeight: 80 会让 flex item 在 align-self 默认 stretch 下被拉到
        // 80px 高，chip borderRadius: 999 把高度变大渲染成"超大椭圆"。alignSelf:flex-start
        // 阻止拉伸，chip 始终保持 content 高度。
        alignSelf: 'flex-start',
        maxWidth: conflictDetails.length > 0 ? 360 : undefined,
        animation: 'ol-chip-in 0.22s var(--ol-motion-spring)',
      }}
    >
      <span
        title={summary || undefined}
        style={{
          display: 'inline-flex', alignItems: 'center', gap: 6,
          padding: '5px 10px 5px 12px',
          borderRadius: 999,
          border: conflictDetails.length > 0 ? '0.5px solid rgba(239,68,68,0.36)' : '0.5px solid var(--ol-line-strong)',
          background: enabled ? (entry.hits > 0 ? 'var(--ol-blue-soft)' : 'var(--ol-surface)') : 'var(--ol-surface-2)',
          opacity: enabled ? 1 : 0.55,
          fontSize: 12, color: 'var(--ol-ink)',
          fontFamily: 'var(--ol-font-mono)',
          transition: 'background 0.16s var(--ol-motion-quick), opacity 0.18s var(--ol-motion-soft), border-color 0.16s var(--ol-motion-quick)',
        }}
      >
        <button
          onClick={onToggle}
          title={enabled ? t('vocab.tipDisabled') : t('vocab.tipEnabled')}
          style={{ background: 'transparent', border: 0, padding: 0, color: 'inherit', fontFamily: 'inherit', cursor: 'default' }}
        >
          {entry.phrase}
        </button>
        {entry.priority === 'high' && (
          <span style={{ fontSize: 10, fontFamily: 'var(--ol-font-sans)', color: 'var(--ol-accent-text)', fontWeight: 700 }}>{t('vocab.commonPhrases.highBadge')}</span>
        )}
        {conflictSources.length > 0 && (
          <span style={{ fontSize: 10, fontFamily: 'var(--ol-font-sans)', color: 'var(--ol-err)', fontWeight: 700 }}>{t('vocab.commonPhrases.conflictBadge')}</span>
        )}
        {(pronunciationAliases.length > 0 || wrongTranscripts.length > 0 || appMatchers.length > 0) && (
          <span style={{ fontSize: 10, fontFamily: 'var(--ol-font-sans)', color: 'var(--ol-ink-4)' }}>
            {[
              pronunciationAliases.length > 0 ? t('vocab.commonPhrases.countPronunciation', { count: pronunciationAliases.length }) : '',
              wrongTranscripts.length > 0 ? t('vocab.commonPhrases.countWrongTranscript', { count: wrongTranscripts.length }) : '',
              appMatchers.length > 0 ? t('vocab.commonPhrases.countApp', { count: appMatchers.length }) : '',
            ].filter(Boolean).join(' · ')}
          </span>
        )}
        <span
          style={{
            minWidth: 18, height: 18, padding: '0 5px',
            borderRadius: 999, fontSize: 10, fontWeight: 600, fontVariantNumeric: 'tabular-nums',
            display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
            background: entry.hits > 0 && enabled ? 'var(--ol-blue)' : 'var(--ol-line-soft)',
            color: entry.hits > 0 && enabled ? 'var(--ol-white)' : 'var(--ol-ink-4)',
            fontFamily: 'var(--ol-font-sans)',
          }}
        >{entry.hits}</span>
        <button
          onClick={onRemove}
          aria-label={t('vocab.removeAria')}
          style={{
            width: 14, height: 14, padding: 0, border: 0, borderRadius: 999,
            background: 'transparent', color: 'var(--ol-ink-4)',
            display: 'inline-flex', alignItems: 'center', justifyContent: 'center', cursor: 'default',
          }}
        >
          <svg width="8" height="8" viewBox="0 0 8 8"><path d="M1 1l6 6M7 1l-6 6" stroke="currentColor" strokeWidth="1.4" /></svg>
        </button>
      </span>
      {conflictDetails.length > 0 && (
        <div
          style={{
            marginTop: 6,
            border: '0.5px solid rgba(239,68,68,0.28)',
            borderRadius: 'var(--ol-r-md)',
            background: 'rgba(239,68,68,0.06)',
            padding: '8px 9px',
            fontFamily: 'var(--ol-font-sans)',
            color: 'var(--ol-ink-2)',
            fontSize: 11.5,
            lineHeight: 1.45,
          }}
        >
          {conflictDetails.slice(0, 2).map(detail => (
            <div key={`${detail.source}:${detail.phrases.join('/')}`} style={{ marginBottom: 5 }}>
              {t('vocab.commonPhrases.conflictLine', {
                source: detail.source,
                phrases: detail.phrases.join(' / '),
                scope: formatConflictScope(detail, t),
              })}
            </div>
          ))}
          {conflictDetails.length > 2 && (
            <div style={{ color: 'var(--ol-ink-4)', marginBottom: 5 }}>
              {t('vocab.commonPhrases.conflictMore', { count: conflictDetails.length - 2 })}
            </div>
          )}
          <div style={{ display: 'flex', gap: 6, alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap' }}>
            <span style={{ color: 'var(--ol-ink-4)' }}>{t('vocab.commonPhrases.conflictAdvice')}</span>
            {enabled && (
              <button
                onClick={onToggle}
                style={{ border: '0.5px solid rgba(239,68,68,0.28)', borderRadius: 7, background: 'var(--ol-surface)', color: 'var(--ol-err)', padding: '4px 7px', fontSize: 11.5, fontFamily: 'inherit', cursor: 'default' }}
              >
                {t('vocab.commonPhrases.disableThis')}
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

function formatConflictScope(detail: VocabConflictDetail, t: ReturnType<typeof useTranslation>['t']): string {
  if (detail.scope.global || detail.scope.appMatchers.length === 0) {
    return t('vocab.commonPhrases.globalScope');
  }
  return detail.scope.appMatchers.join(' / ');
}
