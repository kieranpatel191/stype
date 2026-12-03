import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  exportVocabToFile,
  importDiscoveredLexiconSource,
  importVocabFromFile,
  inspectWorkspaceSymbolRadar,
  scanLocalLexiconSources,
  testPhoneticLexicon,
} from '../../lib/ipc';
import type {
  DiscoveredLexiconSource,
  PhoneticLexiconTestResult,
  WorkspaceRadarInspection,
} from '../../lib/types';
import { Btn, Card } from '../../pages/_atoms';
import { SettingRow, Toggle, inputStyle } from '../../pages/settings/shared';
import { useHotkeySettings } from '../../state/HotkeySettingsContext';

interface LexiconMigrationCardProps {
  onImported: () => void | Promise<void>;
}

export function LexiconMigrationCard({ onImported }: LexiconMigrationCardProps) {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [busy, setBusy] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: 'ok' | 'err'; text: string } | null>(null);
  const [discovered, setDiscovered] = useState<DiscoveredLexiconSource[]>([]);
  const [importedIds, setImportedIds] = useState<string[]>([]);
  const [radar, setRadar] = useState<WorkspaceRadarInspection | null>(null);
  const [rootDraft, setRootDraft] = useState('');
  const [testSample, setTestSample] = useState('');
  const [testRes, setTestRes] = useState<PhoneticLexiconTestResult | null>(null);

  const loadDiscovered = async () => {
    try {
      setDiscovered(await scanLocalLexiconSources());
    } catch {
      // ignore
    }
  };

  const loadRadar = async () => {
    try {
      setRadar(await inspectWorkspaceSymbolRadar());
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    void loadDiscovered();
  }, []);

  useEffect(() => {
    void loadRadar();
  }, [prefs?.workspaceSymbolRadarEnabled, prefs?.workspaceSymbolRoots?.length]);

  const handleImportDiscovered = async (src: DiscoveredLexiconSource) => {
    setBusy(`disc:${src.id}`);
    setBanner(null);
    try {
      const res = await importDiscoveredLexiconSource(src.id);
      setImportedIds(prev => (prev.includes(src.id) ? prev : [...prev, src.id]));
      setBanner({
        tone: 'ok',
        text: t('v2.lexicon.importResult', {
          format: res.detectedFormat,
          parsed: res.parsedCount,
          added: res.addedCount,
          skipped: res.skippedDuplicates,
        }),
      });
      await onImported();
    } catch (err) {
      setBanner({
        tone: 'err',
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(null);
    }
  };

  const handleImport = async () => {
    setBusy('import');
    setBanner(null);
    try {
      const res = await importVocabFromFile();
      if (!res) return;
      setBanner({
        tone: 'ok',
        text: t('v2.lexicon.importResult', {
          format: res.detectedFormat,
          parsed: res.parsedCount,
          added: res.addedCount,
          skipped: res.skippedDuplicates,
        }),
      });
      await onImported();
    } catch (err) {
      setBanner({
        tone: 'err',
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(null);
    }
  };

  const handleExport = async (format: 'rime' | 'csv') => {
    setBusy(format);
    setBanner(null);
    try {
      const res = await exportVocabToFile(format);
      if (!res) return;
      setBanner({
        tone: 'ok',
        text: t('v2.lexicon.exportResult', {
          count: res.count,
          path: res.path,
        }),
      });
    } catch (err) {
      setBanner({
        tone: 'err',
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card style={{ marginBottom: 12 }}>
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
        <div style={{ minWidth: 220, flex: 1 }}>
          <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)', marginBottom: 3 }}>
            {t('v2.lexicon.cardTitle')}
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.55 }}>
            {t('v2.lexicon.cardDesc')}
          </div>
        </div>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <Btn
            variant="primary"
            size="sm"
            icon="plus"
            disabled={busy !== null}
            onClick={() => void handleImport()}
          >
            {busy === 'import' ? t('v2.lexicon.importing') : t('v2.lexicon.importBtn')}
          </Btn>
          <Btn
            variant="ghost"
            size="sm"
            icon="archive"
            disabled={busy !== null}
            onClick={() => void handleExport('rime')}
          >
            {t('v2.lexicon.exportRimeBtn')}
          </Btn>
          <Btn
            variant="ghost"
            size="sm"
            icon="doc"
            disabled={busy !== null}
            onClick={() => void handleExport('csv')}
          >
            {t('v2.lexicon.exportCsvBtn')}
          </Btn>
        </div>
      </div>

      {banner && (
        <div
          style={{
            marginTop: 10,
            padding: '8px 11px',
            borderRadius: 'var(--ol-r-sm)',
            background: banner.tone === 'ok' ? 'var(--ol-ok-soft)' : 'rgba(220, 38, 38, 0.10)',
            color: banner.tone === 'ok' ? 'var(--ol-ok)' : 'var(--ol-err)',
            fontSize: 12,
            fontVariantNumeric: 'tabular-nums',
          }}
        >
          {banner.text}
        </div>
      )}

      {discovered.length > 0 && (
        <div
          style={{
            marginTop: 10,
            padding: '10px 12px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-surface-2)',
            border: '0.5px solid var(--ol-line)',
            display: 'grid',
            gap: 8,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>
              {t('v2.lexicon.discoveredTitle')}
            </span>
            <Btn size="sm" variant="ghost" icon="refresh" onClick={() => void loadDiscovered()}>
              {t('v2.lexicon.discoveredRescanBtn')}
            </Btn>
          </div>

          <div style={{ display: 'grid', gap: 7 }}>
            {discovered.map(src => {
              const done = importedIds.includes(src.id);
              const isBusy = busy === `disc:${src.id}`;
              const displayTitle =
                src.kind === 'macosSystem'
                  ? t('v2.lexicon.sourceKindMacos')
                  : src.kind === 'rimeUser'
                    ? t('v2.lexicon.sourceKindRime')
                    : src.title;
              return (
                <div
                  key={src.id}
                  style={{
                    padding: '8px 10px',
                    borderRadius: 'var(--ol-r-sm)',
                    background: 'var(--ol-surface)',
                    border: '0.5px solid var(--ol-line)',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: 10,
                    flexWrap: 'wrap',
                  }}
                >
                  <div style={{ minWidth: 200, flex: 1, display: 'grid', gap: 3 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 7, flexWrap: 'wrap' }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>
                        {displayTitle}
                      </span>
                      <span
                        style={{
                          padding: '1px 7px',
                          borderRadius: 999,
                          background: 'var(--ol-blue-soft)',
                          color: 'var(--ol-accent-text)',
                          fontSize: 10.5,
                          fontWeight: 600,
                          fontVariantNumeric: 'tabular-nums',
                        }}
                      >
                        {t('v2.lexicon.discoveredCount', { count: src.estimatedCount })}
                      </span>
                      <span style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', fontFamily: 'var(--ol-font-mono)' }}>
                        {src.pathLabel}
                      </span>
                    </div>
                    {src.samplePhrases.length > 0 && (
                      <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
                        {src.samplePhrases.slice(0, 5).map(sample => (
                          <span
                            key={sample}
                            style={{
                              padding: '1px 6px',
                              borderRadius: 5,
                              background: 'var(--ol-surface-2)',
                              fontSize: 11,
                              color: 'var(--ol-ink-3)',
                            }}
                          >
                            {sample}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>

                  <Btn
                    size="sm"
                    variant={done ? 'ghost' : 'primary'}
                    disabled={busy !== null}
                    onClick={() => void handleImportDiscovered(src)}
                  >
                    {isBusy
                      ? t('v2.lexicon.importing')
                      : done
                        ? t('v2.lexicon.importedTag')
                        : t('v2.lexicon.importDiscoveredBtn')}
                  </Btn>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {prefs && (
        <div style={{ marginTop: 8, borderTop: '0.5px solid var(--ol-line-soft)', paddingTop: 6 }}>
          <SettingRow
            label={t('v2.lexicon.phoneticLabel')}
            desc={t('v2.lexicon.phoneticDesc')}
          >
            <Toggle
              on={prefs.phoneticLexiconEnabled ?? true}
              onToggle={next => void updatePrefs({ ...prefs, phoneticLexiconEnabled: next })}
            />
          </SettingRow>
          {(prefs.phoneticLexiconEnabled ?? true) && (
            <SettingRow label={t('v2.omniHub.phoneticFuzzyToggle')}>
              <Toggle
                on={prefs.phoneticFuzzyEnabled ?? true}
                onToggle={next => void updatePrefs({ ...prefs, phoneticFuzzyEnabled: next })}
              />
            </SettingRow>
          )}
          <SettingRow
            label={t('v2.lexicon.radarLabel')}
            desc={t('v2.lexicon.radarDesc')}
          >
            <Toggle
              on={prefs.workspaceSymbolRadarEnabled ?? true}
              onToggle={next => void updatePrefs({ ...prefs, workspaceSymbolRadarEnabled: next })}
            />
          </SettingRow>

          {/* Live Workspace Symbol Radar Inspector & Root Pinner */}
          {(prefs.workspaceSymbolRadarEnabled ?? true) && (
            <div style={{ marginTop: 8, padding: '10px 12px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'grid', gap: 8 }}>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                <span style={{ fontSize: 11.5, color: 'var(--ol-ink-2)', fontFamily: 'var(--ol-font-mono)' }}>
                  {radar?.activeRoot
                    ? t('v2.omniHub.radarDetectedRoot', { root: radar.activeRoot })
                    : t('v2.omniHub.radarNoRoot')}
                </span>
                <Btn size="sm" variant="ghost" icon="refresh" onClick={() => void loadRadar()}>
                  {t('v2.omniHub.radarRefreshBtn')}
                </Btn>
              </div>
              {(radar?.symbols.length ?? 0) > 0 && (
                <div style={{ display: 'flex', gap: 5, flexWrap: 'wrap' }}>
                  {radar!.symbols.slice(0, 14).map(sym => (
                    <span
                      key={sym}
                      style={{
                        padding: '2px 7px',
                        borderRadius: 5,
                        background: 'var(--ol-surface)',
                        border: '0.5px solid var(--ol-line)',
                        fontSize: 11,
                        fontFamily: 'var(--ol-font-mono)',
                        color: 'var(--ol-ink-2)',
                      }}
                    >
                      {sym}
                    </span>
                  ))}
                </div>
              )}
              {(prefs.workspaceSymbolRoots ?? []).length > 0 && (
                <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                  {(prefs.workspaceSymbolRoots ?? []).map(r => (
                    <span
                      key={r}
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 5,
                        padding: '2px 8px',
                        borderRadius: 999,
                        background: 'var(--ol-surface)',
                        border: '0.5px solid var(--ol-line-strong)',
                        fontSize: 11,
                        fontFamily: 'var(--ol-font-mono)',
                        color: 'var(--ol-ink-2)',
                      }}
                    >
                      {r}
                      <button
                        type="button"
                        onClick={() =>
                          void updatePrefs({
                            ...prefs,
                            workspaceSymbolRoots: (prefs.workspaceSymbolRoots ?? []).filter(x => x !== r),
                          })
                        }
                        style={{ border: 0, background: 'transparent', cursor: 'pointer', color: 'var(--ol-ink-4)', padding: 0 }}
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              )}
              <div style={{ display: 'flex', gap: 6 }}>
                <input
                  value={rootDraft}
                  onChange={e => setRootDraft(e.target.value)}
                  placeholder={t('v2.omniHub.radarAddRootPlaceholder')}
                  style={{ ...inputStyle, flex: 1 }}
                />
                <Btn
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    const clean = rootDraft.trim();
                    if (!clean) return;
                    const existing = prefs.workspaceSymbolRoots ?? [];
                    if (!existing.includes(clean)) {
                      void updatePrefs({ ...prefs, workspaceSymbolRoots: [...existing, clean] });
                    }
                    setRootDraft('');
                  }}
                >
                  {t('v2.omniHub.radarAddRootBtn')}
                </Btn>
              </div>
            </div>
          )}

          {/* Live Phonetic & Personal Dictionary Sandbox */}
          <div style={{ marginTop: 8, display: 'grid', gap: 6 }}>
            <div style={{ display: 'flex', gap: 6 }}>
              <input
                value={testSample}
                onChange={e => setTestSample(e.target.value)}
                placeholder={t('v2.omniHub.phoneticTestPlaceholder')}
                style={{ ...inputStyle, flex: 1 }}
              />
              <Btn
                size="sm"
                variant="ghost"
                onClick={async () => {
                  if (!testSample.trim()) return;
                  setTestRes(await testPhoneticLexicon(testSample));
                }}
              >
                {t('v2.omniHub.phoneticTestBtn')}
              </Btn>
            </div>
            {testRes && (
              <div style={{ padding: '7px 10px', borderRadius: 'var(--ol-r-sm)', background: 'var(--ol-surface-2)', fontSize: 12, color: 'var(--ol-ink)' }}>
                <span>{testRes.outputText}</span>
                {testRes.hits.length > 0 && (
                  <span style={{ marginLeft: 8, fontSize: 11, color: 'var(--ol-ok)', fontFamily: 'var(--ol-font-mono)' }}>
                    ({testRes.hits.map(h => `${h.from} → ${h.to}`).join(', ')})
                  </span>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </Card>
  );
}
