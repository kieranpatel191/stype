import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { getV2StorageHealth } from '../../lib/ipc';
import type { PrivacyAirGapConfig, StorageHealthStats } from '../../lib/types';
import { Btn, Card, Pill } from '../../pages/_atoms';
import { SettingRow, Toggle, inputStyle } from '../../pages/settings/shared';
import { useHotkeySettings } from '../../state/HotkeySettingsContext';

const DEFAULT_PROTECTED_PATTERNS = [
  'com.1password',
  '1password',
  'com.bitwarden',
  'bitwarden',
  'com.apple.keychainaccess',
  'keepassxc',
];

export function PrivacyAirGapSection() {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [patternDraft, setPatternDraft] = useState('');
  const [autoEnterDraft, setAutoEnterDraft] = useState<string | null>(null);
  const [health, setHealth] = useState<StorageHealthStats | null>(null);
  const [mcpCopied, setMcpCopied] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void getV2StorageHealth()
      .then(stats => {
        if (!cancelled) setHealth(stats);
      })
      .catch(err => console.warn('[v2] storage health query failed', err));
    return () => {
      cancelled = true;
    };
  }, []);

  if (!prefs) return null;

  const airGap: PrivacyAirGapConfig = prefs.privacyAirGap ?? {
    enabled: false,
    protectedAppPatterns: DEFAULT_PROTECTED_PATTERNS,
    blockCloudAsr: true,
    blockCloudLlm: true,
  };

  const updateAirGap = (patch: Partial<PrivacyAirGapConfig>) => {
    void updatePrefs({
      ...prefs,
      privacyAirGap: {
        ...airGap,
        ...patch,
      },
    });
  };

  const addProtectedPattern = () => {
    const clean = patternDraft.trim().toLowerCase();
    if (!clean) return;
    if (!airGap.protectedAppPatterns.includes(clean)) {
      updateAirGap({
        protectedAppPatterns: [...airGap.protectedAppPatterns, clean],
      });
    }
    setPatternDraft('');
  };

  const removeProtectedPattern = (target: string) => {
    updateAirGap({
      protectedAppPatterns: airGap.protectedAppPatterns.filter(p => p !== target),
    });
  };

  const effectiveAutoEnter = autoEnterDraft ?? (prefs.autoSendEnterApps ?? []).join(', ');
  const commitAutoEnter = () => {
    if (autoEnterDraft === null) return;
    const apps = autoEnterDraft
      .split(/[,，]/)
      .map(s => s.trim())
      .filter(Boolean);
    setAutoEnterDraft(null);
    void updatePrefs({ ...prefs, autoSendEnterApps: apps });
  };

  const handleCopyMcpConfig = async () => {
    const snippet = JSON.stringify(
      {
        mcpServers: {
          'stype-voice': {
            command: '/Applications/Stype.app/Contents/MacOS/openless',
            args: ['--mcp-server'],
          },
        },
      },
      null,
      2,
    );
    await navigator.clipboard.writeText(snippet);
    setMcpCopied(true);
    window.setTimeout(() => setMcpCopied(false), 2400);
  };

  return (
    <Card>
      <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>
        {t('v2.airGap.sectionTitle')}
      </div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginBottom: 10 }}>
        {t('v2.airGap.sectionDesc')}
      </div>

      <SettingRow
        label={t('v2.airGap.inlineMetaLabel')}
        desc={t('v2.airGap.inlineMetaDesc')}
      >
        <Toggle
          on={prefs.inlineMetaCommandsEnabled ?? true}
          onToggle={next => void updatePrefs({ ...prefs, inlineMetaCommandsEnabled: next })}
        />
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.truthLockLabel')}
        desc={t('v2.airGap.truthLockDesc')}
      >
        <Toggle
          on={prefs.semanticTruthLockEnabled ?? true}
          onToggle={next => void updatePrefs({ ...prefs, semanticTruthLockEnabled: next })}
        />
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.audioVaultLabel')}
        desc={t('v2.airGap.audioVaultDesc')}
      >
        <Toggle
          on={prefs.audioVaultEnabled ?? true}
          onToggle={next => void updatePrefs({ ...prefs, audioVaultEnabled: next })}
        />
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.warmHoldLabel')}
        desc={t('v2.airGap.warmHoldDesc')}
      >
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontVariantNumeric: 'tabular-nums' }}>
          <input
            type="range"
            min={0}
            max={60}
            step={5}
            value={prefs.warmStreamHoldSecs ?? 15}
            onChange={e => void updatePrefs({ ...prefs, warmStreamHoldSecs: Number(e.target.value) })}
            style={{ width: 120 }}
          />
          <span style={{ fontSize: 12, color: 'var(--ol-ink-2)', minWidth: 42, textAlign: 'right' }}>
            {t('v2.airGap.warmHoldValue', { secs: prefs.warmStreamHoldSecs ?? 15 })}
          </span>
        </div>
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.autoEnterLabel')}
        desc={t('v2.airGap.autoEnterDesc')}
      >
        <input
          value={effectiveAutoEnter}
          onChange={e => setAutoEnterDraft(e.target.value)}
          onBlur={commitAutoEnter}
          placeholder={t('v2.airGap.autoEnterPlaceholder')}
          style={{ ...inputStyle, width: 220 }}
        />
      </SettingRow>

      <div style={{ marginTop: 10, paddingTop: 10, borderTop: '0.5px solid var(--ol-line-soft)' }}>
        <SettingRow
          label={t('v2.airGap.enableLabel')}
          desc={t('v2.airGap.enableDesc')}
        >
          <Toggle
            on={airGap.enabled}
            onToggle={next => updateAirGap({ enabled: next })}
          />
        </SettingRow>

        {airGap.enabled && (
          <div style={{ marginTop: 6, padding: '10px 12px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'grid', gap: 8 }}>
            <SettingRow label={t('v2.airGap.blockCloudAsrLabel')}>
              <Toggle
                on={airGap.blockCloudAsr}
                onToggle={next => updateAirGap({ blockCloudAsr: next })}
              />
            </SettingRow>
            <SettingRow label={t('v2.airGap.blockCloudLlmLabel')}>
              <Toggle
                on={airGap.blockCloudLlm}
                onToggle={next => updateAirGap({ blockCloudLlm: next })}
              />
            </SettingRow>
            <div style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--ol-ink-2)' }}>
              {t('v2.airGap.protectedAppsLabel')}
            </div>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
              {airGap.protectedAppPatterns.map(pat => (
                <span
                  key={pat}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 5,
                    padding: '3px 8px',
                    borderRadius: 999,
                    background: 'var(--ol-surface)',
                    border: '0.5px solid var(--ol-line-strong)',
                    fontSize: 11.5,
                    color: 'var(--ol-ink-2)',
                  }}
                >
                  {pat}
                  <button
                    type="button"
                    onClick={() => removeProtectedPattern(pat)}
                    style={{
                      border: 0,
                      background: 'transparent',
                      color: 'var(--ol-ink-4)',
                      cursor: 'pointer',
                      padding: 0,
                      lineHeight: 1,
                    }}
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
            <div style={{ display: 'flex', gap: 6 }}>
              <input
                value={patternDraft}
                onChange={e => setPatternDraft(e.target.value)}
                onKeyDown={e => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    addProtectedPattern();
                  }
                }}
                placeholder={t('v2.airGap.protectedAppsPlaceholder')}
                style={{ ...inputStyle, flex: 1 }}
              />
              <Btn variant="ghost" size="sm" onClick={addProtectedPattern}>
                {t('v2.airGap.addBtn')}
              </Btn>
            </div>
          </div>
        )}
      </div>

      {health && (
        <div style={{ marginTop: 10, paddingTop: 10, borderTop: '0.5px solid var(--ol-line-soft)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap', fontVariantNumeric: 'tabular-nums' }}>
          <span style={{ fontSize: 12, fontWeight: 500, color: 'var(--ol-ink-2)' }}>
            {t('v2.airGap.storageHealthLabel')}
          </span>
          <Pill size="sm" tone="outline">
            {t('v2.airGap.storageHealthValue', {
              version: health.schemaVersion,
              history: health.historyCount,
              lexicon: health.lexiconCount,
              traces: health.traceCount,
              audio: health.audioVaultCount,
            })}
          </Pill>
        </div>
      )}

      <div style={{ marginTop: 10, paddingTop: 10, borderTop: '0.5px solid var(--ol-line-soft)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
        <div style={{ flex: 1, minWidth: 200 }}>
          <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>
            {t('v2.airGap.mcpTitle')}
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 2, lineHeight: 1.5 }}>
            {t('v2.airGap.mcpDesc')}
          </div>
        </div>
        <Btn variant="ghost" size="sm" icon="copy" onClick={() => void handleCopyMcpConfig()}>
          {mcpCopied ? t('v2.airGap.mcpCopied') : t('v2.airGap.mcpCopyBtn')}
        </Btn>
      </div>
    </Card>
  );
}
