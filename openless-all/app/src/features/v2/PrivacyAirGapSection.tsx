import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  getV2StorageHealth,
  listRunningHostApps,
  setSceneRecognitionMode,
} from '../../lib/ipc';
import { listLocalAsrModels } from '../../lib/localAsr';
import type {
  PrivacyAirGapConfig,
  RunningHostApp,
  SceneRecognitionMode,
  StorageHealthStats,
  TruthLockPolicy,
} from '../../lib/types';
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
  const [hostApps, setHostApps] = useState<RunningHostApp[]>([]);
  const [localModelReady, setLocalModelReady] = useState<boolean | null>(null);
  const [mcpCopied, setMcpCopied] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void Promise.allSettled([
      getV2StorageHealth(),
      listRunningHostApps(),
      listLocalAsrModels(),
    ]).then(([healthRes, appsRes, modelsRes]) => {
      if (cancelled) return;
      if (healthRes.status === 'fulfilled') setHealth(healthRes.value);
      if (appsRes.status === 'fulfilled') setHostApps(appsRes.value);
      if (modelsRes.status === 'fulfilled') {
        setLocalModelReady(modelsRes.value.some(m => m.isDownloaded));
      }
    });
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
        label={t('v2.airGap.ambientHostLabel')}
        desc={t('v2.airGap.ambientHostDesc')}
      >
        <Toggle
          on={prefs.ambientHostAdaptationEnabled ?? true}
          onToggle={next => void updatePrefs({ ...prefs, ambientHostAdaptationEnabled: next })}
        />
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.expertRouterLabel')}
        desc={t('v2.airGap.expertRouterDesc')}
      >
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 8, background: 'var(--ol-line-soft)', gap: 2 }}>
          {([
            ['auto', t('v2.airGap.expertModeAuto')],
            ['suggest', t('v2.airGap.expertModeSuggest')],
            ['off', t('v2.omniHub.policyOff')],
          ] as Array<[SceneRecognitionMode, string]>).map(([modeVal, label]) => {
            const active = (prefs.sceneRecognition?.globalMode ?? 'off') === modeVal;
            return (
              <button
                key={modeVal}
                type="button"
                onClick={() => {
                  void setSceneRecognitionMode(modeVal).then(updated => {
                    void updatePrefs(updated);
                  });
                }}
                style={{
                  padding: '4px 9px',
                  fontSize: 11,
                  fontWeight: active ? 600 : 450,
                  border: 0,
                  borderRadius: 6,
                  fontFamily: 'inherit',
                  background: active ? 'var(--ol-surface)' : 'transparent',
                  color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                  cursor: 'pointer',
                }}
              >
                {label}
              </button>
            );
          })}
        </div>
      </SettingRow>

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
        label={t('v2.airGap.surgicalPreviewLabel')}
        desc={t('v2.airGap.surgicalPreviewDesc')}
      >
        <Toggle
          on={prefs.surgicalDiffPreviewEnabled ?? true}
          onToggle={next => void updatePrefs({ ...prefs, surgicalDiffPreviewEnabled: next })}
        />
      </SettingRow>

      <SettingRow
        label={t('v2.airGap.truthLockLabel')}
        desc={t('v2.airGap.truthLockDesc')}
      >
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 8, background: 'var(--ol-line-soft)', gap: 2 }}>
          {([
            ['autoGuard', t('v2.omniHub.policyAutoGuard')],
            ['warnOnly', t('v2.omniHub.policyWarnOnly')],
            ['off', t('v2.omniHub.policyOff')],
          ] as Array<[TruthLockPolicy, string]>).map(([pol, label]) => {
            const currentPol: TruthLockPolicy = !(prefs.semanticTruthLockEnabled ?? true)
              ? 'off'
              : (prefs.truthLockPolicy ?? 'autoGuard');
            const active = currentPol === pol;
            return (
              <button
                key={pol}
                type="button"
                onClick={() =>
                  void updatePrefs({
                    ...prefs,
                    semanticTruthLockEnabled: pol !== 'off',
                    truthLockPolicy: pol,
                  })
                }
                style={{
                  padding: '4px 9px',
                  fontSize: 11,
                  fontWeight: active ? 600 : 450,
                  border: 0,
                  borderRadius: 6,
                  fontFamily: 'inherit',
                  background: active ? 'var(--ol-surface)' : 'transparent',
                  color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                  cursor: 'pointer',
                }}
              >
                {label}
              </button>
            );
          })}
        </div>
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
      {hostApps.length > 0 && (
        <div style={{ marginTop: 4, marginBottom: 6, display: 'flex', gap: 5, flexWrap: 'wrap', alignItems: 'center' }}>
          <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{t('v2.airGap.quickPickAppsLabel')}</span>
          {hostApps.slice(0, 8).map(app => {
            const list = prefs.autoSendEnterApps ?? [];
            const selected = list.some(x => x.toLowerCase() === app.matcher || x.toLowerCase() === app.name.toLowerCase());
            return (
              <button
                key={`ae-${app.matcher}`}
                type="button"
                onClick={() => {
                  const next = selected
                    ? list.filter(x => x.toLowerCase() !== app.matcher && x.toLowerCase() !== app.name.toLowerCase())
                    : [...list, app.matcher];
                  setAutoEnterDraft(null);
                  void updatePrefs({ ...prefs, autoSendEnterApps: next });
                }}
                style={{
                  padding: '2px 8px',
                  borderRadius: 999,
                  border: selected ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                  background: selected ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
                  color: selected ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                  fontSize: 11,
                  fontFamily: 'inherit',
                  cursor: 'pointer',
                }}
              >
                {selected ? `✓ ${app.name}` : `+ ${app.name}`}
              </button>
            );
          })}
        </div>
      )}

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
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                {localModelReady !== null && (
                  <span style={{ fontSize: 11, color: localModelReady ? 'var(--ol-ok)' : 'var(--ol-warn)' }}>
                    {localModelReady ? t('v2.omniHub.localAsrReadyTag') : t('v2.omniHub.localAsrMissingTag')}
                  </span>
                )}
                <Toggle
                  on={airGap.blockCloudAsr}
                  onToggle={next => updateAirGap({ blockCloudAsr: next })}
                />
              </div>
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
            {hostApps.length > 0 && (
              <div style={{ display: 'flex', gap: 5, flexWrap: 'wrap', alignItems: 'center' }}>
                <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{t('v2.airGap.quickPickAppsLabel')}</span>
                {hostApps.slice(0, 10).map(app => {
                  const selected = airGap.protectedAppPatterns.some(
                    p => p.toLowerCase() === app.matcher || app.matcher.includes(p.toLowerCase()),
                  );
                  return (
                    <button
                      key={`ag-${app.matcher}`}
                      type="button"
                      onClick={() => {
                        if (selected) {
                          updateAirGap({
                            protectedAppPatterns: airGap.protectedAppPatterns.filter(
                              p => p.toLowerCase() !== app.matcher && !app.matcher.includes(p.toLowerCase()),
                            ),
                          });
                        } else {
                          updateAirGap({
                            protectedAppPatterns: [...airGap.protectedAppPatterns, app.matcher],
                          });
                        }
                      }}
                      style={{
                        padding: '2px 8px',
                        borderRadius: 999,
                        border: selected ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                        background: selected ? 'var(--ol-blue-soft)' : 'var(--ol-surface)',
                        color: selected ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                        fontSize: 11,
                        fontFamily: 'inherit',
                        cursor: 'pointer',
                      }}
                    >
                      {selected ? `🔒 ${app.name}` : `+ ${app.name}`}
                    </button>
                  );
                })}
              </div>
            )}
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
