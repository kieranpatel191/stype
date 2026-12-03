import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../components/Icon';
import { ShortcutRecorder } from '../components/ShortcutRecorder';
import { HotkeyConflictRadar } from '../features/v2/HotkeyConflictRadar';
import { XRayTruthLockPanel } from '../features/v2/XRayTruthLockPanel';
import { formatComboLabel } from '../lib/hotkey';
import {
  clearAudioVault,
  computeTruthLockDiff,
  getAudioVaultSummary,
  getV2StorageHealth,
  inspectWorkspaceSymbolRadar,
  isTauri,
  listHistory,
  listRunningHostApps,
  probeMcpServerStatus,
  resolveHotkeyConflict,
  setAiCommandHotkey,
  setDictationHotkey,
  syncV2StorageNow,
} from '../lib/ipc';
import { listLocalAsrModels } from '../lib/localAsr';
import type {
  AudioVaultSummary,
  DictationSession,
  HotkeyMode,
  McpServerSelfTestResult,
  RunningHostApp,
  StorageHealthStats,
  TruthLockAuditResult,
  TruthLockPolicy,
  WorkspaceRadarInspection,
} from '../lib/types';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import type { AppTab } from '../state/useAppState';
import type { SettingsSectionId } from './Settings';
import { Btn, Card, PageHeader, Pill } from './_atoms';
import { SettingRow, Toggle } from './settings/shared';

interface OmniCommandHubProps {
  onOpenSettings?: (section?: SettingsSectionId) => void;
  onNavigate?: (tab: AppTab) => void;
}

type InspectorPresetId = 'pass' | 'numDrift' | 'negFlip';
type WorkbenchTab = 'recent' | 'lab';

