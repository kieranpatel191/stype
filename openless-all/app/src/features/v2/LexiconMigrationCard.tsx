import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { exportVocabToFile, importVocabFromFile } from '../../lib/ipc';
import { Btn, Card } from '../../pages/_atoms';
import { SettingRow, Toggle } from '../../pages/settings/shared';
import { useHotkeySettings } from '../../state/HotkeySettingsContext';

interface LexiconMigrationCardProps {
  onImported: () => void | Promise<void>;
}

export function LexiconMigrationCard({ onImported }: LexiconMigrationCardProps) {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [busy, setBusy] = useState<'import' | 'rime' | 'csv' | null>(null);
  const [banner, setBanner] = useState<{ tone: 'ok' | 'err'; text: string } | null>(null);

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
          <SettingRow
            label={t('v2.lexicon.radarLabel')}
            desc={t('v2.lexicon.radarDesc')}
          >
            <Toggle
              on={prefs.workspaceSymbolRadarEnabled ?? true}
              onToggle={next => void updatePrefs({ ...prefs, workspaceSymbolRadarEnabled: next })}
            />
          </SettingRow>
        </div>
      )}
    </Card>
  );
}
