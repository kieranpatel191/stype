import { useEffect, useMemo, useState, type CSSProperties, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  createSnippet,
  deleteSnippet,
  getSettings,
  insertSnippet,
  insertText,
  listSnippets,
  matchSnippetTrigger,
  saveSnippet,
  setSettings,
  setSnippetEnabled,
} from '../lib/ipc';
import type { InsertStatus, Snippet, SnippetDraft, SnippetMatch, UserPreferences } from '../lib/types';
import { Btn, Card, PageHeader, Pill } from './_atoms';

function emptyDraft(): Snippet {
  return {
    id: '',
    name: '',
    triggerPhrases: [],
    body: '',
    appMatchers: [],
    enabled: true,
    requiresConfirmation: false,
    createdAt: '',
    updatedAt: '',
  };
}

function splitDraftValues(value: string): string[] {
  return Array.from(new Set(value.split(/[,\n，]/).map(item => item.trim()).filter(Boolean)));
}

function joinDraftValues(values: string[]): string {
  return values.join('\n');
}

function compactDate(value: string): string {
  if (!value) return '';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleString(undefined, { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
}

interface SnippetsProps {
  prefillDraft?: SnippetDraft | null;
  onPrefillConsumed?: () => void;
}

export function Snippets({ prefillDraft, onPrefillConsumed }: SnippetsProps = {}) {
  const { t } = useTranslation();
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  const [draft, setDraft] = useState<Snippet>(emptyDraft);
  const [search, setSearch] = useState('');
  const [triggerDraft, setTriggerDraft] = useState('');
  const [appDraft, setAppDraft] = useState('');
  const [testInput, setTestInput] = useState('');
  const [testApp, setTestApp] = useState('');
  const [match, setMatch] = useState<SnippetMatch | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [prefs, setPrefs] = useState<UserPreferences | null>(null);

  const refresh = async () => {
    try {
      setError(null);
      const [data, nextPrefs] = await Promise.all([listSnippets(), getSettings()]);
      setSnippets(data);
      setPrefs(nextPrefs);
      if (!draft.id && data.length > 0) {
        selectSnippet(data[0]);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void refresh();
  }, []);

  useEffect(() => {
    if (!prefillDraft) return;
    const next: Snippet = {
      ...emptyDraft(),
      ...prefillDraft,
      enabled: true,
    };
    setDraft(next);
    setTriggerDraft(joinDraftValues(next.triggerPhrases));
    setAppDraft(joinDraftValues(next.appMatchers));
    setMatch(null);
    setNotice(t('snippets.prefillReady'));
    setError(null);
    onPrefillConsumed?.();
  }, [prefillDraft, onPrefillConsumed, t]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return snippets;
    return snippets.filter(snippet => {
      const haystack = [
        snippet.name,
        snippet.body,
        ...snippet.triggerPhrases,
        ...snippet.appMatchers,
      ].join('\n').toLowerCase();
      return haystack.includes(q);
    });
  }, [search, snippets]);

  const selectSnippet = (snippet: Snippet) => {
    setDraft(snippet);
    setTriggerDraft(joinDraftValues(snippet.triggerPhrases));
    setAppDraft(joinDraftValues(snippet.appMatchers));
    setMatch(null);
    setNotice(null);
    setError(null);
  };

  const createNew = () => {
    const next = emptyDraft();
    setDraft(next);
    setTriggerDraft('');
    setAppDraft('');
    setMatch(null);
    setNotice(null);
    setError(null);
  };

  const onSave = async () => {
    const next: Snippet = {
      ...draft,
      triggerPhrases: splitDraftValues(triggerDraft),
      appMatchers: splitDraftValues(appDraft),
    };
    if (!next.name.trim() || !next.body.trim()) {
      setError(t('snippets.validationRequired'));
      return;
    }
    try {
      setError(null);
      const saved = next.id
        ? await saveSnippet(next)
        : await createSnippet({
            name: next.name,
            triggerPhrases: next.triggerPhrases,
            body: next.body,
            appMatchers: next.appMatchers,
            requiresConfirmation: next.requiresConfirmation,
          });
      setDraft(saved);
      setTriggerDraft(joinDraftValues(saved.triggerPhrases));
      setAppDraft(joinDraftValues(saved.appMatchers));
      setSnippets(prev => next.id
        ? prev.map(item => item.id === saved.id ? saved : item)
        : [saved, ...prev]);
      setNotice(t('snippets.saved'));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onDelete = async () => {
    if (!draft.id) return;
    if (!window.confirm(t('snippets.deleteConfirm'))) return;
    try {
      await deleteSnippet(draft.id);
      const rest = snippets.filter(item => item.id !== draft.id);
      setSnippets(rest);
      if (rest[0]) selectSnippet(rest[0]);
      else createNew();
      setNotice(t('snippets.deleted'));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onToggleEnabled = async (enabled: boolean) => {
    if (!draft.id) {
      setDraft(current => ({ ...current, enabled }));
      return;
    }
    try {
      const updated = await setSnippetEnabled(draft.id, enabled);
      setDraft(updated);
      setSnippets(prev => prev.map(item => item.id === updated.id ? updated : item));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onToggleAfterDictation = async (enabled: boolean) => {
    if (!prefs) return;
    const previous = prefs;
    const next = { ...prefs, snippetsAfterDictationEnabled: enabled };
    setPrefs(next);
    try {
      await setSettings(next);
      setNotice(enabled ? t('snippets.afterDictationEnabled') : t('snippets.afterDictationDisabled'));
      setError(null);
    } catch (err) {
      setPrefs(previous);
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onTest = async () => {
    try {
      setError(null);
      const result = await matchSnippetTrigger(testInput, testApp || null);
      setMatch(result);
      setNotice(result ? t('snippets.testMatched', { name: result.snippet.name }) : t('snippets.testMissed'));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const onInsert = async (snippet?: Snippet) => {
    const target = snippet ?? match?.snippet ?? draft;
    const text = target.body;
    if (!text.trim()) return;
    try {
      const status: InsertStatus = target.id ? await insertSnippet(target.id) : await insertText(text);
      setNotice(t(`snippets.insertStatus.${status}`));
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
        if (!draft.body.trim()) return;
        event.preventDefault();
        void onInsert();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  });

  return (
    <div style={{ display: 'flex', flexDirection: 'column', minHeight: 0, flex: 1 }}>
      <PageHeader
        kicker="SNIPPETS"
        title={t('snippets.title')}
        desc={t('snippets.desc')}
        right={(
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap', justifyContent: 'flex-end' }}>
            <label style={{ ...toggleLabelStyle, marginBottom: 0 }}>
              <input
                type="checkbox"
                checked={prefs?.snippetsAfterDictationEnabled === true}
                disabled={!prefs}
                onChange={event => void onToggleAfterDictation(event.target.checked)}
              />
              {t('snippets.afterDictationToggle')}
            </label>
            <Btn variant="primary" icon="plus" onClick={createNew}>{t('snippets.new')}</Btn>
          </div>
        )}
      />

      {error && <Status tone="error">{error}</Status>}
      {notice && !error && <Status tone="ok">{notice}</Status>}

      <Card padding={0} style={{ flex: 1, minHeight: 0, overflow: 'hidden' }}>
        <div style={{ display: 'grid', gridTemplateColumns: 'minmax(220px, 31%) 1fr', minHeight: 0, height: '100%' }}>
          <aside style={{ borderRight: '0.5px solid var(--ol-line)', minHeight: 0, display: 'flex', flexDirection: 'column' }}>
            <div style={{ padding: 14, borderBottom: '0.5px solid var(--ol-line)' }}>
              <input
                value={search}
                onChange={event => setSearch(event.target.value)}
                placeholder={t('snippets.searchPlaceholder')}
                style={inputStyle}
              />
            </div>
            <div className="ol-thinscroll" style={{ overflow: 'auto', minHeight: 0, flex: 1, padding: 8 }}>
              {loading ? (
                <EmptyText>{t('common.loading')}</EmptyText>
              ) : filtered.length === 0 ? (
                <EmptyText>{t('snippets.empty')}</EmptyText>
              ) : (
                filtered.map(snippet => {
                  const active = snippet.id === draft.id;
                  return (
                    <div
                      key={snippet.id}
                      style={{
                        display: 'grid',
                        gridTemplateColumns: 'minmax(0, 1fr) auto',
                        alignItems: 'center',
                        gap: 6,
                        width: '100%',
                        border: 0,
                        borderRadius: 'var(--ol-r-md)',
                        padding: '6px 6px 6px 10px',
                        marginBottom: 3,
                        background: active ? 'var(--ol-line-soft)' : 'transparent',
                      }}
                    >
                      <button
                        type="button"
                        onClick={() => selectSnippet(snippet)}
                        style={{
                          minWidth: 0,
                          border: 0,
                          padding: '4px 0',
                          background: 'transparent',
                          textAlign: 'left',
                          fontFamily: 'inherit',
                          cursor: 'pointer',
                        }}
                      >
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                          <div style={{ flex: 1, minWidth: 0, fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                            {snippet.name}
                          </div>
                          <Pill tone={snippet.enabled ? 'ok' : 'outline'} size="sm">
                            {snippet.enabled ? t('snippets.enabled') : t('snippets.disabled')}
                          </Pill>
                        </div>
                        <div style={{ marginTop: 6, fontSize: 11.5, color: 'var(--ol-ink-4)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                          {snippet.triggerPhrases.join(' / ') || t('snippets.noTriggers')}
                        </div>
                      </button>
                      <Btn
                        size="sm"
                        variant="soft"
                        icon="copy"
                        onClick={() => void onInsert(snippet)}
                        disabled={!snippet.enabled || !snippet.body.trim()}
                      >
                        {t('snippets.insert')}
                      </Btn>
                    </div>
                  );
                })
              )}
            </div>
          </aside>

          <section className="ol-thinscroll" style={{ minHeight: 0, overflow: 'auto', padding: 18 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10, marginBottom: 16 }}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)' }}>
                  {draft.id ? t('snippets.editing') : t('snippets.creating')}
                </div>
                <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 3 }}>
                  {draft.updatedAt ? t('snippets.updatedAt', { value: compactDate(draft.updatedAt) }) : t('snippets.localOnly')}
                </div>
              </div>
              <label style={toggleLabelStyle}>
                <input
                  type="checkbox"
                  checked={draft.enabled}
                  onChange={event => void onToggleEnabled(event.target.checked)}
                />
                {t('snippets.enabled')}
              </label>
            </div>

            <Field label={t('snippets.name')}>
              <input
                value={draft.name}
                onChange={event => setDraft(current => ({ ...current, name: event.target.value }))}
                placeholder={t('snippets.namePlaceholder')}
                style={inputStyle}
              />
            </Field>

            <Field label={t('snippets.triggers')} hint={t('snippets.triggersHint')}>
              <textarea
                value={triggerDraft}
                onChange={event => setTriggerDraft(event.target.value)}
                placeholder={t('snippets.triggersPlaceholder')}
                style={textareaStyle(74)}
              />
            </Field>

            <Field label={t('snippets.body')}>
              <textarea
                value={draft.body}
                onChange={event => setDraft(current => ({ ...current, body: event.target.value }))}
                placeholder={t('snippets.bodyPlaceholder')}
                style={textareaStyle(156)}
              />
            </Field>

            <Field label={t('snippets.apps')} hint={t('snippets.appsHint')}>
              <textarea
                value={appDraft}
                onChange={event => setAppDraft(event.target.value)}
                placeholder={t('snippets.appsPlaceholder')}
                style={textareaStyle(62)}
              />
            </Field>

            <label style={{ ...toggleLabelStyle, marginBottom: 18 }}>
              <input
                type="checkbox"
                checked={draft.requiresConfirmation}
                onChange={event => setDraft(current => ({ ...current, requiresConfirmation: event.target.checked }))}
              />
              {t('snippets.requiresConfirmation')}
            </label>

            <div style={{ display: 'flex', gap: 8, marginBottom: 24 }}>
              <Btn variant="primary" icon="check" onClick={() => void onSave()}>{t('snippets.save')}</Btn>
              <Btn variant="soft" icon="copy" onClick={() => void onInsert()} disabled={!draft.body.trim()}>{t('snippets.insert')}</Btn>
              <Btn variant="ghost" icon="trash" onClick={() => void onDelete()} disabled={!draft.id}>{t('common.delete')}</Btn>
            </div>

            <div style={{ borderTop: '0.5px solid var(--ol-line)', paddingTop: 18 }}>
              <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)', marginBottom: 10 }}>
                {t('snippets.testTitle')}
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: '1fr minmax(140px, 24%) auto', gap: 8, alignItems: 'start' }}>
                <textarea
                  value={testInput}
                  onChange={event => setTestInput(event.target.value)}
                  placeholder={t('snippets.testPlaceholder')}
                  style={textareaStyle(66)}
                />
                <input
                  value={testApp}
                  onChange={event => setTestApp(event.target.value)}
                  placeholder={t('snippets.testAppPlaceholder')}
                  style={inputStyle}
                />
                <Btn variant="blue" onClick={() => void onTest()}>{t('snippets.test')}</Btn>
              </div>
              {match && (
                <div style={{ marginTop: 10, display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <Pill tone="blue">{match.snippet.name}</Pill>
                  <Pill tone={match.requiresConfirmation ? 'outline' : 'ok'}>
                    {match.requiresConfirmation ? t('snippets.confirmNeeded') : t('snippets.directExpand')}
                  </Pill>
                  <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)' }}>
                    {t('snippets.triggeredBy', { value: match.triggerPhrase })}
                  </span>
                </div>
              )}
            </div>
          </section>
        </div>
      </Card>
    </div>
  );
}

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label style={{ display: 'block', marginBottom: 14 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', gap: 12, marginBottom: 6 }}>
        <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink-2)' }}>{label}</span>
        {hint && <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{hint}</span>}
      </div>
      {children}
    </label>
  );
}

function EmptyText({ children }: { children: ReactNode }) {
  return (
    <div style={{ padding: 18, fontSize: 12, color: 'var(--ol-ink-4)', textAlign: 'center' }}>
      {children}
    </div>
  );
}

function Status({ tone, children }: { tone: 'ok' | 'error'; children: ReactNode }) {
  return (
    <div
      style={{
        marginTop: -10,
        marginBottom: 14,
        padding: '8px 10px',
        borderRadius: 'var(--ol-r-md)',
        fontSize: 12,
        color: tone === 'ok' ? 'var(--ol-ok)' : 'var(--ol-err)',
        background: tone === 'ok' ? 'var(--ol-ok-soft)' : 'rgba(220,38,38,0.08)',
      }}
    >
      {children}
    </div>
  );
}

const inputStyle: CSSProperties = {
  width: '100%',
  minWidth: 0,
  boxSizing: 'border-box',
  border: '0.5px solid var(--ol-line-strong)',
  borderRadius: 'var(--ol-r-md)',
  background: 'var(--ol-surface)',
  padding: '8px 10px',
  fontFamily: 'inherit',
  fontSize: 12.5,
  color: 'var(--ol-ink)',
  outline: 'none',
};

function textareaStyle(minHeight: number): CSSProperties {
  return {
    ...inputStyle,
    minHeight,
    resize: 'vertical',
    lineHeight: 1.55,
  };
}

const toggleLabelStyle: CSSProperties = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 7,
  fontSize: 12,
  color: 'var(--ol-ink-2)',
  userSelect: 'none',
};