function formatBytesCompact(bytes: number): string {
  if (bytes <= 0) return '0 KB';
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function OmniCommandHub({ onOpenSettings, onNavigate }: OmniCommandHubProps) {
  const { t } = useTranslation();
  const { prefs, updatePrefs, refresh } = useHotkeySettings();
  const [sandboxText, setSandboxText] = useState(() => t('v2.omniHub.sandboxSample'));
  const [health, setHealth] = useState<StorageHealthStats | null>(null);
  const [vault, setVault] = useState<AudioVaultSummary | null>(null);
  const [vaultToast, setVaultToast] = useState<string | null>(null);
  const [radar, setRadar] = useState<WorkspaceRadarInspection | null>(null);
  const [hostApps, setHostApps] = useState<RunningHostApp[]>([]);
  const [localAsrReady, setLocalAsrReady] = useState<boolean | null>(null);
  const [mcpProbe, setMcpProbe] = useState<McpServerSelfTestResult | null>(null);
  const [mcpCopied, setMcpCopied] = useState<'json' | 'cli' | null>(null);
  const [recentSessions, setRecentSessions] = useState<DictationSession[]>([]);
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(null);
  const [workbenchTab, setWorkbenchTab] = useState<WorkbenchTab>('recent');

  // Live Semantic Truth Lock™ Inspector state
  const [activePreset, setActivePreset] = useState<InspectorPresetId>('numDrift');
  const [rawSample, setRawSample] = useState(() => t('v2.omniHub.presetNumRaw'));
  const [finalSample, setFinalSample] = useState(() => t('v2.omniHub.presetNumFinal'));
  const [liveAudit, setLiveAudit] = useState<TruthLockAuditResult | null>(null);

  const reloadTelemetry = useCallback(async () => {
    const [healthRes, vaultRes, radarRes, appsRes, modelsRes, histRes] = await Promise.allSettled([
      getV2StorageHealth(),
      getAudioVaultSummary(),
      inspectWorkspaceSymbolRadar(),
      listRunningHostApps(),
      listLocalAsrModels(),
      listHistory(),
    ]);
    if (healthRes.status === 'fulfilled') setHealth(healthRes.value);
    if (vaultRes.status === 'fulfilled') setVault(vaultRes.value);
    if (radarRes.status === 'fulfilled') setRadar(radarRes.value);
    if (appsRes.status === 'fulfilled') setHostApps(appsRes.value);
    if (modelsRes.status === 'fulfilled') {
      setLocalAsrReady(modelsRes.value.some(m => m.isDownloaded));
    }
    if (histRes.status === 'fulfilled') {
      const top = histRes.value.slice(0, 5);
      setRecentSessions(top);
      setSelectedSessionId(prev => (prev && top.some(s => s.id === prev) ? prev : top[0]?.id ?? null));
    }
  }, []);

  useEffect(() => {
    void reloadTelemetry();
  }, [reloadTelemetry]);

  useEffect(() => {
    if (!isTauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen('dictation:result-card', () => {
        void reloadTelemetry();
      });
      if (cancelled) handle();
      else unlisten = handle;
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [reloadTelemetry]);

  useEffect(() => {
    let cancelled = false;
    void computeTruthLockDiff(rawSample, finalSample, [], false)
      .then(res => {
        if (!cancelled) setLiveAudit(res);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [rawSample, finalSample]);

  if (!prefs) {
    return (
      <Card>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>
      </Card>
    );
  }

  const currentMode: HotkeyMode =
    prefs.hotkey.mode === 'tapOrHold'
      ? 'tapOrHold'
      : prefs.hotkey.mode === 'hold'
        ? 'hold'
        : 'toggle';

  const modeOptions: Array<{ mode: HotkeyMode; label: string }> = [
    { mode: 'tapOrHold', label: t('v2.hotkey.modeTapOrHold') },
    { mode: 'toggle', label: t('settings.recording.modeToggle') },
    { mode: 'hold', label: t('settings.recording.modeHold') },
  ];

  const primaryKeyLabel = formatComboLabel(prefs.dictationHotkey) || 'RightOption';
  const aiCmdKeyLabel = formatComboLabel(prefs.aiCommandHotkey ?? { primary: '2', modifiers: ['cmd'] });

  const handleModeChange = async (mode: HotkeyMode) => {
    await updatePrefs({
      ...prefs,
      hotkey: { ...prefs.hotkey, mode },
      v2OmniHotkeyInitialized: true,
    });
  };

  const handleTakeoverToggle = async (next: boolean) => {
    if (next) {
      await resolveHotkeyConflict('takeover', {
        conflictId: 'claude_double_option',
        enableOmniMode: currentMode === 'tapOrHold',
      });
    } else {
      await resolveHotkeyConflict('restoreTakeover', {
        conflictId: 'claude_double_option',
      });
    }
    await refresh();
  };

  const selectInspectorPreset = (preset: InspectorPresetId) => {
    setActivePreset(preset);
    if (preset === 'pass') {
      setRawSample(t('v2.omniHub.presetPassRaw'));
      setFinalSample(t('v2.omniHub.presetPassFinal'));
    } else if (preset === 'numDrift') {
      setRawSample(t('v2.omniHub.presetNumRaw'));
      setFinalSample(t('v2.omniHub.presetNumFinal'));
    } else {
      setRawSample(t('v2.omniHub.presetNegRaw'));
      setFinalSample(t('v2.omniHub.presetNegFinal'));
    }
  };

  const resolvedExePath = mcpProbe?.executablePath || '/Applications/Stype.app/Contents/MacOS/openless';

  const handleCopyMcp = async (kind: 'json' | 'cli') => {
    const snippet =
      kind === 'cli'
        ? `claude mcp add stype-voice -- "${resolvedExePath}" --mcp-server`
        : JSON.stringify(
            {
              mcpServers: {
                'stype-voice': {
                  command: resolvedExePath,
                  args: ['--mcp-server'],
                },
              },
            },
            null,
            2,
          );
    await navigator.clipboard.writeText(snippet);
    setMcpCopied(kind);
    window.setTimeout(() => setMcpCopied(null), 2200);
  };

  const handleProbeMcp = async () => {
    const res = await probeMcpServerStatus();
    setMcpProbe(res);
  };

  const handleClearVault = async () => {
    const count = await clearAudioVault();
    setVaultToast(t('v2.omniHub.vaultClearedToast', { count }));
    void reloadTelemetry();
    window.setTimeout(() => setVaultToast(null), 2600);
  };

  const airGapEnabled = Boolean(prefs.privacyAirGap?.enabled);
  const protectedPatterns = prefs.privacyAirGap?.protectedAppPatterns ?? [
    'com.1password',
    'com.bitwarden',
    'com.apple.keychainaccess',
  ];
  const protectedCount = protectedPatterns.length;
  const currentTruthPolicy: TruthLockPolicy = !(prefs.semanticTruthLockEnabled ?? true)
    ? 'off'
    : (prefs.truthLockPolicy ?? 'autoGuard');
  const activeSession = recentSessions.find(s => s.id === selectedSessionId) ?? recentSessions[0] ?? null;

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <PageHeader
        kicker={t('v2.omniHub.kicker')}
        title={t('v2.omniHub.title')}
        desc={t('v2.omniHub.desc')}
      />

      {/* ─── 120% SIGNATURE INSTRUMENT: PHYSICAL 4-IN-1 KEYCAP & GESTURE COCKPIT ─── */}
      <Card padding={18}>
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'minmax(230px, 270px) 1fr',
            gap: 20,
            alignItems: 'stretch',
          }}
        >
          {/* Left: Clean Apple Pure Daylight Sculpted Tactile Keycap */}
          <div
            style={{
              borderRadius: 'var(--ol-r-lg)',
              background: 'var(--ol-canvas)',
              border: '0.5px solid var(--ol-line)',
              padding: '16px 16px 14px',
              color: 'var(--ol-ink)',
              display: 'flex',
              flexDirection: 'column',
              justifyContent: 'space-between',
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
              <span
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 6,
                  fontSize: 10.5,
                  color: 'var(--ol-ink-3)',
                }}
              >
                <span
                  style={{
                    width: 5,
                    height: 5,
                    borderRadius: 999,
                    background: 'var(--ol-ok)',
                  }}
                />
                {t('v2.omniHub.keycapActiveTag')}
              </span>
              <span
                style={{
                  fontSize: 10.5,
                  fontFamily: 'var(--ol-font-sans)',
                  padding: '2px 7px',
                  borderRadius: 5,
                  background: 'var(--ol-surface)',
                  boxShadow: '0 0 0 0.5px rgba(0,0,0,0.09)',
                  color: 'var(--ol-ink-2)',
                }}
              >
                {aiCmdKeyLabel}
              </span>
            </div>

            {/* Physical Beveled Keycap Top-Dish */}
            <div style={{ display: 'flex', justifyContent: 'center', margin: '16px 0 14px' }}>
              <div
                style={{
                  minWidth: 148,
                  padding: '2px 3px 5px',
                  borderRadius: 14,
                  background: '#E5E5EA',
                  boxShadow: '0 6px 16px -6px rgba(0, 0, 0, 0.12), 0 0 0 0.5px rgba(0,0,0,0.08)',
                }}
              >
                <div
                  style={{
                    padding: '14px 20px',
                    borderRadius: 11,
                    background: '#FFFFFF',
                    boxShadow: '0 0.5px 1px rgba(0,0,0,0.06), 0 0 0 0.5px rgba(0,0,0,0.07)',
                    textAlign: 'center',
                  }}
                >
                  <div
                    style={{
                      display: 'inline-flex',
                      alignItems: 'center',
                      gap: 7,
                      fontFamily: 'var(--ol-font-sans)',
                      fontSize: 18,
                      fontWeight: 500,
                      letterSpacing: '-0.02em',
                      color: 'var(--ol-ink)',
                    }}
                  >
                    <span style={{ width: 5.5, height: 5.5, borderRadius: '50%', background: 'var(--ol-blue)' }} />
                    <span>{primaryKeyLabel}</span>
                  </div>
                  <div
                    style={{
                      marginTop: 5,
                      fontSize: 10,
                      color: 'var(--ol-ink-4)',
                      fontFamily: 'var(--ol-font-mono)',
                    }}
                  >
                    TAP · HOLD · 2× AI · +SHIFT
                  </div>
                </div>
              </div>
            </div>

            {/* Segmented Mode Control */}
            <div
              style={{
                display: 'flex',
                padding: 2,
                borderRadius: 8,
                background: 'rgba(0, 0, 0, 0.05)',
                gap: 2,
              }}
            >
              {modeOptions.map(opt => {
                const active = currentMode === opt.mode;
                return (
                  <button
                    key={opt.mode}
                    type="button"
                    onClick={() => void handleModeChange(opt.mode)}
                    style={{
                      flex: opt.mode === 'tapOrHold' ? '1.6 1 auto' : '1 1 auto',
                      padding: '5px 7px',
                      fontSize: 11,
                      fontWeight: active ? 500 : 400,
                      border: 0,
                      borderRadius: 6,
                      fontFamily: 'inherit',
                      background: active ? '#FFFFFF' : 'transparent',
                      boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                      color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                      cursor: 'pointer',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          {/* Right: 4-Gesture Precision Vector Grid + Key Recorders */}
          <div style={{ display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 10 }}>
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(2, minmax(0, 1fr))', gap: 8 }}>
              {[
                { badge: '< 280ms', text: t('v2.hotkey.omniSingle'), tone: 'var(--ol-ok)' },
                { badge: '≥ 280ms', text: t('v2.hotkey.omniHold'), tone: 'var(--ol-ink-2)' },
                { badge: '2× ≤ 800ms', text: t('v2.hotkey.omniDouble'), tone: 'var(--ol-accent-text)' },
                { badge: '+ Shift', text: t('v2.hotkey.omniShift'), tone: 'var(--ol-ink-3)' },
              ].map((vec, i) => (
                <div
                  key={i}
                  style={{
                    padding: '10px 12px',
                    borderRadius: 'var(--ol-r-md)',
                    background: 'var(--ol-surface-2)',
                    border: '0.5px solid var(--ol-line)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 4,
                  }}
                >
                  <span
                    style={{
                      fontFamily: 'var(--ol-font-mono)',
                      fontSize: 10.5,
                      fontWeight: 500,
                      color: vec.tone,
                      fontVariantNumeric: 'tabular-nums',
                    }}
                  >
                    {vec.badge}
                  </span>
                  <span style={{ fontSize: 12, fontWeight: 450, color: 'var(--ol-ink)', lineHeight: 1.35 }}>
                    {vec.text}
                  </span>
                </div>
              ))}
            </div>

            <div style={{ borderTop: '0.5px solid var(--ol-line-soft)', paddingTop: 4 }}>
              <SettingRow label={t('v2.omniHub.primaryHotkeyRow')}>
                <ShortcutRecorder
                  value={prefs.dictationHotkey}
                  alignRecordButton
                  accent
                  onSave={async binding => {
                    await setDictationHotkey(binding);
                    await updatePrefs({ ...prefs, dictationHotkey: binding });
                  }}
                />
              </SettingRow>
              <SettingRow
                label={t('v2.omniHub.standaloneAiHotkeyRow')}
                desc={t('v2.omniHub.standaloneAiHotkeyDesc')}
              >
                <ShortcutRecorder
                  value={prefs.aiCommandHotkey ?? { primary: '2', modifiers: ['cmd'] }}
                  alignRecordButton
                  onSave={async binding => {
                    await setAiCommandHotkey(binding);
                    await refresh();
                  }}
                />
              </SettingRow>
              <SettingRow
                label={t('v2.omniHub.exclusiveTakeoverRow')}
                desc={t('v2.omniHub.exclusiveTakeoverDesc')}
              >
                <Toggle
                  on={prefs.exclusiveHotkeyTakeover ?? false}
                  onToggle={val => void handleTakeoverToggle(val)}
                />
              </SettingRow>
            </div>
          </div>
        </div>

        <HotkeyConflictRadar hideGestureMatrix />
      </Card>

      {/* ─── SIX-PILLAR ARCHITECTURE LIVE TELEMETRY MATRIX (S1 → S5) ─── */}
      <Card padding={16}>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 12 }}>
          <div style={{ fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)' }}>
            {t('v2.omniHub.matrixSectionTitle')}
          </div>
          <Pill tone="blue">SQLite WAL · v{health?.schemaVersion ?? 1}</Pill>
        </div>

        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fit, minmax(270px, 1fr))',
            gap: 10,
            fontVariantNumeric: 'tabular-nums',
          }}
        >
          {/* S1: SQLite WAL + FTS5 */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 10 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                <Icon name="search" size={13} />
                <span>{t('v2.omniHub.pillarS1Title')}</span>
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {t('v2.omniHub.pillarS1Stat', {
                  history: health?.historyCount ?? 0,
                  traces: health?.traceCount ?? 0,
                })}
              </div>
            </div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
              <Btn
                size="sm"
                variant="ghost"
                icon="refresh"
                onClick={async () => {
                  const next = await syncV2StorageNow();
                  if (next) setHealth(next);
                }}
              >
                {t('v2.omniHub.syncDbBtn')}
              </Btn>
              {onNavigate && (
                <Btn size="sm" variant="ghost" onClick={() => onNavigate('history')}>
                  {t('v2.omniHub.pillarS1Action')}
                </Btn>
              )}
            </div>
          </div>

          {/* S2: 320ms Pre-Roll & AudioVault */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 8 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                  <Icon name="mic" size={13} />
                  <span>{t('v2.omniHub.pillarS2Title')}</span>
                </div>
                <Toggle
                  on={prefs.audioVaultEnabled ?? true}
                  onToggle={val => void updatePrefs({ ...prefs, audioVaultEnabled: val })}
                />
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {t('v2.omniHub.vaultSummary', {
                  count: vault?.recordingCount ?? health?.audioVaultCount ?? 0,
                  size: formatBytesCompact(vault?.totalBytes ?? 0),
                })}
              </div>
            </div>
            <div style={{ display: 'grid', gap: 6 }}>
              <div style={{ display: 'inline-flex', padding: 2, borderRadius: 7, background: 'rgba(0,0,0,0.05)', gap: 2, alignSelf: 'flex-start' }}>
                {[0, 5, 15, 30, 60].map(sec => {
                  const active = (prefs.warmStreamHoldSecs ?? 15) === sec;
                  return (
                    <button
                      key={sec}
                      type="button"
                      onClick={() => void updatePrefs({ ...prefs, warmStreamHoldSecs: sec })}
                      style={{
                        padding: '3px 7px',
                        fontSize: 10.5,
                        fontWeight: active ? 600 : 450,
                        border: 0,
                        borderRadius: 5,
                        fontFamily: 'inherit',
                        background: active ? '#FFFFFF' : 'transparent',
                        color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                        boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                        cursor: 'pointer',
                      }}
                    >
                      {sec === 0 ? t('v2.omniHub.warmOff') : `${sec}s`}
                    </button>
                  );
                })}
              </div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <span style={{ fontSize: 11, color: vaultToast ? 'var(--ol-blue)' : 'var(--ol-ok)', fontWeight: 550 }}>
                  {vaultToast || t('v2.omniHub.pillarS2Action')}
                </span>
                {(vault?.recordingCount ?? 0) > 0 && (
                  <Btn size="sm" variant="ghost" onClick={() => void handleClearVault()}>
                    {t('v2.omniHub.clearVaultBtn')}
                  </Btn>
                )}
              </div>
            </div>
          </div>

          {/* S3: Spoken Meta-Commands & Truth Lock + Auto-Enter */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 8 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                  <Icon name="sparkle" size={13} />
                  <span>{t('v2.omniHub.pillarS3Title')}</span>
                </div>
                <Toggle
                  on={prefs.inlineMetaCommandsEnabled ?? true}
                  onToggle={val => void updatePrefs({ ...prefs, inlineMetaCommandsEnabled: val })}
                />
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {t('v2.omniHub.pillarS3Stat')}
              </div>
            </div>
            <div style={{ display: 'grid', gap: 6 }}>
              <div style={{ display: 'inline-flex', padding: 2, borderRadius: 7, background: 'rgba(0,0,0,0.05)', gap: 2, alignSelf: 'flex-start' }}>
                {([
                  ['autoGuard', t('v2.omniHub.policyAutoGuard')],
                  ['warnOnly', t('v2.omniHub.policyWarnOnly')],
                  ['off', t('v2.omniHub.policyOff')],
                ] as Array<[TruthLockPolicy, string]>).map(([pol, label]) => {
                  const active = currentTruthPolicy === pol;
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
                        padding: '3px 8px',
                        fontSize: 10.5,
                        fontWeight: active ? 600 : 450,
                        border: 0,
                        borderRadius: 5,
                        fontFamily: 'inherit',
                        background: active ? '#FFFFFF' : 'transparent',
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
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <span style={{ fontSize: 11, color: 'var(--ol-ink-3)' }}>
                  {t('v2.omniHub.surgicalPreviewToggle')}
                </span>
                <Toggle
                  on={prefs.surgicalDiffPreviewEnabled ?? true}
                  onToggle={val => void updatePrefs({ ...prefs, surgicalDiffPreviewEnabled: val })}
                />
              </div>
              {hostApps.length > 0 && (
                <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap', alignItems: 'center' }}>
                  <span style={{ fontSize: 10.5, color: 'var(--ol-ink-4)' }}>{t('v2.omniHub.autoEnterChipsLabel')}</span>
                  {hostApps.slice(0, 4).map(app => {
                    const list = prefs.autoSendEnterApps ?? [];
                    const selected = list.some(
                      x => x.toLowerCase() === app.matcher || x.toLowerCase() === app.name.toLowerCase(),
                    );
                    return (
                      <button
                        key={`hub-ae-${app.matcher}`}
                        type="button"
                        onClick={() => {
                          const next = selected
                            ? list.filter(
                                x => x.toLowerCase() !== app.matcher && x.toLowerCase() !== app.name.toLowerCase(),
                              )
                            : [...list, app.matcher];
                          void updatePrefs({ ...prefs, autoSendEnterApps: next });
                        }}
                        style={{
                          padding: '1px 6px',
                          borderRadius: 999,
                          border: selected ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                          background: selected ? 'var(--ol-blue-soft)' : 'var(--ol-surface)',
                          color: selected ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)',
                          fontSize: 10.5,
                          fontFamily: 'inherit',
                          cursor: 'pointer',
                        }}
                      >
                        {selected ? `↵ ${app.name}` : app.name}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>

          {/* S4: Phonetic Lexicon & IDE Symbol Radar */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 8 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                  <Icon name="vocab" size={13} />
                  <span>{t('v2.omniHub.pillarS4Title')}</span>
                </div>
                <Toggle
                  on={prefs.workspaceSymbolRadarEnabled ?? true}
                  onToggle={val => void updatePrefs({ ...prefs, workspaceSymbolRadarEnabled: val })}
                />
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {t('v2.omniHub.pillarS4Stat', { lexicon: health?.lexiconCount ?? 0 })}
              </div>
              {radar?.activeRoot && (
                <div style={{ marginTop: 4, fontSize: 10.5, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-2)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {radar.activeRoot.split('/').slice(-2).join('/')} · {radar.symbols.slice(0, 3).join(', ')}
                </div>
              )}
            </div>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, flexWrap: 'wrap' }}>
              <Btn
                size="sm"
                variant="ghost"
                icon="refresh"
                onClick={async () => setRadar(await inspectWorkspaceSymbolRadar())}
              >
                {t('v2.omniHub.radarRefreshBtn')}
              </Btn>
              {onNavigate && (
                <Btn size="sm" variant="ghost" onClick={() => onNavigate('vocab')}>
                  {t('v2.omniHub.pillarS4Action')}
                </Btn>
              )}
            </div>
          </div>

          {/* S5: Privacy Air-Gap™ Shield */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 8 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                  <Icon name="eye" size={13} />
                  <span>{t('v2.omniHub.pillarS5Title')}</span>
                </div>
                <Toggle
                  on={airGapEnabled}
                  onToggle={next =>
                    void updatePrefs({
                      ...prefs,
                      privacyAirGap: {
                        enabled: next,
                        protectedAppPatterns: protectedPatterns,
                        blockCloudAsr: prefs.privacyAirGap?.blockCloudAsr ?? true,
                        blockCloudLlm: prefs.privacyAirGap?.blockCloudLlm ?? true,
                      },
                    })
                  }
                />
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {airGapEnabled
                  ? t('v2.omniHub.pillarS5StatOn', { count: protectedCount })
                  : t('v2.omniHub.pillarS5StatOff')}
              </div>
            </div>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, flexWrap: 'wrap' }}>
              {localAsrReady !== null && (
                <button
                  type="button"
                  onClick={() => (onNavigate ? onNavigate('localAsr') : onOpenSettings?.('advanced'))}
                  style={{
                    padding: 0,
                    border: 0,
                    background: 'transparent',
                    fontSize: 10.5,
                    color: localAsrReady ? 'var(--ol-ok)' : 'var(--ol-warn)',
                    fontFamily: 'inherit',
                    cursor: 'pointer',
                    textAlign: 'left',
                  }}
                >
                  {localAsrReady ? t('v2.omniHub.localAsrReadyTag') : t('v2.omniHub.localAsrMissingTag')}
                </button>
              )}
              {onOpenSettings && (
                <Btn size="sm" variant="ghost" onClick={() => onOpenSettings('liquidMind')}>
                  {t('v2.omniHub.pillarS5Action')}
                </Btn>
              )}
            </div>
          </div>

          {/* S6: Bidirectional Voice MCP Server */}
          <div style={{ padding: '12px 13px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', gap: 8 }}>
            <div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                <Icon name="link" size={13} />
                <span>{t('v2.omniHub.pillarS6Title')}</span>
              </div>
              <div style={{ marginTop: 4, fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.45 }}>
                {mcpProbe
                  ? t('v2.omniHub.mcpTestPass', { ms: mcpProbe.latencyMs, count: mcpProbe.toolNames.length })
                  : t('v2.omniHub.pillarS6Stat')}
              </div>
            </div>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
              <Btn size="sm" variant="ghost" icon="bolt" onClick={() => void handleProbeMcp()}>
                {t('v2.omniHub.mcpTestBtn')}
              </Btn>
              <Btn size="sm" variant="primary" icon="copy" onClick={() => void handleCopyMcp('json')}>
                {mcpCopied === 'json' ? t('v2.omniHub.pillarS6Copied') : t('v2.omniHub.pillarS6CopyBtn')}
              </Btn>
              <Btn size="sm" variant="ghost" icon="copy" onClick={() => void handleCopyMcp('cli')}>
                {mcpCopied === 'cli' ? t('v2.omniHub.pillarS6Copied') : t('v2.omniHub.mcpCopyCliBtn')}
              </Btn>
            </div>
          </div>
        </div>
      </Card>

      {/* ─── DUAL INTERACTIVE WORKBENCHES: 4-IN-1 SANDBOX + LIVE TRUTH LOCK X-RAY ─── */}
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(320px, 1fr))', gap: 14 }}>
        {/* Left Workbench: Live 4-in-1 Dictation & Selection Rewrite Sandbox */}
        <Card padding={16}>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, marginBottom: 4 }}>
            <div style={{ fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)' }}>
              {t('v2.omniHub.sandboxTitle')}
            </div>
            <Btn
              size="sm"
              variant="ghost"
              icon="refresh"
              onClick={() => setSandboxText(t('v2.omniHub.sandboxSample'))}
            >
              {t('v2.omniHub.sandboxResetBtn')}
            </Btn>
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, marginBottom: 10 }}>
            {t('v2.omniHub.sandboxDesc')}
          </div>
          <textarea
            value={sandboxText}
            onChange={e => setSandboxText(e.target.value)}
            placeholder={t('v2.omniHub.sandboxPlaceholder')}
            rows={6}
            style={{
              width: '100%',
              boxSizing: 'border-box',
              padding: '10px 12px',
              borderRadius: 'var(--ol-r-md)',
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface-2)',
              color: 'var(--ol-ink)',
              fontFamily: 'inherit',
              fontSize: 13,
              lineHeight: 1.6,
              resize: 'vertical',
              outline: 'none',
            }}
          />
        </Card>

        {/* Right Workbench: Live Real-Session X-Ray Feed + Truth Lock Stress Lab */}
        <Card padding={16}>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, marginBottom: 8, flexWrap: 'wrap' }}>
            <div style={{ fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)' }}>
              {t('v2.omniHub.inspectorTitle')}
            </div>
            <div style={{ display: 'inline-flex', padding: 2, borderRadius: 7, background: 'rgba(0,0,0,0.05)', gap: 2 }}>
              {([
                ['recent', t('v2.omniHub.tabRecentReal')],
                ['lab', t('v2.omniHub.tabStressLab')],
              ] as Array<[WorkbenchTab, string]>).map(([tabId, label]) => {
                const active = workbenchTab === tabId;
                return (
                  <button
                    key={tabId}
                    type="button"
                    onClick={() => setWorkbenchTab(tabId)}
                    style={{
                      padding: '3px 9px',
                      fontSize: 11,
                      fontWeight: active ? 600 : 450,
                      border: 0,
                      borderRadius: 5,
                      fontFamily: 'inherit',
                      background: active ? '#FFFFFF' : 'transparent',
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
          </div>

          {workbenchTab === 'recent' ? (
            activeSession ? (
              <div style={{ display: 'grid', gap: 8 }}>
                <div style={{ display: 'flex', gap: 5, flexWrap: 'wrap' }}>
                  {recentSessions.map((sess, idx) => {
                    const active = sess.id === activeSession.id;
                    const labelText = (sess.finalText || sess.rawTranscript || '…').trim().slice(0, 14);
                    return (
                      <button
                        key={sess.id}
                        type="button"
                        onClick={() => setSelectedSessionId(sess.id)}
                        style={{
                          padding: '3px 9px',
                          borderRadius: 999,
                          border: active ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                          background: active ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
                          color: active ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                          fontSize: 11,
                          fontFamily: 'inherit',
                          cursor: 'pointer',
                        }}
                      >
                        #{idx + 1} {labelText}
                      </button>
                    );
                  })}
                </div>
                <div style={{ padding: '8px 10px', borderRadius: 'var(--ol-r-sm)', background: 'var(--ol-surface-2)', fontSize: 12, color: 'var(--ol-ink)', lineHeight: 1.55 }}>
                  {activeSession.finalText || activeSession.rawTranscript}
                </div>
                <XRayTruthLockPanel
                  sessionId={activeSession.id}
                  rawText={activeSession.rawTranscript}
                  finalText={activeSession.finalText}
                  lockedTerms={(activeSession.personalTermCorrections ?? []).map(c => c.to)}
                  onRetranscribed={updated => {
                    setRecentSessions(prev => prev.map(s => (s.id === updated.id ? updated : s)));
                  }}
                />
              </div>
            ) : (
              <div style={{ padding: '16px 12px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)', fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
                {t('v2.omniHub.recentEmptyHint')}
              </div>
            )
          ) : (
            <>
              <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.5, marginBottom: 10 }}>
                {t('v2.omniHub.inspectorDesc')}
              </div>

              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginBottom: 10 }}>
                {([
                  ['pass', t('v2.omniHub.presetPass')],
                  ['numDrift', t('v2.omniHub.presetNumDrift')],
                  ['negFlip', t('v2.omniHub.presetNegFlip')],
                ] as Array<[InspectorPresetId, string]>).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    onClick={() => selectInspectorPreset(id)}
                    style={{
                      padding: '4px 10px',
                      borderRadius: 999,
                      border: activePreset === id ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                      background: activePreset === id ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
                      color: activePreset === id ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                      fontSize: 11.5,
                      fontWeight: activePreset === id ? 650 : 500,
                      fontFamily: 'inherit',
                      cursor: 'pointer',
                    }}
                  >
                    {label}
                  </button>
                ))}
              </div>

          <div style={{ display: 'grid', gap: 6, marginBottom: 10 }}>
            <label style={{ fontSize: 10.5, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-4)' }}>
              {t('v2.omniHub.rawInputLabel')}
            </label>
            <input
              value={rawSample}
              onChange={e => setRawSample(e.target.value)}
              style={{
                width: '100%',
                padding: '6px 9px',
                borderRadius: 'var(--ol-r-sm)',
                border: '0.5px solid var(--ol-line-strong)',
                background: 'var(--ol-surface-2)',
                color: 'var(--ol-ink)',
                fontSize: 12,
                fontFamily: 'inherit',
              }}
            />
            <label style={{ fontSize: 10.5, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-4)' }}>
              {t('v2.omniHub.finalInputLabel')}
            </label>
            <input
              value={finalSample}
              onChange={e => setFinalSample(e.target.value)}
              style={{
                width: '100%',
                padding: '6px 9px',
                borderRadius: 'var(--ol-r-sm)',
                border: '0.5px solid var(--ol-line-strong)',
                background: 'var(--ol-surface-2)',
                color: 'var(--ol-ink)',
                fontSize: 12,
                fontFamily: 'inherit',
              }}
            />
          </div>

          {liveAudit && (
            <div
              style={{
                padding: '9px 11px',
                borderRadius: 'var(--ol-r-md)',
                background: liveAudit.status === 'warning' ? 'var(--ol-warn-soft)' : 'var(--ol-ok-soft)',
                border: liveAudit.status === 'warning'
                  ? '0.5px solid rgba(217, 119, 6, 0.35)'
                  : '0.5px solid rgba(22, 163, 74, 0.28)',
                display: 'grid',
                gap: 6,
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                <span
                  style={{
                    fontSize: 11.5,
                    fontWeight: 700,
                    color: liveAudit.status === 'warning' ? 'var(--ol-warn)' : 'var(--ol-ok)',
                  }}
                >
                  {liveAudit.status === 'warning' ? t('v2.xray.truthWarning') : t('v2.xray.truthVerified')}
                </span>
                <span style={{ fontSize: 11, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-3)' }}>
                  {t('v2.xray.lockedCount', { count: liveAudit.lockedAnchors.length })}
                </span>
              </div>

              {liveAudit.status === 'warning' && (
                <div style={{ fontSize: 11, color: 'var(--ol-warn)', display: 'grid', gap: 2 }}>
                  {liveAudit.missingNumbers.length > 0 && (
                    <div>{t('v2.xray.missingNumbers', { items: liveAudit.missingNumbers.join(', ') })}</div>
                  )}
                  {liveAudit.negationDropped && <div>{t('v2.xray.negationDropped')}</div>}
                </div>
              )}

              <div
                style={{
                  padding: '6px 8px',
                  borderRadius: 'var(--ol-r-sm)',
                  background: 'var(--ol-surface)',
                  fontSize: 12,
                  lineHeight: 1.6,
                }}
              >
                {liveAudit.diffSegments.map((seg, idx) => {
                  if (seg.op === 'delete') {
                    return (
                      <span
                        key={`d-${idx}`}
                        style={{
                          background: 'rgba(220, 38, 38, 0.14)',
                          color: 'var(--ol-err)',
                          textDecoration: 'line-through',
                          padding: '0 2px',
                          borderRadius: 3,
                        }}
                      >
                        {seg.text}
                      </span>
                    );
                  }
                  if (seg.op === 'insert') {
                    return (
                      <span
                        key={`i-${idx}`}
                        style={{
                          background: 'rgba(22, 163, 74, 0.14)',
                          color: 'var(--ol-ok)',
                          fontWeight: 600,
                          padding: '0 2px',
                          borderRadius: 3,
                        }}
                      >
                        {seg.text}
                      </span>
                    );
                  }
                  return (
                    <span key={`e-${idx}`} style={{ color: 'var(--ol-ink-2)' }}>
                      {seg.text}
                    </span>
                  );
                })}
              </div>
            </div>
          )}
            </>
          )}
        </Card>
      </div>
    </div>
  );
}
