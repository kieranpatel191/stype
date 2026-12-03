// Settings.tsx — ported verbatim from design_handoff_openless/pages.jsx::Settings.
// Section 拆分见 settings/ 子目录；本文件保留 dispatcher + RecordingSection + ProvidersSection（含其内嵌助手），
// 其他 section 已挪出。原导出 Toggle / AboutUpdateControl / SettingsSectionId 通过 re-export 维持向后兼容。

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../components/Icon';
import { SpeedDoctorPanel } from '../components/SpeedDoctorPanel';
import { ShortcutRecorder } from '../components/ShortcutRecorder';
import { HotkeyConflictRadar } from '../features/v2/HotkeyConflictRadar';
import { PrivacyAirGapSection } from '../features/v2/PrivacyAirGapSection';
import { detectOS } from '../components/WindowChrome';
import { isHotkeyModeMigrationNoticeActive } from '../lib/hotkeyMigration';
import {
  getHotkeyBindingCodes,
  getHotkeyBindingLabel,
  getHotkeyCodeLabel,
} from '../lib/hotkey';
import { createHotkeyRecorderState, orderHotkeyCodes, updateHotkeyRecorderState } from '../lib/hotkeyRecorder';
import {
  isTauri,
  isWaylandCliMode,
  checkAccessibilityPermission,
  checkMicrophonePermission,
  getCredentials,
  getHotkeyStatus,
  listMicrophoneDevices,
  listHistory,
  openExternal,
  listProviderModels,
  readCredential,
  setActiveAsrProvider,
  setActiveLlmProvider,
  setCredential,
  setDictationHotkey,
  startMicrophoneLevelMonitor,
  stopMicrophoneLevelMonitor,
  validateProviderCredentials,
  qaSpeakText,
} from '../lib/ipc';
import type {
  HotkeyBinding,
  CredentialsStatus,
  DictationSession,
  HotkeyStatus,
  HotkeyMode,
  HotkeyTrigger,
  MicrophoneDevice,
  PasteShortcut,
  PermissionStatus,
  ProviderDoctorLastErrorKind,
  ProviderDoctorModelCallable,
  ProviderDoctorStatus,
} from '../lib/types';
import { getProviderBasicFields, shouldShowVolcengineLegacyAuthCredentials } from '../lib/providerSetup';
import { emitSaved } from '../lib/savedEvent';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { SelectLite } from '../components/ui/SelectLite';
import { Btn, Card, Collapsible, PageHeader, Pill } from './_atoms';
import {
  deleteLocalAsrModel,
  getLocalAsrSettings,
  listLocalAsrModels,
  type LocalAsrModelStatus,
  type LocalAsrSettings,
} from '../lib/localAsr';
import { SettingRow, Toggle, inputStyle, type AsrPresetId } from './settings/shared';
import { AdvancedSection } from './settings/AdvancedSection';
import { ShortcutsSection } from './settings/ShortcutsSection';
import { PermissionsSection } from './settings/PermissionsSection';
import { LanguageSection } from './settings/LanguageSection';

export { Toggle } from './settings/shared';
export { AboutUpdateControl } from './settings/AboutUpdateControl';

/// Settings → ASR 选了 local-qwen3 时触发跳到「模型设置」页 + 关 Settings modal。
/// FloatingShell 监听同名事件做 setCurrentTab('localAsr') + setSettingsOpen(false)。
export const NAVIGATE_LOCAL_ASR_EVENT = 'openless:navigate-local-asr';
const NAVIGATE_OVERVIEW_EVENT = 'openless:navigate-overview';

interface SettingsProps {
  embedded?: boolean;
  initialSection?: SettingsSectionId;
}
// "关于" tab 已移除（内容并入外层 SettingsModal 的 About 页，避免设置内外重复入口）。
export type SettingsSectionId = 'recording' | 'shortcuts' | 'liquidMind' | 'providers' | 'permissions' | 'language' | 'advanced';

// 「高级」放最末——本地推理 / 实验性开关都集中到这一栏，避免新手用户在主流程
// 里误开 CPU 推理（之前提案：把 local-qwen3 / foundry-local-whisper 从主 ASR
// 下拉藏进高级）。位置末尾也是「实验性」语义在 macOS 系统偏好里的惯用位置。
const SECTION_ORDER: SettingsSectionId[] = ['recording', 'shortcuts', 'liquidMind', 'providers', 'permissions', 'language', 'advanced'];

async function autostartIsEnabled(): Promise<boolean> {
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<boolean>('plugin:autostart|is_enabled');
}

async function autostartEnable(): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('plugin:autostart|enable');
}

async function autostartDisable(): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('plugin:autostart|disable');
}

export function Settings({ embedded = false, initialSection = 'recording' }: SettingsProps) {
  const { t } = useTranslation();
  const [section, setSection] = useState<SettingsSectionId>(initialSection);

  useEffect(() => {
    setSection(initialSection);
  }, [initialSection]);

  // 跟 sidebar / SettingsModal 同款滑动 pill：测当前 active section 的 offsetTop/height
  // → 用 absolute pill 平滑滑过去；--ol-motion-spring 是项目里的 Apple 风格 ease-out-quint。
  const sectionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [pillRect, setPillRect] = useState<{ top: number; height: number } | null>(null);
  useLayoutEffect(() => {
    const idx = SECTION_ORDER.indexOf(section);
    const el = sectionRefs.current[idx];
    if (!el) return;
    setPillRect({ top: el.offsetTop, height: el.offsetHeight });
  }, [section]);

  return (
    <>
      {!embedded && (
        <PageHeader
          kicker={t('settings.kicker')}
          title={t('settings.title')}
          desc={t('settings.desc')}
        />
      )}
      {/* embedded（在 SettingsModal 里）模式下：mini-sidebar 固定，仅右栏 scroll。
          外层 flex:1 minHeight:0 让 grid 拿到确定高度；gridTemplateRows: minmax(0, 1fr)
          强制行高等于容器高度，否则 grid 默认 auto rows 会跟内容长，右栏 overflow:auto
          就退化成"没东西需要 scroll"，于是大家照旧一起飘。 */}
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: embedded ? '120px 1fr' : '160px 1fr',
          gap: 18,
          ...(embedded ? { flex: 1, minHeight: 0, gridTemplateRows: 'minmax(0, 1fr)' } : {}),
        }}
      >
        <div style={{ position: 'relative', display: 'flex', flexDirection: 'column', gap: 2 }}>
          {pillRect && (
            <div
              aria-hidden
              style={{
                position: 'absolute',
                left: 0,
                right: 0,
                top: pillRect.top,
                height: pillRect.height,
                background: 'var(--ol-line-soft)',
                borderRadius: 'var(--ol-r-md)',
                transition: 'top 0.36s var(--ol-motion-spring), height 0.36s var(--ol-motion-spring)',
                pointerEvents: 'none',
                zIndex: 0,
              }}
            />
          )}
          {SECTION_ORDER.map((s, i) => {
            const active = section === s;
            return (
              <button
                key={s}
                ref={el => { sectionRefs.current[i] = el; }}
                onClick={() => setSection(s)}
                className={active ? 'ol-nav-btn ol-nav-btn-active' : 'ol-nav-btn'}
                style={{
                  padding: '8px 12px', textAlign: 'left',
                  fontSize: 13,
                  background: 'transparent',
                  border: 0, borderRadius: 'var(--ol-r-md)', fontFamily: 'inherit',
                  cursor: 'default',
                  position: 'relative',
                  zIndex: 1,
                  transition: 'color 0.16s var(--ol-motion-quick), background 0.16s var(--ol-motion-quick)',
                }}
              >
                {t(`settings.sections.${s}`)}
              </button>
            );
          })}
        </div>
        <div
          className={embedded ? 'ol-thinscroll' : undefined}
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 12,
            // paddingBottom: 滚到底时让最后一张 Card / Collapsible 的 border + box-shadow
            // 不被滚动容器底边吃掉。16 跟 var(--ol-shadow-sm) 的扩散距离 + Card chrome 留白
            // 匹配，视觉上跟顶部 toolbar 的呼吸感对齐。
            ...(embedded ? { minHeight: 0, overflow: 'auto', paddingRight: 4, paddingBottom: 16 } : {}),
          }}
        >
          {section === 'recording' && <RecordingSection />}
          {section === 'providers' && (
            <>
              <SpeedDoctorPanel onOpenRecording={() => setSection('recording')} />
              <ProvidersSection onOpenSection={setSection} />
              <TtsCard />
            </>
          )}
          {section === 'shortcuts' && <ShortcutsSection />}
          {section === 'liquidMind' && (
            <>
              <Card>
                <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>
                  {t('v2.omniHub.primaryCardTitle')}
                </div>
                <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginBottom: 8 }}>
                  {t('v2.omniHub.primaryCardDesc')}
                </div>
                <HotkeyConflictRadar />
              </Card>
              <PrivacyAirGapSection />
            </>
          )}
          {section === 'permissions' && <PermissionsSection />}
          {section === 'language' && <LanguageSection />}
          {section === 'advanced' && <AdvancedSection onOpenLiquidMind={() => setSection('liquidMind')} />}
        </div>
      </div>
    </>
  );
}

function RecordingSection() {
  const { t } = useTranslation();
  const { prefs, capability, updatePrefs: savePrefs } = useHotkeySettings();
  const [microphoneDevices, setMicrophoneDevices] = useState<MicrophoneDevice[]>([]);
  const [microphoneDevicesLoaded, setMicrophoneDevicesLoaded] = useState(false);
  const [microphoneDevicesError, setMicrophoneDevicesError] = useState<string | null>(null);
  const [microphonePickerOpen, setMicrophonePickerOpen] = useState(false);
  // Wayland 下 rdev 监听不可用（issue #420）。改用 pull 模型：mount 时 invoke 拉状态。
  // 不能依赖一次性 event — Settings 模态是按需 mount，emit 早在 setup 阶段发完了。
  // XDG_SESSION_TYPE 在进程生命周期内不会变，拉一次即可，无需 polling 或 listener。
  const [waylandCliMode, setWaylandCliMode] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void isWaylandCliMode()
      .then(value => {
        if (!cancelled) setWaylandCliMode(value);
      })
      .catch((err: unknown) => {
        console.warn('[settings] is_wayland_cli_mode query failed', err);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const loadMicrophoneDevices = useCallback(async (
    signal?: { cancelled: boolean },
    options: { showLoading?: boolean } = {},
  ) => {
    if (options.showLoading ?? true) {
      setMicrophoneDevicesLoaded(false);
    }
    setMicrophoneDevicesError(null);
    try {
      const devices = await listMicrophoneDevices();
      if (signal?.cancelled) return;
      setMicrophoneDevices(devices);
      setMicrophoneDevicesLoaded(true);
    } catch (err) {
      console.error('[settings] list microphone devices failed', err);
      if (signal?.cancelled) return;
      setMicrophoneDevices([]);
      setMicrophoneDevicesError(err instanceof Error ? err.message : String(err));
      setMicrophoneDevicesLoaded(true);
    }
  }, []);

  useEffect(() => {
    const signal = { cancelled: false };
    void loadMicrophoneDevices(signal);
    return () => {
      signal.cancelled = true;
    };
  }, [loadMicrophoneDevices]);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    async function listenForDeviceChanges() {
      const { listen } = await import('@tauri-apps/api/event');
      if (cancelled) return;
      const stopListening = await listen('microphone:devices-changed', () => {
        void loadMicrophoneDevices(undefined, { showLoading: false });
      });
      if (cancelled) {
        stopListening();
        return;
      }
      unlisten = stopListening;
    }
    void listenForDeviceChanges();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [loadMicrophoneDevices]);

  useEffect(() => {
    if (microphonePickerOpen) {
      void loadMicrophoneDevices(undefined, { showLoading: false });
    }
  }, [loadMicrophoneDevices, microphonePickerOpen]);

  if (!prefs || !capability) {
    return (
      <Card>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>
      </Card>
    );
  }

  const onModeChange = (mode: HotkeyMode) =>
    savePrefs({ ...prefs, hotkey: { ...prefs.hotkey, mode } });
  const onShowCapsuleChange = (showCapsule: boolean) =>
    savePrefs({ ...prefs, showCapsule });
  const onMuteDuringRecordingChange = (muteDuringRecording: boolean) =>
    savePrefs({ ...prefs, muteDuringRecording });
  const onMicrophoneDeviceChange = (microphoneDeviceName: string) =>
    savePrefs({ ...prefs, microphoneDeviceName });
  const onRestoreClipboardChange = (restoreClipboardAfterPaste: boolean) =>
    savePrefs({ ...prefs, restoreClipboardAfterPaste });
  const onPasteShortcutChange = (pasteShortcut: PasteShortcut) =>
    savePrefs({ ...prefs, pasteShortcut });
  const onAllowNonTsfFallbackChange = (allowNonTsfInsertionFallback: boolean) =>
    savePrefs({ ...prefs, allowNonTsfInsertionFallback });
  // 历史保留 / 对话感知 polish 上下文窗口都用裸 number input；空字符串时回滚到默认值。
  // 范围限制：retention 0-365 天，context window 0-60 分钟（再大的值对实际对话场景没意义且白烧 token）。
  const clamp = (n: number, min: number, max: number) => Math.max(min, Math.min(max, n));
  const onHistoryRetentionChange = (raw: string) => {
    const parsed = raw === '' ? 0 : Number.parseInt(raw, 10);
    if (Number.isNaN(parsed)) return;
    void savePrefs({ ...prefs, historyRetentionDays: clamp(parsed, 0, 365) });
  };
  const onPolishContextWindowChange = (raw: string) => {
    const parsed = raw === '' ? 0 : Number.parseInt(raw, 10);
    if (Number.isNaN(parsed)) return;
    void savePrefs({ ...prefs, polishContextWindowMinutes: clamp(parsed, 0, 60) });
  };
  const onStartMinimizedChange = (startMinimized: boolean) =>
    savePrefs({ ...prefs, startMinimized });
  const onAutoCheckUpdatesChange = (autoCheckUpdates: boolean) =>
    savePrefs({ ...prefs, autoCheckUpdates });

  const choices: Array<[HotkeyMode, string]> = [
    ['tapOrHold', t('v2.hotkey.modeTapOrHold')],
    ['toggle', t('settings.recording.modeToggle')],
    ['hold', t('settings.recording.modeHold')],
  ];
  const hotkeyDesc = capability.requiresAccessibilityPermission
    ? t('settings.recording.hotkeyDescAcc')
    : t('settings.recording.hotkeyDescNoAcc');
  const preferredMicrophoneAvailable = Boolean(
    prefs.microphoneDeviceName
    && microphoneDevices.some(device => device.name === prefs.microphoneDeviceName),
  );
  const effectiveMicrophoneDeviceName = prefs.microphoneDeviceName
    && (!microphoneDevicesLoaded || preferredMicrophoneAvailable)
    ? prefs.microphoneDeviceName
    : '';
  const selectedMicrophoneLabel = effectiveMicrophoneDeviceName
    ? effectiveMicrophoneDeviceName
    : t('settings.recording.microphoneDefault');

  return (
    <>
    <Card>
      <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>{t('settings.recording.title')}</div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginBottom: 6 }}>{t('settings.recording.desc')}</div>
      {isHotkeyModeMigrationNoticeActive() && (
        <div
          style={{
            marginTop: 10,
            marginBottom: 8,
            padding: '12px 14px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-blue-soft)',
            border: '0.5px solid var(--ol-blue-ring)',
          }}
        >
          <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-blue)', marginBottom: 4 }}>
            {t('settings.recording.migrationNoticeTitle')}
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
            {t('settings.recording.migrationNoticeDesc')}
          </div>
        </div>
      )}
      {waylandCliMode && <WaylandHotkeyCallout />}
      <SettingRow label={t('settings.recording.hotkeyLabel')} desc={hotkeyDesc}>
        <ShortcutRecorder
          value={prefs.dictationHotkey}
          allowMouseQuickPick
          onSave={async binding => {
            await setDictationHotkey(binding);
            await savePrefs({ ...prefs, dictationHotkey: binding });
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.recording.modeLabel')} desc={t('settings.recording.modeDesc')}>
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)' }}>
          {choices.map(([v, l]) => (
            <button
              key={v}
              onClick={() => onModeChange(v)}
              style={{
                padding: '5px 14px', fontSize: 12, fontWeight: 500,
                border: 0, borderRadius: 'var(--ol-r-sm)', fontFamily: 'inherit',
                background: prefs.hotkey.mode === v ? 'var(--ol-surface)' : 'transparent',
                color: prefs.hotkey.mode === v ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                boxShadow: prefs.hotkey.mode === v ? 'var(--ol-shadow-sm)' : 'none',
                cursor: 'default',
                transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), box-shadow 0.18s var(--ol-motion-soft)',
              }}
            >
              {l}
            </button>
          ))}
        </div>
      </SettingRow>
      <HotkeyConflictRadar />
      <SettingRow label={t('settings.recording.microphoneLabel')} desc={t('settings.recording.microphoneDesc')}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          <button
            type="button"
            aria-label={t('settings.recording.microphoneLabel')}
            onClick={() => {
              setMicrophonePickerOpen(true);
            }}
            onKeyDown={e => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                setMicrophonePickerOpen(true);
              }
            }}
            onChange={() => {}}
            style={{
              ...inputStyle,
              flex: '0 0 auto',
              width: 200,
              maxWidth: 200,
              height: 32,
              minWidth: 0,
              alignSelf: 'flex-start',
              padding: '0 9px 0 10px',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
              textAlign: 'left',
              color: 'var(--ol-ink)',
            }}
          >
            <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {selectedMicrophoneLabel}
            </span>
            <Icon name="chevRight" size={13} />
          </button>
          {!microphoneDevicesLoaded && (
            <div style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>
          )}
          {microphoneDevicesError && (
            <div style={{ fontSize: 11, color: 'var(--ol-err)', lineHeight: 1.5 }}>
              {t('settings.recording.microphoneLoadError', { message: microphoneDevicesError })}
            </div>
          )}
        </div>
      </SettingRow>
      {microphonePickerOpen && (
        <MicrophonePickerDialog
          devices={microphoneDevices}
          selectedName={effectiveMicrophoneDeviceName}
          onClose={() => setMicrophonePickerOpen(false)}
          onRefresh={() => {
            void loadMicrophoneDevices();
          }}
          loading={!microphoneDevicesLoaded}
          onSelect={(name) => {
            onMicrophoneDeviceChange(name);
          }}
        />
      )}
      <SettingRow
        label={t('settings.recording.whisperAgcLabel')}
        desc={t('settings.recording.whisperAgcDesc')}
      >
        <Toggle
          on={prefs.whisperModeAgcEnabled ?? true}
          onToggle={next => void savePrefs({ ...prefs, whisperModeAgcEnabled: next })}
        />
      </SettingRow>
      <SettingRow label={t('settings.recording.capsuleLabel')} desc={t('settings.recording.capsuleDesc')}>
        <Toggle on={prefs.showCapsule} onToggle={onShowCapsuleChange} />
      </SettingRow>
      <SettingRow
        label={t('settings.recording.realtimeOutputLabel')}
        desc={t('settings.recording.realtimeOutputDesc')}
      >
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)', gap: 2 }}>
          {([
            ['directCursor', t('settings.recording.realtimeOutputDirectCursor')],
            ['capsulePreview', t('settings.recording.realtimeOutputCapsulePreview')],
          ] as const).map(([modeId, modeLabel]) => {
            const currentMode = prefs.realtimeOutputMode ?? 'directCursor';
            const active = currentMode === modeId;
            return (
              <button
                key={modeId}
                type="button"
                onClick={() =>
                  void savePrefs({
                    ...prefs,
                    realtimeOutputMode: modeId,
                  })
                }
                style={{
                  padding: '4px 10px',
                  fontSize: 11.5,
                  fontWeight: active ? 600 : 450,
                  border: 0,
                  borderRadius: 'var(--ol-r-sm)',
                  fontFamily: 'inherit',
                  background: active ? 'var(--ol-surface)' : 'transparent',
                  color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                  cursor: 'pointer',
                }}
              >
                {modeLabel}
              </button>
            );
          })}
        </div>
      </SettingRow>
      <SettingRow
        label={t('settings.recording.liveTranscriptLabel')}
        desc={t('settings.recording.liveTranscriptDesc')}
      >
        <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)', gap: 2 }}>
          {([
            ['smart', t('settings.recording.liveTranscriptSmart')],
            ['always', t('settings.recording.liveTranscriptAlways')],
            ['off', t('settings.recording.liveTranscriptOff')],
          ] as const).map(([modeId, modeLabel]) => {
            const currentMode = !(prefs.showLiveTranscript ?? true)
              ? 'off'
              : (prefs.liveTranscriptMode ?? 'smart');
            const active = currentMode === modeId;
            return (
              <button
                key={modeId}
                type="button"
                onClick={() =>
                  void savePrefs({
                    ...prefs,
                    showLiveTranscript: modeId !== 'off',
                    liveTranscriptMode: modeId,
                  })
                }
                style={{
                  padding: '4px 10px',
                  fontSize: 11.5,
                  fontWeight: active ? 600 : 450,
                  border: 0,
                  borderRadius: 'var(--ol-r-sm)',
                  fontFamily: 'inherit',
                  background: active ? 'var(--ol-surface)' : 'transparent',
                  color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                  cursor: 'pointer',
                }}
              >
                {modeLabel}
              </button>
            );
          })}
        </div>
      </SettingRow>
      <SettingRow
        label={t('settings.recording.muteDuringRecordingLabel')}
        desc={t('settings.recording.muteDuringRecordingDesc')}
      >
        <Toggle on={prefs.muteDuringRecording} onToggle={onMuteDuringRecordingChange} />
      </SettingRow>
    </Card>

    {/* ─── 插入与剪贴板（折叠） ──────────────────────────────────── */}
    <Collapsible title={t('settings.recording.insertGroupTitle')}>
      <SettingRow
        label={t('settings.recording.restoreClipboardLabel')}
        desc={t('settings.recording.restoreClipboardDesc')}
      >
        <Toggle on={prefs.restoreClipboardAfterPaste} onToggle={onRestoreClipboardChange} />
      </SettingRow>
      {capability.adapter !== 'macEventTap' && (
        <SettingRow
          label={t('settings.recording.pasteShortcutLabel')}
          desc={t('settings.recording.pasteShortcutDesc')}
        >
          <SelectLite
            value={prefs.pasteShortcut}
            onChange={next => onPasteShortcutChange(next as PasteShortcut)}
            options={[
              { value: 'ctrlV', label: t('settings.recording.pasteShortcutCtrlV') },
              { value: 'ctrlShiftV', label: t('settings.recording.pasteShortcutCtrlShiftV') },
              { value: 'shiftInsert', label: t('settings.recording.pasteShortcutShiftInsert') },
            ]}
            ariaLabel={t('settings.recording.pasteShortcutLabel')}
            style={{ ...inputStyle, maxWidth: 220 }}
          />
        </SettingRow>
      )}
      {capability.adapter === 'windowsLowLevel' && (
        <SettingRow
          label={t('settings.recording.allowNonTsfFallbackLabel')}
          desc={t('settings.recording.allowNonTsfFallbackDesc')}
        >
          <Toggle
            on={prefs.allowNonTsfInsertionFallback}
            onToggle={onAllowNonTsfFallbackChange}
          />
        </SettingRow>
      )}
    </Collapsible>

    {/* ─── 历史与上下文（折叠） ────────────────────────────────── */}
    <Collapsible title={t('settings.recording.historyGroupTitle')}>
      <SettingRow
        label={t('settings.recording.historyRetentionLabel')}
        desc={t('settings.recording.historyRetentionDesc')}
      >
        <input
          type="number"
          min={0}
          max={365}
          value={prefs.historyRetentionDays}
          onChange={e => onHistoryRetentionChange(e.target.value)}
          style={{ ...inputStyle, width: 80, textAlign: 'right' }}
        />
      </SettingRow>
      <SettingRow
        label={t('settings.recording.polishContextWindowLabel')}
        desc={t('settings.recording.polishContextWindowDesc')}
      >
        <input
          type="number"
          min={0}
          max={60}
          value={prefs.polishContextWindowMinutes}
          onChange={e => onPolishContextWindowChange(e.target.value)}
          style={{ ...inputStyle, width: 80, textAlign: 'right' }}
        />
      </SettingRow>
    </Collapsible>

    {/* ─── 启动（折叠） ──────────────────────────────────────────── */}
    <Collapsible title={t('settings.recording.startupGroupTitle')}>
      <AutostartRow />
      <SettingRow
        label={t('settings.recording.startMinimizedLabel')}
        desc={t('settings.recording.startMinimizedDesc')}
      >
        <Toggle on={prefs.startMinimized} onToggle={onStartMinimizedChange} />
      </SettingRow>
      <SettingRow
        label={t('settings.recording.autoCheckUpdatesLabel')}
        desc={t('settings.recording.autoCheckUpdatesDesc')}
      >
        <Toggle on={prefs.autoCheckUpdates} onToggle={onAutoCheckUpdatesChange} />
      </SettingRow>
      {capability.statusHint && (
        <div style={{ marginTop: 6, fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>
          {capability.statusHint}
        </div>
      )}
    </Collapsible>
    </>
  );
}

/// Wayland 引导 callout：告诉用户绑桌面环境快捷键到 `openless --toggle-dictation`。
/// 显示条件由父组件控制（mount 时 invoke `is_wayland_cli_mode` 拉状态后渲染）。
/// 文案逐桌面环境列出步骤，每段 ≤ 5 行，详细的命令在 README 里。
function WaylandHotkeyCallout() {
  const { t } = useTranslation();
  const [helpOpen, setHelpOpen] = useState(false);
  // 三条命令各自独立的"已复制"反馈。用 string 而非 boolean 数组，
  // 避免 stale state（重复点击不同按钮时旧 timer 把别人擦掉）。
  const [copiedCommand, setCopiedCommand] = useState<string | null>(null);

  const onCopy = useCallback(async (command: string) => {
    try {
      await navigator.clipboard.writeText(command);
      setCopiedCommand(command);
      // 1.5s 后还原按钮文案；同时校验仍是这条命令，避免被后点的覆盖。
      setTimeout(() => {
        setCopiedCommand(prev => (prev === command ? null : prev));
      }, 1500);
    } catch (err) {
      console.warn('[wayland-callout] clipboard write failed', err);
    }
  }, []);

  // 三条 CLI 命令 + 用途短标签。aeoform 在 #420 反馈 1.3.1-19 没提
  // --toggle-qa / --cancel-dictation，本次补全。
  const commandRows: Array<readonly [string, string]> = [
    ['openless --toggle-dictation', t('settings.recording.wayland.commandToggleDictationLabel')],
    ['openless --toggle-qa', t('settings.recording.wayland.commandToggleQaLabel')],
    ['openless --cancel-dictation', t('settings.recording.wayland.commandCancelDictationLabel')],
  ];

  const helpEntries: Array<readonly [string, string]> = [
    [t('settings.recording.wayland.gnomeTitle'), t('settings.recording.wayland.gnomeSteps')],
    [t('settings.recording.wayland.kdeTitle'), t('settings.recording.wayland.kdeSteps')],
    [t('settings.recording.wayland.hyprlandTitle'), t('settings.recording.wayland.hyprlandSteps')],
    [t('settings.recording.wayland.swayTitle'), t('settings.recording.wayland.swaySteps')],
  ];

  return (
    <div
      style={{
        marginTop: 10,
        marginBottom: 8,
        padding: '12px 14px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-warn-soft)',
        border: '0.5px solid rgba(217,119,6,0.22)',
      }}
    >
      <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-warn)', marginBottom: 4 }}>
        {t('settings.recording.wayland.calloutTitle')}
      </div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, marginBottom: 8 }}>
        {t('settings.recording.wayland.calloutBody')}
      </div>
      <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBottom: 8 }}>
        {commandRows.map(([command, label]) => (
          <div
            key={command}
            style={{ display: 'flex', alignItems: 'center', gap: 10 }}
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                padding: '8px 10px',
                borderRadius: 'var(--ol-r-md)',
                background: 'var(--ol-surface)',
                border: '0.5px solid var(--ol-line)',
                flex: 1,
                minWidth: 0,
              }}
            >
              <code
                style={{
                  flex: 1,
                  minWidth: 0,
                  fontSize: 12,
                  fontFamily: 'ui-monospace, SF Mono, Menlo, Consolas, monospace',
                  color: 'var(--ol-ink)',
                  userSelect: 'all',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {command}
              </code>
              <button
                type="button"
                onClick={() => onCopy(command)}
                style={{
                  padding: '4px 10px',
                  fontSize: 11,
                  fontWeight: 500,
                  border: '0.5px solid var(--ol-line-strong)',
                  borderRadius: 'var(--ol-r-sm)',
                  background: 'var(--ol-surface)',
                  color: 'var(--ol-ink-2)',
                  cursor: 'pointer',
                  fontFamily: 'inherit',
                  flexShrink: 0,
                }}
              >
                {copiedCommand === command
                  ? t('settings.recording.wayland.copyButtonCopied')
                  : t('settings.recording.wayland.copyButton')}
              </button>
            </div>
            <span
              style={{
                fontSize: 11,
                color: 'var(--ol-ink-3)',
                whiteSpace: 'nowrap',
                flexShrink: 0,
              }}
            >
              {label}
            </span>
          </div>
        ))}
      </div>
      <button
        type="button"
        onClick={() => setHelpOpen(prev => !prev)}
        style={{
          padding: 0,
          background: 'transparent',
          border: 0,
          color: 'var(--ol-warn)',
          fontSize: 11.5,
          fontWeight: 500,
          cursor: 'pointer',
          fontFamily: 'inherit',
        }}
      >
        {helpOpen ? '▾ ' : '▸ '}
        {t('settings.recording.wayland.helpToggle')}
      </button>
      {helpOpen && (
        <div style={{ marginTop: 8, display: 'flex', flexDirection: 'column', gap: 8 }}>
          {helpEntries.map(([title, body]) => (
            <div key={title}>
              <div style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--ol-ink-2)', marginBottom: 2 }}>
                {title}
              </div>
              <div
                style={{
                  fontSize: 11,
                  color: 'var(--ol-ink-3)',
                  lineHeight: 1.55,
                  whiteSpace: 'pre-line',
                }}
              >
                {body}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function HotkeyRecorder({
  binding,
  onCommit,
}: {
  binding: HotkeyBinding;
  onCommit: (codes: string[]) => void;
}) {
  const { t } = useTranslation();
  const [recording, setRecording] = useState(false);
  const [draftCodes, setDraftCodes] = useState<string[]>([]);
  const recorderStateRef = useRef(createHotkeyRecorderState());
  const recordingRef = useRef(false);

  const resetRecording = () => {
    recordingRef.current = false;
    recorderStateRef.current = createHotkeyRecorderState();
    setDraftCodes([]);
    setRecording(false);
  };

  const commitCodes = (codes: string[]) => {
    const ordered = orderHotkeyCodes(codes);
    resetRecording();
    onCommit(ordered);
  };

  const startRecording = () => {
    recordingRef.current = true;
    recorderStateRef.current = createHotkeyRecorderState();
    setDraftCodes([]);
    setRecording(true);
  };

  useEffect(() => {
    if (!recording) return undefined;

    const stopEvent = (event: Event) => {
      event.preventDefault();
      event.stopPropagation();
    };

    const applyHotkeyCode = (code: string, pressed: boolean) => {
      if (!recordingRef.current) return;
      const next = updateHotkeyRecorderState(recorderStateRef.current, code, pressed);
      recorderStateRef.current = next.state;
      setDraftCodes(next.state.draftCodes);
      if (next.commitCodes) commitCodes(next.commitCodes);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      stopEvent(event);
      if (event.key === 'Escape' || event.code === 'Escape') {
        resetRecording();
        return;
      }
      const code = normalizeKeyboardHotkeyCode(event);
      if (!code) return;
      applyHotkeyCode(code, true);
    };

    const onKeyUp = (event: KeyboardEvent) => {
      stopEvent(event);
      if (!recordingRef.current) return;
      if (event.key === 'Escape' || event.code === 'Escape') {
        resetRecording();
        return;
      }
      const code = normalizeKeyboardHotkeyCode(event);
      if (!code) return;
      applyHotkeyCode(code, false);
    };

    const onMouseDown = (event: MouseEvent) => {
      const code = mouseButtonToHotkeyCode(event.button);
      if (!code) return;
      stopEvent(event);
      applyHotkeyCode(code, true);
    };

    const onMouseUp = (event: MouseEvent) => {
      const code = mouseButtonToHotkeyCode(event.button);
      if (!code) return;
      stopEvent(event);
      applyHotkeyCode(code, false);
    };

    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('keyup', onKeyUp, true);
    window.addEventListener('mousedown', onMouseDown, true);
    window.addEventListener('mouseup', onMouseUp, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('keyup', onKeyUp, true);
      window.removeEventListener('mousedown', onMouseDown, true);
      window.removeEventListener('mouseup', onMouseUp, true);
    };
  }, [recording]);

  const label = recording
    ? draftCodes.length > 0
      ? draftCodes.map(getHotkeyCodeLabel).join('+')
      : t('settings.recording.hotkeyRecording')
    : getHotkeyBindingLabel(binding);
  const hasKeys = getHotkeyBindingCodes(binding).length > 0;

  return (
    <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
      <button
        type="button"
        onClick={startRecording}
        style={{
          ...hotkeyRecorderButtonStyle,
          borderColor: recording ? 'var(--ol-blue)' : 'var(--ol-line-strong)',
          color: recording ? 'var(--ol-blue)' : 'var(--ol-ink)',
        }}
      >
        <span style={hotkeyRecorderLabelStyle}>{label}</span>
        {!recording && hasKeys && (
          <span
            role="button"
            tabIndex={0}
            aria-label={t('settings.recording.hotkeyClear')}
            onClick={event => {
              event.stopPropagation();
              onCommit([]);
            }}
            onKeyDown={event => {
              if (event.key === 'Enter' || event.key === ' ') {
                event.preventDefault();
                event.stopPropagation();
                onCommit([]);
              }
            }}
            style={hotkeyClearButtonStyle}
          >
            <Icon name="x" size={11} strokeWidth={2} />
          </span>
        )}
      </button>
    </div>
  );
}

function MicrophonePickerDialog({
  devices,
  selectedName,
  onClose,
  onRefresh,
  loading,
  onSelect,
}: {
  devices: MicrophoneDevice[];
  selectedName: string;
  onClose: () => void;
  onRefresh: () => void;
  loading: boolean;
  onSelect: (name: string) => void;
}) {
  const { t } = useTranslation();
  const [pickedName, setPickedName] = useState(selectedName);
  const [previewName, setPreviewName] = useState(selectedName);
  const [level, setLevel] = useState(0);
  const [hoveredName, setHoveredName] = useState<string | null>(null);
  const [pressedName, setPressedName] = useState<string | null>(null);
  const [monitorError, setMonitorError] = useState<string | null>(null);
  const monitorQueueRef = useRef<Promise<void>>(Promise.resolve());

  const enqueueMonitorTask = useCallback((task: () => Promise<void>) => {
    const next = monitorQueueRef.current.catch(() => undefined).then(task);
    monitorQueueRef.current = next.catch(() => undefined);
    return next;
  }, []);

  useEffect(() => {
    setPickedName(selectedName);
    setPreviewName(selectedName);
  }, [selectedName]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    let timer: number | undefined;
    setLevel(0);
    setMonitorError(null);

    async function start() {
      await enqueueMonitorTask(async () => {
        try {
          if (isTauri) {
            const { listen } = await import('@tauri-apps/api/event');
            if (cancelled) return;
            const stopListening = await listen<{ level: number }>('microphone:level', event => {
              setLevel(Math.max(0, Math.min(1, event.payload.level ?? 0)));
            });
            if (cancelled) {
              stopListening();
              return;
            }
            unlisten = stopListening;
            await startMicrophoneLevelMonitor(previewName);
            if (cancelled) {
              unlisten?.();
              unlisten = undefined;
              await stopMicrophoneLevelMonitor();
            }
          } else {
            const tick = window.setInterval(() => {
              setLevel(0.25 + Math.random() * 0.55);
            }, 120);
            if (cancelled) {
              window.clearInterval(tick);
              return;
            }
            unlisten = () => window.clearInterval(tick);
          }
        } catch (err) {
          console.warn('[settings] microphone level monitor failed', err);
          if (!cancelled) {
            setMonitorError(err instanceof Error ? err.message : String(err));
          }
        }
      });
    }

    timer = window.setTimeout(() => {
      void start();
    }, 140);
    return () => {
      cancelled = true;
      if (timer !== undefined) {
        window.clearTimeout(timer);
      }
      void enqueueMonitorTask(async () => {
        unlisten?.();
        unlisten = undefined;
        await stopMicrophoneLevelMonitor();
      });
    };
  }, [enqueueMonitorTask, previewName]);

  const rows = [
    {
      id: 'default',
      name: '',
      label: t('settings.recording.microphoneDefault'),
      desc: t('settings.recording.microphoneDefaultDesc'),
      isDefault: false,
    },
    ...devices.map((device, index) => ({
      id: `${device.name}-${index}`,
      name: device.name,
      label: device.name,
      desc: device.isDefault ? t('settings.recording.microphoneSystemDefault') : '',
      isDefault: device.isDefault,
    })),
  ];

  return (
    <div
      role="presentation"
      onClick={onClose}
      style={{
        position: 'fixed',
        inset: 0,
        zIndex: 40,
        display: 'grid',
        placeItems: 'center',
        background: 'rgba(0,0,0,0.32)',
        animation: 'olMicPickerFadeIn 120ms ease-out',
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        onClick={e => e.stopPropagation()}
        style={{
          width: 450,
          maxWidth: 'calc(100vw - 48px)',
          borderRadius: 'var(--ol-r-xl)',
          background: 'var(--ol-surface)',
          border: '0.5px solid var(--ol-line-strong)',
          boxShadow: 'var(--ol-shadow-xl)',
          padding: 24,
          animation: 'olMicPickerPopIn 160ms cubic-bezier(.2,.8,.2,1)',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, marginBottom: 10 }}>
          <div style={{ fontSize: 18, fontWeight: 650 }}>{t('settings.recording.microphoneDialogTitle')}</div>
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
            <button
              type="button"
              onClick={onRefresh}
              disabled={loading}
              style={{
                border: 0,
                borderRadius: 999,
                background: 'transparent',
                color: loading ? 'var(--ol-ink-4)' : 'var(--ol-ink-3)',
                cursor: 'default',
                display: 'inline-flex',
                alignItems: 'center',
                justifyContent: 'center',
                width: 28,
                height: 28,
                opacity: loading ? 0.65 : 1,
                transition: 'background 0.16s var(--ol-motion-quick), opacity 0.16s var(--ol-motion-quick)',
              }}
              onMouseEnter={e => {
                if (!loading) e.currentTarget.style.background = 'var(--ol-line-soft)';
              }}
              onMouseLeave={e => (e.currentTarget.style.background = 'transparent')}
              title={t('common.refresh')}
            >
              <Icon
                name="refresh"
                size={14}
                style={{ animation: loading ? 'olMicPickerSpin 800ms linear infinite' : undefined }}
              />
            </button>
            <button
              type="button"
              onClick={onClose}
              style={{
                border: 0,
                borderRadius: 999,
                background: 'transparent',
                color: 'var(--ol-ink-3)',
                cursor: 'default',
                display: 'inline-flex',
                alignItems: 'center',
                justifyContent: 'center',
                width: 28,
                height: 28,
                transition: 'background 0.16s var(--ol-motion-quick)',
              }}
              onMouseEnter={e => (e.currentTarget.style.background = 'var(--ol-line-soft)')}
              onMouseLeave={e => (e.currentTarget.style.background = 'transparent')}
              title={t('common.close')}
            >
              <Icon name="close" size={14} />
            </button>
          </div>
        </div>
        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, marginBottom: 18 }}>
          {t('settings.recording.microphoneDialogDesc')}
        </div>
        {monitorError && (
          <div style={{ fontSize: 11.5, color: 'var(--ol-err)', lineHeight: 1.45, marginBottom: 12 }}>
            {t('settings.recording.microphoneMonitorError', { message: monitorError })}
          </div>
        )}
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          {rows.map(row => {
            const active = pickedName === row.name;
            const previewing = previewName === row.name;
            const hovered = hoveredName === row.name;
            const pressed = pressedName === row.name;
            return (
              <button
                key={row.id}
                type="button"
                onMouseEnter={() => {
                  setHoveredName(row.name);
                }}
                onMouseLeave={() => {
                  setHoveredName(null);
                  setPressedName(null);
                }}
                onMouseDown={() => setPressedName(row.name)}
                onMouseUp={() => setPressedName(null)}
                onFocus={() => {
                  setHoveredName(row.name);
                }}
                onBlur={() => setHoveredName(null)}
                onClick={() => {
                  setPickedName(row.name);
                  setPreviewName(row.name);
                  onSelect(row.name);
                }}
                style={{
                  display: 'grid',
                  gridTemplateColumns: '1fr auto',
                  gap: 14,
                  alignItems: 'center',
                  width: '100%',
                  padding: '14px 16px',
                  borderRadius: 'var(--ol-r-md)',
                  border: active ? '1px solid var(--ol-blue)' : '0.5px solid var(--ol-line-strong)',
                  background: active
                    ? 'var(--ol-blue-soft)'
                    : hovered
                      ? 'var(--ol-line-soft)'
                      : 'var(--ol-surface)',
                  boxShadow: active
                    ? '0 0 0 3px var(--ol-blue-ring)'
                    : hovered
                      ? 'var(--ol-shadow-md)'
                      : 'var(--ol-shadow-sm)',
                  color: 'var(--ol-ink)',
                  cursor: 'default',
                  textAlign: 'left',
                  transform: pressed ? 'scale(0.992)' : hovered ? 'translateY(-1px)' : 'translateY(0)',
                  transition: 'background 140ms ease, border-color 140ms ease, box-shadow 160ms ease, transform 120ms ease',
                }}
              >
                <span style={{ minWidth: 0 }}>
                  <span style={{ display: 'block', fontSize: 13, fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {row.label}
                  </span>
                  {row.desc && (
                    <span style={{ display: 'block', fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 3 }}>
                      {row.desc}
                    </span>
                  )}
                </span>
                <LevelMeter level={previewing ? level : 0} />
              </button>
            );
          })}
        </div>
        <style>
          {`
            @keyframes olMicPickerFadeIn {
              from { opacity: 0; }
              to { opacity: 1; }
            }
            @keyframes olMicPickerPopIn {
              from { opacity: 0; transform: translateY(8px) scale(.985); }
              to { opacity: 1; transform: translateY(0) scale(1); }
            }
            @keyframes olMicPickerSpin {
              from { transform: rotate(0deg); }
              to { transform: rotate(360deg); }
            }
          `}
        </style>
      </div>
    </div>
  );
}

function inferLegacyTrigger(codes: string[], fallback: HotkeyTrigger): HotkeyTrigger {
  if (codes.includes('ControlRight')) return 'rightControl';
  if (codes.includes('ControlLeft')) return 'leftControl';
  if (codes.includes('AltRight')) return 'rightAlt';
  if (codes.includes('AltLeft')) return 'leftOption';
  if (codes.includes('MetaRight')) return 'rightCommand';
  if (codes.includes('Fn')) return 'fn';
  if (codes.includes('MouseMiddle')) return 'mouseMiddle';
  if (codes.includes('Mouse4')) return 'mouseBack';
  if (codes.includes('Mouse5')) return 'mouseForward';
  return fallback;
}

function normalizeKeyboardHotkeyCode(event: KeyboardEvent): string | null {
  if (event.key === 'Fn' || event.code === 'Fn') return 'Fn';
  if (event.key === 'FnLock' || event.code === 'FnLock') return 'FnLock';
  const code = event.code === 'OSLeft' ? 'MetaLeft' : event.code === 'OSRight' ? 'MetaRight' : event.code;
  if (SUPPORTED_HOTKEY_CODES.has(code)) return code;
  if (/^Key[A-Z]$/.test(code)) return code;
  if (/^Digit[0-9]$/.test(code)) return code;
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (/^Numpad[0-9]$/.test(code)) return code;
  return null;
}

function mouseButtonToHotkeyCode(button: number): string | null {
  if (button === 1) return 'MouseMiddle';
  if (button === 3) return 'Mouse4';
  if (button === 4) return 'Mouse5';
  return null;
}

const SUPPORTED_HOTKEY_CODES = new Set([
  'ControlLeft', 'ControlRight', 'AltLeft', 'AltRight', 'ShiftLeft', 'ShiftRight',
  'MetaLeft', 'MetaRight', 'CapsLock', 'ScrollLock', 'Pause', 'PrintScreen',
  'Backspace', 'Tab', 'Enter', 'Space', 'Insert', 'Delete', 'Home', 'End',
  'PageUp', 'PageDown', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight',
  'ContextMenu', 'NumpadAdd', 'NumpadSubtract', 'NumpadMultiply', 'NumpadDivide',
  'NumpadDecimal', 'NumpadEnter', 'Backquote', 'Minus', 'Equal', 'BracketLeft',
  'BracketRight', 'Backslash', 'Semicolon', 'Quote', 'Comma', 'Period', 'Slash',
  'Fn', 'FnLock',
]);

function LevelMeter({ level }: { level: number }) {
  const amplified = Math.min(1, Math.max(0, level * 4.5));
  const bars = [0.25, 0.5, 0.75, 1, 0.75, 0.5];
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4, height: 32 }}>
      {bars.map((weight, index) => {
        const intensity = Math.min(1, amplified * (0.85 + weight * 0.35));
        const height = 6 + intensity * (20 * weight);
        return (
          <span
            key={`${weight}-${index}`}
            style={{
              width: 5,
              height,
              borderRadius: 999,
              background: intensity > 0.08 ? 'var(--ol-blue)' : 'var(--ol-line)',
              opacity: 0.35 + intensity * 0.65,
              transition: 'height 70ms linear, opacity 90ms ease, background 120ms ease',
            }}
          />
        );
      })}
    </span>
  );
}

// 不存进 prefs：autostart 状态由 OS 持有（mac LaunchAgent plist / linux .desktop /
// windows HKCU\Run），prefs 缓存反而会与 OS 真相不一致。issue #194。
function AutostartRow() {
  const { t } = useTranslation();
  const [enabled, setEnabled] = useState(false);
  const [loaded, setLoaded] = useState(false);
  // 切 plist / 注册表失败时给用户看的错误。null = 没有失败/上次操作已成功。
  // 不渲染等于把失败吞掉 —— Windows 写 HKCU\Run 被组策略拦、macOS 写
  // LaunchAgent plist 权限不够 都是真实可能。issue #194。
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri) {
      setLoaded(true);
      return;
    }
    let cancelled = false;
    autostartIsEnabled()
      .then((v: boolean) => {
        if (!cancelled) {
          setEnabled(v);
          setLoaded(true);
        }
      })
      .catch((err: unknown) => {
        console.error('[autostart] isEnabled failed', err);
        if (!cancelled) setLoaded(true);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const onToggle = async (next: boolean) => {
    setEnabled(next);
    setError(null);
    try {
      if (!isTauri) return;
      if (next) await autostartEnable();
      else await autostartDisable();
    } catch (err) {
      console.error('[autostart] toggle failed', err);
      setEnabled(!next);
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <SettingRow
      label={t('settings.recording.startupAtBoot')}
      desc={t('settings.recording.startupAtBootDesc')}
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
        {loaded ? <Toggle on={enabled} onToggle={onToggle} /> : null}
        {error && (
          <div style={{ fontSize: 11, color: 'var(--ol-err)', marginTop: 4, lineHeight: 1.5 }}>
            {t('settings.recording.startupAtBootError', { message: error })}
          </div>
        )}
      </div>
    </SettingRow>
  );
}

function LlmThinkingToggle({ enabled, onToggle }: { enabled: boolean; onToggle: (next: boolean) => void }) {
  const { t } = useTranslation();
  return (
    <div
      title={t('settings.providers.thinkingModeHint')}
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 6,
        paddingLeft: 2,
        whiteSpace: 'nowrap',
      }}
    >
      <Toggle on={enabled} onToggle={onToggle} />
      <span style={{ fontSize: 11.5, color: enabled ? 'var(--ol-blue)' : 'var(--ol-ink-4)' }}>
        {enabled ? t('settings.providers.thinkingModeOn') : t('settings.providers.thinkingModeOff')}
      </span>
    </div>
  );
}

function ProviderDisclosure({ title, desc, children }: { title: string; desc?: string; children: ReactNode }) {
  return (
    <details style={{ borderTop: '0.5px solid var(--ol-line-soft)', marginTop: 2 }}>
      <summary
        style={{
          cursor: 'pointer',
          padding: '13px 0',
          color: 'var(--ol-ink-3)',
          fontSize: 12.5,
          fontWeight: 500,
        }}
      >
        {title}
        {desc && (
          <span style={{ display: 'block', margin: '4px 0 0 16px', color: 'var(--ol-ink-4)', fontSize: 11.5, fontWeight: 400, lineHeight: 1.5 }}>
            {desc}
          </span>
        )}
      </summary>
      <div style={{ paddingBottom: 4 }}>{children}</div>
    </details>
  );
}

function volcengineServiceLabel(resourceId: string | null | undefined, t: ReturnType<typeof useTranslation>['t']): string {
  switch (resourceId) {
    case 'volc.seedasr.sauc.duration':
      return t('settings.providers.services.seedDuration');
    case 'volc.seedasr.sauc.concurrent':
      return t('settings.providers.services.seedConcurrent');
    case 'volc.bigasr.sauc.concurrent':
      return t('settings.providers.services.bigConcurrent');
    case 'volc.bigasr.sauc.duration':
    case null:
    case undefined:
    case '':
      return t('settings.providers.services.bigDuration');
    default:
      return t('settings.providers.services.custom');
  }
}

const LLM_PRESETS = [
  {
    id: 'ark',
    nameKey: 'ark',
    baseUrl: 'https://ark.cn-beijing.volces.com/api/v3',
    modelPlaceholder: 'doubao-1-5-lite-32k-250115',
  },
  {
    id: 'deepseek',
    nameKey: 'deepseek',
    baseUrl: 'https://api.deepseek.com/v1',
    modelPlaceholder: 'deepseek-v4-flash',
  },
  {
    id: 'siliconflow',
    nameKey: 'siliconflow',
    baseUrl: 'https://api.siliconflow.cn/v1',
    modelPlaceholder: 'Qwen/Qwen2.5-7B-Instruct',
  },
  {
    id: 'openai',
    nameKey: 'openai',
    baseUrl: 'https://api.openai.com/v1',
    modelPlaceholder: 'gpt-4o',
  },
  {
    // 谷歌官方 Gemini API（原生 generateContent，不走 OpenAI 兼容 shim）。
    // baseUrl 末尾 /v1beta 是当前 Generally Available 的 path（ai.google.dev/api）。
    // 后端 llm_gemini.rs 会拼成 `{baseUrl}/models/{model}:generateContent`，
    // 并按 Gemini 原生通道级 thinkingConfig 关闭或压低思考，不在前端维护模型适配表。
    // 模型列表用 ProviderTools「拉取模型」按钮取，
    // 由 commands.rs::fetch_provider_models 识别 generativelanguage 域名后按 Gemini shape 解析。
    id: 'gemini',
    nameKey: 'gemini',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta',
    modelPlaceholder: 'gemini-2.5-flash',
  },
  {
    id: 'codex_oauth',
    nameKey: 'codexOAuth',
    baseUrl: '',
    modelPlaceholder: 'gpt-5.3-codex-spark',
  },
  {
    id: 'mimo',
    nameKey: 'mimo',
    baseUrl: 'https://api.xiaomimimo.com/v1',
    modelPlaceholder: 'xiaomi/mimo-v2-flash',
  },
  {
    id: 'cometapi',
    nameKey: 'cometapi',
    baseUrl: 'https://api.cometapi.com/v1',
    modelPlaceholder: 'gpt-4o',
  },
  {
    id: 'openrouterFree',
    nameKey: 'openrouterFree',
    baseUrl: 'https://openrouter.ai/api/v1',
    modelPlaceholder: 'qwen/qwen3-coder:free',
  },
  {
    id: 'alibabaCoding',
    nameKey: 'alibabaCoding',
    baseUrl: 'https://coding-intl.dashscope.aliyuncs.com/v1',
    modelPlaceholder: 'qwen3-coder-plus',
  },
  {
    id: 'codingPlanX',
    nameKey: 'codingPlanX',
    baseUrl: 'https://api.codingplanx.ai/v1',
    modelPlaceholder: 'gpt-5-mini',
  },
  {
    id: 'custom',
    nameKey: 'custom',
    baseUrl: '',
    modelPlaceholder: '',
  },
] as const;

type LlmPresetId = typeof LLM_PRESETS[number]['id'];

const ASR_DEFAULT_RESOURCE_ID = 'volc.bigasr.sauc.duration';

// `volcengine` / `bailian` 走自建流式客户端；其余走 OpenAI 兼容
// `/audio/transcriptions`（`coordinator.rs::is_whisper_compatible_provider`）。
// 新增兼容厂商：
//   1. 在这里加一项 `{ id, nameKey, baseUrl, model }`；
//   2. `coordinator.rs::is_whisper_compatible_provider` 加同名 id；
//   3. 在 i18n 的 `settings.providers.presets.<nameKey>` 加文案。
// `AsrPresetId` 定义在 settings/shared.ts，AdvancedSection / ProvidersSection 共用同一份。
const ASR_PRESETS: ReadonlyArray<{ id: AsrPresetId; nameKey: string; baseUrl: string; model: string }> = [
  { id: 'morewater', nameKey: 'asrMorewater', baseUrl: 'wss://api.morewater.vip/asr/v3/sauc/bigmodel', model: '' },
  { id: 'volcengine',   nameKey: 'asrVolcengine',   baseUrl: '',                                              model: ''                              },
  { id: 'bailian',      nameKey: 'asrBailian',     baseUrl: 'wss://dashscope.aliyuncs.com/api-ws/v1/inference/', model: 'fun-asr-realtime'             },
  { id: 'siliconflow',  nameKey: 'asrSiliconflow',  baseUrl: 'https://api.siliconflow.cn/v1',                  model: 'FunAudioLLM/SenseVoiceSmall' },
  { id: 'zhipu',        nameKey: 'asrZhipu',        baseUrl: 'https://open.bigmodel.cn/api/paas/v4',           model: 'glm-asr-2512'                },
  { id: 'groq',         nameKey: 'asrGroq',         baseUrl: 'https://api.groq.com/openai/v1',                 model: 'whisper-large-v3-turbo'      },
  { id: 'whisper',      nameKey: 'asrWhisper',      baseUrl: 'https://api.openai.com/v1',                      model: 'whisper-1'                   },
  { id: 'foundry-local-whisper', nameKey: 'asrFoundryLocalWhisper', baseUrl: '',                              model: ''                              },
  // 本地 Qwen3-ASR：无 baseUrl/model 配置，模型在「模型设置」页下载与切换。
  { id: 'local-qwen3',  nameKey: 'asrLocalQwen3',   baseUrl: '',                                              model: ''                              },
];

function ProvidersSection({ onOpenSection }: { onOpenSection: (section: SettingsSectionId) => void }) {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  // `*Provider` 立即跟随 <select> 改动（受控组件必须实时反映用户输入）；
  // `committed*Provider` 才决定 CredentialField 的 key，仅在后端 active
  // 切换 + 默认值写完后再 commit。两者拆开是为了同时满足：
  //   - <select> 立刻显示用户的选择（issue #220 P2：codex 指出受控选不应等 await）
  //   - CredentialField 不要在后端 active 切完前 remount（issue #219：避免读到旧 entry）
  // `*SwitchSeq` 是 stale-write 守卫：用户 100ms 内连点两次时，先发的请求晚到不
  // 会覆盖后发的 commit。
  const [llmProvider, setLlmProvider] = useState<LlmPresetId>('ark');
  const [asrProvider, setAsrProvider] = useState<AsrPresetId>('volcengine');
  const [committedLlmProvider, setCommittedLlmProvider] = useState<LlmPresetId>('ark');
  const [committedAsrProvider, setCommittedAsrProvider] = useState<AsrPresetId>('volcengine');
  const [credentialsStatus, setCredentialsStatus] = useState<CredentialsStatus | null>(null);
  const llmSwitchSeqRef = useRef(0);
  const asrSwitchSeqRef = useRef(0);
  const [llmModelRevision, setLlmModelRevision] = useState(0);
  const [asrModelRevision, setAsrModelRevision] = useState(0);
  const os = detectOS();
  // 主 ASR 下拉只列云端选项；本地推理（local-qwen3 / foundry-local-whisper）
  // 移到「高级」标签页，防止新手误开 CPU 推理。详见 AdvancedSection。
  const visibleAsrPresets = ASR_PRESETS.filter(
    p => p.id !== 'foundry-local-whisper' && p.id !== 'local-qwen3',
  );

  const refreshCredentialsStatus = useCallback(async () => {
    try {
      setCredentialsStatus(await getCredentials());
    } catch (error) {
      console.error('[settings] failed to refresh provider status', error);
    }
  }, []);

  useEffect(() => {
    void refreshCredentialsStatus();
  }, [refreshCredentialsStatus]);

  useEffect(() => {
    if (!prefs) return;
    const knownLlm = LLM_PRESETS.find(x => x.id === prefs.activeLlmProvider);
    const llmId = knownLlm ? knownLlm.id : 'custom';
    setLlmProvider(llmId);
    setCommittedLlmProvider(llmId);
    // ASR 在 ALL ASR_PRESETS 里查（不是 visibleAsrPresets）——本地选项虽然
    // 从下拉里藏起来了，但若用户曾在「高级」里启用过 local-qwen3，主 Card
    // 仍要识别出 active 是本地，并切到「正在使用本地 ASR」的 notice 渲染。
    const knownAsr = ASR_PRESETS.find(x => x.id === prefs.activeAsrProvider);
    const asrId = knownAsr ? knownAsr.id : 'volcengine';
    setAsrProvider(asrId);
    setCommittedAsrProvider(asrId);
  }, [prefs, os]);

  // issue #219 / #220 P2：
  //   1. 立刻 setLlmProvider —— 受控 <select> 必须反映用户最新选择。
  //   2. 用 seq 守卫每个 await：用户连点两次时旧请求晚到也不会盖掉新选择。
  //   3. 仅 setCommittedLlmProvider 之后 CredentialField 才 remount 读新 entry，
  //      此时后端 root.active.llm 已经是 id，lookup_account 落到正确 entry。
  //   4. endpoint/model 默认值仅在该 provider entry 该字段为空时才填，不覆盖用户自定义。
  const onLlmProviderChange = async (id: LlmPresetId) => {
    setLlmProvider(id);
    const seq = ++llmSwitchSeqRef.current;
    emitSaved('saving', t('common.saving'));
    try {
      await setActiveLlmProvider(id);
      if (seq !== llmSwitchSeqRef.current) return;
      if (prefs) {
        const next = { ...prefs, activeLlmProvider: id };
        await updatePrefs(next);
        if (seq !== llmSwitchSeqRef.current) return;
      }
      const preset = LLM_PRESETS.find(p => p.id === id);
      // 修 bug：所有 LLM provider 共用 `ark.endpoint` / `ark.model_id` 一对凭据槽
      // （persistence.rs 没做 per-provider 隔离）。旧逻辑只在槽空时填默认值，
      // 老用户切换 preset 时槽里早有旧值——dropdown 看着切了，polish 实际还是
      // 打老 endpoint。改成：切到任何非 custom 预设都强制覆盖 endpoint 与 model
      // 到该预设的默认值，让"切换"真切到位。custom 预设没有默认值，跳过。
      if (preset && preset.id !== 'custom') {
        if (preset.baseUrl) {
          await setCredential('ark.endpoint', preset.baseUrl);
          if (seq !== llmSwitchSeqRef.current) return;
        }
        if (preset.modelPlaceholder) {
          await setCredential('ark.model_id', preset.modelPlaceholder);
          if (seq !== llmSwitchSeqRef.current) return;
        }
      }
      setCommittedLlmProvider(id);
      void refreshCredentialsStatus();
      emitSaved('saved', t('common.saved'));
    } catch (err) {
      // seq 守卫：只有当前 call 还是最新时才把 saving 翻成 failed；
      // 旧 call 早被 newer call 的 emitSaved('saving') 覆盖，再叠 failed 会
      // 把 newer 正在跑的 saving 假伪成失败。
      if (seq === llmSwitchSeqRef.current) {
        emitSaved('failed', t('common.operationFailed'));
      }
      throw err;
    }
  };

  const onLlmThinkingToggle = (enabled: boolean) => {
    if (!prefs) return;
    void updatePrefs(current => ({ ...current, llmThinkingEnabled: enabled })).catch(error => {
      console.error('[settings] failed to update LLM thinking mode', error);
      emitSaved('failed', t('common.operationFailed'));
    });
  };

  const onAsrProviderChange = async (id: AsrPresetId) => {
    setAsrProvider(id);
    const seq = ++asrSwitchSeqRef.current;
    emitSaved('saving', t('common.saving'));
    try {
      await setActiveAsrProvider(id);
      if (seq !== asrSwitchSeqRef.current) return;
      if (prefs) {
        const next = { ...prefs, activeAsrProvider: id };
        await updatePrefs(next);
        if (seq !== asrSwitchSeqRef.current) return;
      }
      // OpenAI 兼容厂商首次切换时预填 baseUrl / model 默认值，省得用户必踩
      // 「跨厂商 model 名根本不一样」的坑；但用户已自定义后就不再覆盖。
      // volcengine 走另一套凭据，跳过。
      const preset = ASR_PRESETS.find(p => p.id === id);
      if (preset && preset.baseUrl) {
        const existing = await readCredential('asr.endpoint');
        if (seq !== asrSwitchSeqRef.current) return;
        if (!existing) {
          await setCredential('asr.endpoint', preset.baseUrl);
          if (seq !== asrSwitchSeqRef.current) return;
        }
      }
      if (preset && preset.model) {
        const existing = await readCredential('asr.model');
        if (seq !== asrSwitchSeqRef.current) return;
        if (!existing) {
          await setCredential('asr.model', preset.model);
          if (seq !== asrSwitchSeqRef.current) return;
        }
      }
      setCommittedAsrProvider(id);
      void refreshCredentialsStatus();
      emitSaved('saved', t('common.saved'));
    } catch (err) {
      // seq 守卫同上 onLlmProviderChange：旧 call 不要把 newer call 的 saving
      // 伪造成 failed。
      if (seq === asrSwitchSeqRef.current) {
        emitSaved('failed', t('common.operationFailed'));
      }
      throw err;
    }
  };

  // preset 决定 placeholder 与 default —— 必须跟着 committed*Provider 走，
  // 否则受控 <select> 立刻切到新厂商，但凭据字段还在显示旧 entry，placeholder
  // 会先于实际数据切换、视觉上对不上。
  const preset = LLM_PRESETS.find(p => p.id === committedLlmProvider) ?? LLM_PRESETS[LLM_PRESETS.length - 1];
  const codexOAuthSelected = committedLlmProvider === 'codex_oauth';
  const asrPreset = visibleAsrPresets.find(p => p.id === committedAsrProvider);
  const usesVolcengineProtocol = committedAsrProvider === 'volcengine' || committedAsrProvider === 'morewater';
  const asrResourceDefault = committedAsrProvider === 'morewater' ? 'volc.seedasr.sauc.duration' : ASR_DEFAULT_RESOURCE_ID;
  const volcengineAuthMode = credentialsStatus?.activeAsrProvider === committedAsrProvider && usesVolcengineProtocol
    ? credentialsStatus.asrAuthMode
    : 'missing';
  const volcengineService = volcengineServiceLabel(credentialsStatus?.asrResourceId, t);
  const volcengineUsesLegacyAuth = shouldShowVolcengineLegacyAuthCredentials(volcengineAuthMode);
  const asrIsLocal = committedAsrProvider === 'local-qwen3' || committedAsrProvider === 'foundry-local-whisper';
  const llmBasicFields = getProviderBasicFields('llm', committedLlmProvider);
  const asrBasicFields = getProviderBasicFields('asr', committedAsrProvider, volcengineAuthMode);
  return (
    <>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.6, marginBottom: 10 }}>
        {t('settings.providers.credentialStorageNotice')}
      </div>
      <Card>
        <div style={{ marginBottom: 10 }}>
          <div style={{ fontSize: 13, fontWeight: 600 }}>{t('settings.providers.llmTitle')}</div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 2 }}>
            {t('settings.providers.llmDesc')}
          </div>
        </div>
        <SettingRow label={t('settings.providers.providerLabel')}>
          <SelectLite
            value={llmProvider}
            onChange={next => onLlmProviderChange(next as LlmPresetId)}
            options={LLM_PRESETS.map(p => ({
              value: p.id,
              label: t(`settings.providers.presets.${p.nameKey}`),
            }))}
            ariaLabel={t('settings.providers.providerLabel')}
            style={{ ...inputStyle, maxWidth: 200 }}
          />
        </SettingRow>
        {llmBasicFields.endpoint === 'editable' && (
          <CredentialField
            key={`${committedLlmProvider}:endpoint`}
            label={t('settings.providers.baseUrlLabel')}
            account="ark.endpoint"
            placeholder={preset.baseUrl || 'https://your-endpoint/v1'}
            defaultValue={preset.baseUrl || undefined}
          />
        )}
        {llmBasicFields.apiKey && (
          <CredentialField
            key={`${committedLlmProvider}:api_key`}
            label={t('settings.providers.apiKeyLabel')}
            account="ark.api_key"
            mono
            mask
            onSaved={refreshCredentialsStatus}
          />
        )}
        {codexOAuthSelected && (
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.6, margin: '2px 0 10px' }}>
            {t('settings.providers.codexOAuthNotice')}
          </div>
        )}
        <ProviderDisclosure
          title={t('settings.providers.advancedConfigurationTitle')}
          desc={t('settings.providers.advancedConfigurationDesc')}
        >
          <CredentialField key={`${committedLlmProvider}:model:${llmModelRevision}`} label={t('settings.providers.modelLabel')} account="ark.model_id"
            placeholder={preset.modelPlaceholder || 'model-name'} mono
            defaultValue={preset.modelPlaceholder || undefined}
            normalizeValue={committedLlmProvider === 'ark' ? normalizeArkLlmModelId : undefined}
          />
          <SettingRow label={t('settings.providers.thinkingModeLabel')} desc={t('settings.providers.thinkingModeHint')}>
            <LlmThinkingToggle
              enabled={prefs?.llmThinkingEnabled ?? false}
              onToggle={onLlmThinkingToggle}
            />
          </SettingRow>
          <ProviderTools key={committedLlmProvider} kind="llm" modelAccount="ark.model_id" onModelSelected={() => setLlmModelRevision(v => v + 1)} />
        </ProviderDisclosure>
      </Card>

      <Card>
        <div style={{ marginBottom: 10 }}>
          <div style={{ fontSize: 13, fontWeight: 600 }}>{t('settings.providers.asrTitle')}</div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 2 }}>{t('settings.providers.asrDesc')}</div>
        </div>
        <SettingRow label={t('settings.providers.providerLabel')}>
          {(() => {
            const isLocked =
              committedAsrProvider === 'local-qwen3' ||
              committedAsrProvider === 'foundry-local-whisper';
            const selectedValue: AsrPresetId = isLocked ? committedAsrProvider : asrProvider;
            // 跨机器同步异常兜底：committed 是本地但不在 visibleAsrPresets 里时，受控
            // select 会回退到首项造成假象 —— 补一个 disabled option 让 select 找到当前值。
            const anomalousLocal: AsrPresetId | null =
              isLocked && !visibleAsrPresets.some(p => p.id === committedAsrProvider)
                ? committedAsrProvider
                : null;
            const anomalousNameKey = anomalousLocal === 'local-qwen3'
              ? 'asrLocalQwen3'
              : anomalousLocal === 'foundry-local-whisper'
                ? 'asrFoundryLocalWhisper'
                : null;
            return (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, alignItems: 'flex-start', minWidth: 0 }}>
                <SelectLite
                  value={selectedValue}
                  disabled={isLocked}
                  onChange={next => onAsrProviderChange(next as AsrPresetId)}
                  options={[
                    ...visibleAsrPresets.map(p => ({
                      value: p.id,
                      label: t(`settings.providers.presets.${p.nameKey}`),
                    })),
                    ...(anomalousLocal && anomalousNameKey
                      ? [{
                          value: anomalousLocal,
                          label: t(`settings.providers.presets.${anomalousNameKey}`),
                          disabled: true,
                        }]
                      : []),
                  ]}
                  ariaLabel={t('settings.providers.providerLabel')}
                  style={{ ...inputStyle, maxWidth: 200 }}
                />
                {isLocked && (
                  <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>
                    {t('settings.providers.asrProviderTakenOver')}
                  </div>
                )}
              </div>
            );
          })()}
        </SettingRow>
        {asrBasicFields.endpoint === 'managed' && (
          <SettingRow label={t('settings.providers.baseUrlLabel')}>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 3, minHeight: 32, justifyContent: 'center' }}>
              <span style={{ fontSize: 12.5, color: 'var(--ol-ink-2)' }}>{t('settings.providers.endpointManaged')}</span>
              <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)' }}>{volcengineService}</span>
            </div>
          </SettingRow>
        )}
        {asrBasicFields.endpoint === 'editable' && (
          <CredentialField
            key={`${committedAsrProvider}:endpoint`}
            label={t('settings.providers.baseUrlLabel')}
            account="asr.endpoint"
            placeholder={asrPreset?.baseUrl || 'https://api.openai.com/v1'}
            defaultValue={asrPreset?.baseUrl || undefined}
          />
        )}
        {asrBasicFields.apiKey && (
          <CredentialField
            key={`${committedAsrProvider}:api_key`}
            label={usesVolcengineProtocol
              ? t('settings.providers.volcengineApiKeyLabel')
              : t('settings.providers.apiKeyLabel')}
            account="asr.api_key"
            mono
            mask
            warning={usesVolcengineProtocol ? volcengineAsrCredentialWarning(t) : undefined}
            onSaved={refreshCredentialsStatus}
          />
        )}
        {usesVolcengineProtocol && volcengineUsesLegacyAuth && (
          <SettingRow label={t('settings.providers.credentialLabel')}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10, minHeight: 32, flexWrap: 'wrap' }}>
              <Pill tone="ok" size="sm">{t('settings.providers.credentialConfigured')}</Pill>
              <span style={{ fontSize: 12.5, color: 'var(--ol-ink-2)' }}>
                {t('settings.providers.legacyCredentialActive')}
              </span>
            </div>
          </SettingRow>
        )}
        {!asrIsLocal && (
          <ProviderDisclosure
            title={t('settings.providers.advancedConfigurationTitle')}
            desc={t('settings.providers.advancedConfigurationDesc')}
          >
            {usesVolcengineProtocol ? (
              <>
                <ProviderTools
                  kind="asr"
                  modelAccount="volcengine.resource_id"
                  onModelSelected={() => { void refreshCredentialsStatus(); }}
                  modelDisplayLabel={model => volcengineServiceLabel(model, t)}
                  label={t('settings.providers.modelToolsTitle')}
                  desc={t('settings.providers.modelToolsDesc')}
                />
                <ProviderDisclosure
                  title={t('settings.providers.compatibilityTitle')}
                  desc={t('settings.providers.compatibilityDesc')}
                >
                  {volcengineUsesLegacyAuth && (
                    <>
                      <CredentialField
                        key={`${committedAsrProvider}:advanced-api_key`}
                        label={t('settings.providers.volcengineApiKeyLabel')}
                        account="asr.api_key"
                        mono
                        mask
                        warning={volcengineAsrCredentialWarning(t)}
                        onSaved={refreshCredentialsStatus}
                      />
                      <CredentialField
                        key={`${committedAsrProvider}:app_key`}
                        label={t('settings.providers.volcengineAppKeyLabel')}
                        account="volcengine.app_key"
                        mono
                        mask
                        onSaved={refreshCredentialsStatus}
                      />
                      <CredentialField
                        key={`${committedAsrProvider}:access_key`}
                        label={t('settings.providers.volcengineAccessKeyLabel')}
                        account="volcengine.access_key"
                        mono
                        mask
                        onSaved={refreshCredentialsStatus}
                      />
                    </>
                  )}
                  <CredentialField
                    key={`${committedAsrProvider}:resource_id`}
                    label={t('settings.providers.volcengineResourceIdLabel')}
                    account="volcengine.resource_id"
                    mono
                    placeholder={asrResourceDefault}
                    defaultValue={asrResourceDefault}
                    onSaved={refreshCredentialsStatus}
                  />
                </ProviderDisclosure>
              </>
            ) : (
              <>
                <CredentialField key={`${committedAsrProvider}:model:${asrModelRevision}`} label={t('settings.providers.modelLabel')} account="asr.model"
                  placeholder={asrPreset?.model || 'whisper-1'} />
                {committedAsrProvider === 'bailian' && (
                  <CredentialField
                    key={`${committedAsrProvider}:vocabulary_id`}
                    label={t('settings.providers.bailianVocabularyIdLabel')}
                    account="asr.vocabulary_id"
                    mono
                    placeholder="vocab-..."
                  />
                )}
                <ProviderTools kind="asr" modelAccount="asr.model" onModelSelected={() => setAsrModelRevision(v => v + 1)} />
              </>
            )}
          </ProviderDisclosure>
        )}
      </Card>
      <ProviderDisclosure
        title={t('settings.providers.diagnosticsTitle')}
        desc={t('settings.providers.diagnosticsDesc')}
      >
        <ProviderDoctorSummary onOpenSection={onOpenSection} />
      </ProviderDisclosure>
    </>
  );
}


type ProviderDoctorLoadState = 'loading' | 'ready' | 'error';
type ProviderToolStatus = 'idle' | 'loading' | 'success' | 'empty' | 'error';
type ModelCallableStatus = 'unknown' | 'verified' | 'failed';
type ProviderSetupStepStatus = 'loading' | 'done' | 'active' | 'blocked' | 'idle';
type ProviderVerificationProgress = {
  current: number;
  total: number;
  verified: number;
  failed: number;
};

const DEFAULT_ARK_LITE_MODEL = 'doubao-1-5-lite-32k-250115';

function normalizeArkLlmModelId(value: string): string {
  const trimmed = value.trim();
  return trimmed.toLowerCase() === DEFAULT_ARK_LITE_MODEL ? DEFAULT_ARK_LITE_MODEL : trimmed;
}

function ProviderDoctorSummary({ onOpenSection }: { onOpenSection: (section: SettingsSectionId) => void }) {
  const { t } = useTranslation();
  const [loadState, setLoadState] = useState<ProviderDoctorLoadState>('loading');
  const [activeAction, setActiveAction] = useState<'refresh' | 'verifyLlm' | null>(null);
  const [doctor, setDoctor] = useState<ProviderDoctorStatus | null>(null);
  const [hotkey, setHotkey] = useState<HotkeyStatus | null>(null);
  const [permissions, setPermissions] = useState<{ microphone: PermissionStatus | null; accessibility: PermissionStatus | null }>({
    microphone: null,
    accessibility: null,
  });

  const refresh = useCallback(async (verifyLlm = false) => {
    setActiveAction(verifyLlm ? 'verifyLlm' : 'refresh');
    setLoadState('loading');
    try {
      const [credentials, model, history, hotkeyStatus, microphone, accessibility] = await Promise.all([
        getCredentials(),
        readCredential('ark.model_id'),
        listHistory().catch(() => [] as DictationSession[]),
        getHotkeyStatus().catch(() => null),
        checkMicrophonePermission().catch(() => 'denied' as PermissionStatus),
        checkAccessibilityPermission().catch(() => 'denied' as PermissionStatus),
      ]);
      setHotkey(hotkeyStatus);
      setPermissions({ microphone, accessibility });

      let callable: ProviderDoctorModelCallable = 'unknown';
      let lastErrorKind = inferDoctorErrorKind(credentials, history);
      let userMessage = doctorUserMessage(lastErrorKind, t);

      if (verifyLlm && credentials.llmConfigured) {
        try {
          await validateProviderCredentials('llm');
          callable = 'verified';
          lastErrorKind = 'none';
          userMessage = t('settings.providers.doctor.messageModelVerified');
        } catch (error) {
          callable = 'failed';
          lastErrorKind = classifyProviderDoctorError(error);
          userMessage = providerErrorMessage(error, t);
        }
      }

      const next: ProviderDoctorStatus = {
        asrConfigured: credentials.asrConfigured,
        llmConfigured: credentials.llmConfigured,
        llmDefaultModel: model || DEFAULT_ARK_LITE_MODEL,
        llmDefaultModelCallable: callable,
        lastErrorKind,
        userMessage,
      };
      setDoctor(next);
      setLoadState('ready');
    } catch (error) {
      console.error('[settings] provider doctor failed', error);
      setDoctor(null);
      setLoadState('error');
    } finally {
      setActiveAction(null);
    }
  }, [t]);

  useEffect(() => {
    void refresh(false);
  }, [refresh]);

  const micOk = permissionGranted(permissions.microphone);
  const accessibilityOk = permissionGranted(permissions.accessibility);
  const hotkeyOk = hotkey?.state === 'installed';
  const busy = loadState === 'loading' || activeAction !== null;
  const verifyingLlm = activeAction === 'verifyLlm';
  const verifyLlmDisabled = busy || doctor?.llmConfigured === false;
  const doctorMessage = verifyingLlm
    ? t('settings.providers.doctor.messageVerifyingModel')
    : doctor?.userMessage || t('settings.providers.doctor.messageChecking');
  const doctorMessageColor = verifyingLlm
    ? 'var(--ol-ink-4)'
    : doctor?.lastErrorKind === 'none' ? 'var(--ol-ok)' : 'var(--ol-warn)';

  return (
    <Card style={{ marginBottom: 12 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 12, marginBottom: 12 }}>
        <div>
          <div style={{ fontSize: 13, fontWeight: 600 }}>{t('settings.providers.doctor.title')}</div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.55, marginTop: 2 }}>
            {t('settings.providers.doctor.desc')}
          </div>
        </div>
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', justifyContent: 'flex-end' }}>
          <button
            onClick={() => void refresh(false)}
            style={{ ...miniBtnStyle, ...(busy ? miniBtnDisabledStyle : null) }}
            disabled={busy}
          >
            {t('settings.providers.doctor.refresh')}
          </button>
          <button
            onClick={() => void refresh(true)}
            style={{ ...miniBtnStyle, ...(verifyLlmDisabled ? miniBtnDisabledStyle : null) }}
            disabled={verifyLlmDisabled}
            aria-busy={verifyingLlm}
          >
            {verifyingLlm ? t('settings.providers.doctor.verifyLlmRunning') : t('settings.providers.doctor.verifyLlm')}
          </button>
        </div>
      </div>
      {loadState === 'error' ? (
        <div style={{ fontSize: 12, color: 'var(--ol-warn)', lineHeight: 1.5 }}>{t('settings.providers.doctor.loadFailed')}</div>
      ) : (
        <>
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4, minmax(0, 1fr))', gap: 8 }}>
            <DoctorStatusCell label={t('settings.providers.doctor.asr')} ok={doctor?.asrConfigured === true} loading={loadState === 'loading'} />
            <DoctorStatusCell label={t('settings.providers.doctor.llm')} ok={doctor?.llmConfigured === true} loading={loadState === 'loading'} />
            <DoctorStatusCell label={t('settings.providers.doctor.permissions')} ok={micOk && accessibilityOk} loading={loadState === 'loading'} />
            <DoctorStatusCell label={t('settings.providers.doctor.hotkey')} ok={hotkeyOk} loading={loadState === 'loading'} />
          </div>
          <div style={{ marginTop: 10, display: 'flex', flexDirection: 'column', gap: 5, fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>
            <span>{t('settings.providers.doctor.defaultModel', { model: doctor?.llmDefaultModel || DEFAULT_ARK_LITE_MODEL })}</span>
            <span>{t(`settings.providers.doctor.callable.${doctor?.llmDefaultModelCallable ?? 'unknown'}`)}</span>
            <span style={{ color: doctorMessageColor }}>
              {doctorMessage}
            </span>
          </div>
          <ProviderSetupPath
            doctor={doctor}
            loading={loadState === 'loading'}
            microphoneOk={micOk}
            accessibilityOk={accessibilityOk}
            hotkeyOk={hotkeyOk}
            onOpenSection={onOpenSection}
          />
        </>
      )}
    </Card>
  );
}

function ProviderSetupPath({
  doctor,
  loading,
  microphoneOk,
  accessibilityOk,
  hotkeyOk,
  onOpenSection,
}: {
  doctor: ProviderDoctorStatus | null;
  loading: boolean;
  microphoneOk: boolean;
  accessibilityOk: boolean;
  hotkeyOk: boolean;
  onOpenSection: (section: SettingsSectionId) => void;
}) {
  const { t } = useTranslation();
  const speechReady = doctor?.asrConfigured === true;
  const systemReady = microphoneOk && accessibilityOk && hotkeyOk;
  const trialReady = speechReady && systemReady;
  const action = providerSetupAction({
    loading,
    speechReady,
    microphoneOk,
    accessibilityOk,
    hotkeyOk,
    trialReady,
    onOpenSection,
  });
  const steps: Array<{ id: 'speech' | 'system' | 'trial'; status: ProviderSetupStepStatus }> = [
    { id: 'speech', status: loading ? 'loading' : speechReady ? 'done' : 'blocked' },
    { id: 'system', status: loading ? 'loading' : systemReady ? 'done' : 'blocked' },
    { id: 'trial', status: loading ? 'loading' : trialReady ? 'active' : 'idle' },
  ];
  const titleKey = loading
    ? 'settings.providers.setup.loadingTitle'
    : trialReady
      ? 'settings.providers.setup.readyTitle'
      : 'settings.providers.setup.blockedTitle';
  const descKey = loading
    ? 'settings.providers.setup.loadingDesc'
    : trialReady
      ? 'settings.providers.setup.readyDesc'
      : 'settings.providers.setup.blockedDesc';

  return (
    <div
      style={{
        marginTop: 12,
        padding: '12px 13px',
        borderRadius: 'var(--ol-r-md)',
        background: trialReady ? 'var(--ol-ok-soft)' : 'var(--ol-blue-soft)',
        border: `0.5px solid ${trialReady ? 'rgba(16,185,129,0.22)' : 'var(--ol-blue-ring)'}`,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, marginBottom: 10 }}>
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 3 }}>
            {t(titleKey)}
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', lineHeight: 1.5 }}>
            {t(descKey)}
          </div>
        </div>
        {action && (
          <Btn size="sm" variant={action.variant} icon={action.icon} onClick={action.onClick}>
            {t(action.labelKey)}
          </Btn>
        )}
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 8 }}>
        {steps.map(step => (
          <ProviderSetupStep key={step.id} id={step.id} status={step.status} />
        ))}
      </div>
    </div>
  );
}

function ProviderSetupStep({ id, status }: { id: 'speech' | 'system' | 'trial'; status: ProviderSetupStepStatus }) {
  const { t } = useTranslation();
  const tone = providerSetupStepTone(status);
  return (
    <div
      style={{
        minWidth: 0,
        borderRadius: 'var(--ol-r-md)',
        border: `0.5px solid ${tone.border}`,
        background: tone.bg,
        padding: '9px 10px',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 6, marginBottom: 4 }}>
        <span style={{ width: 7, height: 7, borderRadius: 999, background: tone.color, flexShrink: 0 }} />
        <span style={{ fontSize: 11.5, fontWeight: 700, color: 'var(--ol-ink-2)' }}>
          {t(`settings.providers.setup.steps.${id}.title`)}
        </span>
        <span style={{ marginLeft: 'auto', fontSize: 10, color: tone.color, fontWeight: 700 }}>
          {t(`settings.providers.setup.status.${status}`)}
        </span>
      </div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.4 }}>
        {t(`settings.providers.setup.steps.${id}.desc`)}
      </div>
    </div>
  );
}

function providerSetupAction({
  loading,
  speechReady,
  microphoneOk,
  accessibilityOk,
  hotkeyOk,
  trialReady,
  onOpenSection,
}: {
  loading: boolean;
  speechReady: boolean;
  microphoneOk: boolean;
  accessibilityOk: boolean;
  hotkeyOk: boolean;
  trialReady: boolean;
  onOpenSection: (section: SettingsSectionId) => void;
}): { labelKey: string; icon: string; variant: 'primary' | 'blue' | 'ghost' | 'soft'; onClick: () => void } | null {
  if (loading) return null;
  if (!speechReady) return null;
  if (!microphoneOk || !accessibilityOk) {
    return {
      labelKey: 'settings.providers.setup.actions.openPermissions',
      icon: 'settings',
      variant: 'blue',
      onClick: () => onOpenSection('permissions'),
    };
  }
  if (!hotkeyOk) {
    return {
      labelKey: 'settings.providers.setup.actions.openShortcuts',
      icon: 'cmd',
      variant: 'blue',
      onClick: () => onOpenSection('shortcuts'),
    };
  }
  if (trialReady) {
    return {
      labelKey: 'settings.providers.setup.actions.backToOverview',
      icon: 'mic',
      variant: 'blue',
      onClick: () => window.dispatchEvent(new CustomEvent(NAVIGATE_OVERVIEW_EVENT)),
    };
  }
  return null;
}

function providerSetupStepTone(status: ProviderSetupStepStatus): { color: string; bg: string; border: string } {
  if (status === 'done') return { color: 'var(--ol-ok)', bg: 'var(--ol-ok-soft)', border: 'rgba(16,185,129,0.20)' };
  if (status === 'active') return { color: 'var(--ol-blue)', bg: 'var(--ol-blue-soft)', border: 'var(--ol-blue-ring)' };
  if (status === 'blocked') return { color: 'var(--ol-warn)', bg: 'var(--ol-warn-soft)', border: 'rgba(245,158,11,0.24)' };
  if (status === 'loading') return { color: 'var(--ol-ink-4)', bg: 'var(--ol-surface-2)', border: 'var(--ol-line)' };
  return { color: 'var(--ol-ink-4)', bg: 'var(--ol-surface)', border: 'var(--ol-line)' };
}

function DoctorStatusCell({ label, ok, loading }: { label: string; ok: boolean; loading: boolean }) {
  const { t } = useTranslation();
  return (
    <div style={{ padding: 10, borderRadius: 'var(--ol-r-md)', border: '0.5px solid var(--ol-line)', background: 'var(--ol-surface-2)', minWidth: 0 }}>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', marginBottom: 6 }}>{label}</div>
      <Pill tone={loading ? 'default' : ok ? 'ok' : 'outline'} size="sm">
        {loading ? t('settings.permissions.checking') : ok ? t('settings.providers.doctor.ok') : t('settings.providers.doctor.needsAttention')}
      </Pill>
    </div>
  );
}

function permissionGranted(status: PermissionStatus | null): boolean {
  return status === 'granted' || status === 'notApplicable';
}

function inferDoctorErrorKind(credentials: CredentialsStatus, history: DictationSession[]): ProviderDoctorLastErrorKind {
  if (!credentials.asrConfigured) return 'endpoint_empty';
  const latestError = latestErroredSession(history)?.errorCode;
  if (!latestError) return 'none';
  return classifyProviderDoctorMessage(latestError);
}

function latestErroredSession(history: DictationSession[]): DictationSession | null {
  return history
    .filter(session => session.insertStatus === 'failed' || Boolean(session.errorCode))
    .reduce<DictationSession | null>((latest, session) => {
      if (!latest) return session;
      return new Date(session.createdAt).getTime() > new Date(latest.createdAt).getTime() ? session : latest;
    }, null);
}

function classifyProviderDoctorError(error: unknown): ProviderDoctorLastErrorKind {
  const message = error instanceof Error ? error.message : String(error);
  return classifyProviderDoctorMessage(message);
}

function classifyProviderDoctorMessage(message: string): ProviderDoctorLastErrorKind {
  const lower = message.toLowerCase();
  if (lower.includes('modelnotopen') || lower.includes('model_not_open') || lower.includes('model not open')) return 'model_not_open';
  if (lower.includes('401') || lower.includes('authentication')) return 'authentication';
  if (lower.includes('403') || message.includes('凭据被拒')) return 'forbidden';
  if (lower.includes('endpoint')) return 'endpoint_empty';
  if (lower.includes('timeout') || message.includes('超时')) return 'timeout';
  if (lower.includes('network')) return 'network';
  return 'none';
}

function doctorUserMessage(kind: ProviderDoctorLastErrorKind, t: ReturnType<typeof useTranslation>['t']): string {
  return t(`settings.providers.doctor.messages.${kind}`);
}

function ProviderTools({
  kind,
  modelAccount,
  onModelSelected,
  modelsEnabled = true,
  modelDisplayLabel,
  label,
  desc,
}: {
  kind: 'llm' | 'asr';
  modelAccount: string;
  onModelSelected: () => void;
  modelsEnabled?: boolean;
  modelDisplayLabel?: (model: string) => string;
  label?: string;
  desc?: string;
}) {
  const { t } = useTranslation();
  const [verifiedModels, setVerifiedModels] = useState<string[]>([]);
  const [selectedModel, setSelectedModel] = useState('');
  const [modelCallableStatus, setModelCallableStatus] = useState<ModelCallableStatus>('unknown');
  const [status, setStatus] = useState<ProviderToolStatus>('idle');
  const [message, setMessage] = useState('');
  const [progress, setProgress] = useState<ProviderVerificationProgress | null>(null);
  const [stopRequested, setStopRequested] = useState(false);
  const stopRefreshRef = useRef(false);

  const setResult = (next: ProviderToolStatus, nextMessage: string) => {
    setStatus(next);
    setMessage(nextMessage);
  };

  const validate = async () => {
    setVerifiedModels([]);
    setSelectedModel('');
    setProgress(null);
    setStopRequested(false);
    stopRefreshRef.current = false;
    setModelCallableStatus('unknown');
    setResult('loading', t('settings.providers.validating'));
    try {
      const result = await validateProviderCredentials(kind);
      setModelCallableStatus(result.ok ? 'verified' : 'failed');
      setResult(result.ok ? 'success' : 'error', t('settings.providers.validateSuccess'));
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if ((kind === 'llm' && message === 'llmModelMissing') || (kind === 'asr' && message === 'asrModelMissing')) {
        setModelCallableStatus('unknown');
        setResult('empty', t('settings.providers.modelMissing'));
        return;
      }
      if (message === 'modelsEmpty') {
        setModelCallableStatus('unknown');
        setResult('empty', t('settings.providers.modelsEmpty'));
        return;
      }
      setModelCallableStatus('failed');
      setResult('error', providerErrorMessage(error, t));
    }
  };

  const loadModels = async () => {
    setVerifiedModels([]);
    setSelectedModel('');
    setProgress(null);
    setStopRequested(false);
    stopRefreshRef.current = false;
    setModelCallableStatus('unknown');
    setResult('loading', t('settings.providers.loadingModels'));
    let originalModel: string | null = null;
    try {
      originalModel = normalizeModelOption((await readCredential(modelAccount)) ?? '');
      const result = await listProviderModels(kind);
      const modelsToVerify = uniqueModels([originalModel ?? '', ...result.models]);
      if (modelsToVerify.length === 0) {
        setVerifiedModels([]);
        setResult('empty', t('settings.providers.modelsEmpty'));
        return;
      }

      const verified: string[] = [];
      let failed = 0;
      setProgress({ current: 0, total: modelsToVerify.length, verified: 0, failed: 0 });
      for (const [index, model] of modelsToVerify.entries()) {
        if (stopRefreshRef.current) break;
        setProgress({ current: index + 1, total: modelsToVerify.length, verified: verified.length, failed });
        setResult('loading', t('settings.providers.modelsVerifyingProgress', {
          current: index + 1,
          total: modelsToVerify.length,
          verified: verified.length,
        }));
        const ok = await verifyModelCandidate(kind, modelAccount, model);
        if (ok) verified.push(model);
        else failed += 1;
        setVerifiedModels([...verified]);
        if (ok && verified.length === 1) setSelectedModel(model);
        setProgress({ current: index + 1, total: modelsToVerify.length, verified: verified.length, failed });
      }

      const preferredModel = originalModel && verified.includes(originalModel) ? originalModel : verified[0] ?? '';
      setVerifiedModels(verified);
      setSelectedModel(preferredModel);
      setModelCallableStatus(verified.length > 0 ? 'verified' : 'unknown');
      setProgress(null);
      setResult(
        verified.length > 0 ? 'success' : 'empty',
        stopRefreshRef.current
          ? t('settings.providers.modelsRefreshStopped', { count: verified.length, hidden: failed })
          : verified.length > 0
            ? t('settings.providers.modelsLoadedDetailed', { count: verified.length, hidden: failed })
            : t('settings.providers.modelsEmptyChecked', { checked: modelsToVerify.length }),
      );
    } catch (error) {
      setVerifiedModels([]);
      setModelCallableStatus('unknown');
      setProgress(null);
      setResult('error', providerErrorMessage(error, t));
    } finally {
      setStopRequested(false);
      stopRefreshRef.current = false;
      await restoreProviderModel(modelAccount, originalModel);
    }
  };

  const stopRefresh = () => {
    stopRefreshRef.current = true;
    setStopRequested(true);
    setResult('loading', t('settings.providers.modelsStopping'));
  };

  const applyModel = async (model: string) => {
    const displayModel = modelDisplayLabel ? modelDisplayLabel(model) : model;
    setProgress(null);
    setModelCallableStatus('unknown');
    setResult('loading', t('common.saving'));
    let previousModel: string | null = null;
    try {
      previousModel = await readCredential(modelAccount);
      await setCredential(modelAccount, model);
    } catch (error) {
      setResult('error', providerErrorMessage(error, t));
      return;
    }

    setResult('loading', t('settings.providers.validating'));
    try {
      const result = await validateProviderCredentials(kind);
      setModelCallableStatus(result.ok ? 'verified' : 'failed');
      if (!result.ok) {
        await restoreProviderModel(modelAccount, previousModel);
        setResult('error', t('settings.providers.modelSavedValidateFailed', { model: displayModel, reason: t('common.operationFailed') }));
        return;
      }
      setSelectedModel(model);
      onModelSelected();
      setResult(
        'success',
        t('settings.providers.modelSavedValidateSuccess', { model: displayModel })
      );
    } catch (error) {
      await restoreProviderModel(modelAccount, previousModel);
      setModelCallableStatus('failed');
      setResult('error', t('settings.providers.modelSavedValidateFailed', { model: displayModel, reason: providerErrorMessage(error, t) }));
    }
  };

  const callableMessage =
    modelCallableStatus === 'verified'
      ? t('settings.providers.modelCallableVerified')
      : modelCallableStatus === 'failed'
        ? t('settings.providers.modelCallableFailed')
        : t('settings.providers.modelCallableUnknown');
  const progressPercent = progress && progress.total > 0
    ? Math.min(100, Math.round((progress.current / progress.total) * 100))
    : 0;
  const selectPlaceholder = status === 'loading'
    ? t('settings.providers.selectModelLoading')
    : t('settings.providers.selectModel');

  return (
    <SettingRow
      label={label ?? t('settings.providers.toolsLabel')}
      desc={desc ?? (modelsEnabled ? t('settings.providers.toolsDesc') : t('settings.providers.validateDesc'))}
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 8, width: '100%', maxWidth: 420 }}>
        <div style={{ display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
          <button onClick={validate} style={miniBtnStyle} disabled={status === 'loading'}>{t('settings.providers.validate')}</button>
          {modelsEnabled && (
            status === 'loading' && progress ? (
              <button onClick={stopRefresh} style={miniBtnStyle} disabled={stopRequested}>{t('settings.providers.stopModelsRefresh')}</button>
            ) : (
              <button onClick={loadModels} style={miniBtnStyle} disabled={status === 'loading'}>{t('settings.providers.fetchModels')}</button>
            )
          )}
        </div>
        {modelsEnabled && (
          <>
            <SelectLite
              value={selectedModel}
              onChange={applyModel}
              disabled={status === 'loading' || verifiedModels.length === 0}
              options={verifiedModels.map(model => ({
                value: model,
                label: modelDisplayLabel ? modelDisplayLabel(model) : model,
              }))}
              placeholder={selectPlaceholder}
              ariaLabel={t('settings.providers.selectModel')}
              style={{ ...inputStyle, width: '100%', maxWidth: 420 }}
            />
            {verifiedModels.length > 0 && (
              <span style={{ fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.4 }}>
                {t('settings.providers.modelsVerifiedVisible', { count: verifiedModels.length })}
              </span>
            )}
            {status === 'loading' && progress && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 5 }}>
                <div style={{ height: 6, borderRadius: 999, background: 'var(--ol-line-soft)', overflow: 'hidden' }}>
                  <div
                    style={{
                      width: `${progressPercent}%`,
                      height: '100%',
                      borderRadius: 999,
                      background: 'var(--ol-blue)',
                      transition: 'width 0.18s var(--ol-motion-soft)',
                    }}
                  />
                </div>
                <span style={{ fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.4 }}>
                  {t('settings.providers.modelsProgressMeta')}
                </span>
              </div>
            )}
          </>
        )}
        {message && (
          <span style={{ fontSize: 11, color: status === 'error' ? 'var(--ol-warn)' : status === 'empty' ? 'var(--ol-ink-4)' : 'var(--ol-ok)', lineHeight: 1.4 }}>
            {message}
          </span>
        )}
        {selectedModel && (
          <span style={{ fontSize: 11, color: modelCallableStatus === 'failed' ? 'var(--ol-warn)' : modelCallableStatus === 'verified' ? 'var(--ol-ok)' : 'var(--ol-ink-4)', lineHeight: 1.4 }}>
            {callableMessage}
          </span>
        )}
      </div>
    </SettingRow>
  );
}

function uniqueModels(models: string[]): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const model of models.map(normalizeModelOption).filter(Boolean)) {
    const key = model.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    result.push(model);
  }
  return result;
}

function normalizeModelOption(model: string): string {
  const trimmed = model.trim();
  return trimmed.toLowerCase() === DEFAULT_ARK_LITE_MODEL ? DEFAULT_ARK_LITE_MODEL : trimmed;
}

async function verifyModelCandidate(kind: 'llm' | 'asr', modelAccount: string, model: string): Promise<boolean> {
  await setCredential(modelAccount, model);
  try {
    const result = await validateProviderCredentials(kind);
    return result.ok;
  } catch {
    return false;
  }
}

async function restoreProviderModel(modelAccount: string, model: string | null): Promise<void> {
  try {
    await setCredential(modelAccount, model ?? '');
  } catch (restoreError) {
    console.warn('[settings] failed to restore provider model after verification', restoreError);
  }
}

function providerErrorMessage(error: unknown, t: ReturnType<typeof useTranslation>['t']): string {
  const message = error instanceof Error ? error.message : String(error);
  if (message === 'volcengineAsrKeyLooksLikeArk') return t('settings.providers.volcengineArkKeyWarning');
  if (message === 'volcengineAsrUnauthorized') return t('settings.providers.volcengineUnauthorized');
  if (message.startsWith('providerHttpStatus:')) {
    const status = message.split(':')[1] || '?';
    if (status === '403') return t('settings.providers.providerForbidden');
    if (status === '401') return t('settings.providers.providerUnauthorized');
    return t('settings.providers.providerHttpStatus', { status });
  }
  if (message.includes('HTTP 401')) return t('settings.providers.providerUnauthorized');
  if (message.includes('HTTP 403')) return t('settings.providers.providerForbidden');
  if (message.includes('凭据被拒') || message.includes('403')) return t('settings.providers.providerForbidden');
  if (message === 'llmModelNotOpen' || message.includes('ModelNotOpen')) return t('settings.providers.modelNotOpen');
  if (message === 'endpointMustUseHttps') return t('settings.providers.endpointMustUseHttps');
  if (message === 'endpointInvalid') return t('settings.providers.endpointInvalid');
  if (message === 'providerResponseTooLarge') return t('settings.providers.responseTooLarge');
  if (message === 'asrInvalidJson') return t('settings.providers.asrInvalidJson');
  if (message === 'asrMissingTextField') return t('settings.providers.asrMissingTextField');
  if (message === 'providerNetworkError') return t('common.networkError');
  if (message === 'providerReadResponseFailed' || message === 'providerClientInitFailed') return t('common.operationFailed');
  if (message === 'providerRequestTimeout') return t('settings.providers.requestTimeout');
  if (message.includes('API Key')) return t('settings.providers.apiKeyMissing');
  if (message.includes('Endpoint')) return t('settings.providers.endpointMissing');
  if (message.includes('timeout') || message.includes('超时')) return t('settings.providers.requestTimeout');
  return t('common.operationFailed');
}

function volcengineAsrCredentialWarning(t: ReturnType<typeof useTranslation>['t']) {
  return (value: string) => value.trim().toLowerCase().startsWith('ark-')
    ? t('settings.providers.volcengineArkKeyWarning')
    : null;
}

type CredentialFieldStatus = 'idle' | 'saving' | 'saved' | 'readError' | 'saveError' | 'copied' | 'copyError';

interface CredentialFieldProps {
  label: string;
  account: string;
  placeholder?: string;
  mono?: boolean;
  mask?: boolean;
  defaultValue?: string;
  normalizeValue?: (value: string) => string;
  trailing?: ReactNode;
  warning?: (value: string) => string | null;
  suggestions?: Array<{ value: string; label: string }>;
  onSaved?: () => void | Promise<void>;
}

function CredentialField({ label, account, placeholder, mono, mask, defaultValue, normalizeValue, trailing, warning, suggestions, onSaved }: CredentialFieldProps) {
  const { t } = useTranslation();
  const [value, setValue] = useState('');
  const [revealed, setRevealed] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [status, setStatus] = useState<CredentialFieldStatus>('idle');
  const debounceRef = useRef<number | null>(null);
  const statusRef = useRef<number | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoaded(false);
    setDirty(false);
    setStatus('idle');
    setValue('');
    if (debounceRef.current) {
      clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    readCredential(account)
      .then(v => {
        if (cancelled) return;
        const raw = v ?? '';
        const normalized = normalizeValue ? normalizeValue(raw) : raw;
        setValue(normalized);
        setLoaded(true);
        if (raw && normalized !== raw) {
          void setCredential(account, normalized).catch(error => {
            console.error('[settings] failed to normalize credential', account, error);
          });
        }
      })
      .catch(error => {
        if (cancelled) return;
        console.error('[settings] failed to read credential', account, error);
        setLoaded(true);
        setStatus('readError');
      });
    return () => {
      cancelled = true;
    };
  }, [account, normalizeValue]);

  useEffect(() => {
    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
      if (statusRef.current) clearTimeout(statusRef.current);
    };
  }, []);

  // 改造：除 readError（持续错误，留在输入旁标识字段不可用）外，所有 saving / saved /
  //   saveError / copied / copyError 一律发到右上角 SavedToast。原内联文案太挤、跟其它
  //   页面 toast 风格不统一。
  const showTemporaryStatus = (next: CredentialFieldStatus) => {
    if (next === 'saving') {
      emitSaved('saving', t('common.saving'));
    } else if (next === 'saved') {
      emitSaved('saved', t('common.saved'));
    } else if (next === 'saveError') {
      emitSaved('failed', t('common.operationFailed'));
    } else if (next === 'copied') {
      emitSaved('saved', t('common.copied'));
    } else if (next === 'copyError') {
      emitSaved('failed', t('common.operationFailed'));
    }
    setStatus(next);
    if (statusRef.current) clearTimeout(statusRef.current);
    statusRef.current = window.setTimeout(() => setStatus('idle'), 1600);
  };

  const save = async (v: string, force = false) => {
    if (!loaded || (!dirty && !force)) return;
    setStatus('saving');
    emitSaved('saving', t('common.saving'));
    try {
      await setCredential(account, v);
      setDirty(false);
      showTemporaryStatus('saved');
      void onSaved?.();
    } catch (error) {
      console.error('[settings] failed to save credential', account, error);
      showTemporaryStatus('saveError');
    }
  };

  const setAndSave = (next: string, delay = 300) => {
    const v = normalizeValue ? normalizeValue(next) : next;
    setValue(v);
    if (!loaded) return;
    setDirty(true);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    debounceRef.current = window.setTimeout(() => save(v, true), delay);
  };

  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    setAndSave(e.target.value);
  };

  const onBlur = () => {
    if (!loaded || !dirty) return;
    if (debounceRef.current) {
      clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    save(value, true);
  };

  const fillDefault = async () => {
    if (!loaded || !defaultValue) return;
    const normalized = normalizeValue ? normalizeValue(defaultValue) : defaultValue;
    setValue(normalized);
    setDirty(true);
    await save(normalized, true);
  };

  const onCopy = async () => {
    if (!value || !loaded) return;
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error('Clipboard API unavailable');
      }
      await navigator.clipboard.writeText(value);
      showTemporaryStatus('copied');
    } catch (error) {
      console.error('[settings] failed to copy credential', account, error);
      showTemporaryStatus('copyError');
    }
  };

  const inputType = mask && !revealed ? 'password' : 'text';
  const disabled = !loaded;
  const warningText = loaded && warning ? warning(value) : null;

  return (
    <SettingRow label={label}>
      <div style={{ display: 'flex', gap: 6, alignItems: 'center', width: '100%', maxWidth: 520, flexWrap: 'wrap' }}>
        <input
          type={inputType}
          value={value}
          placeholder={loaded ? placeholder : t('common.loading')}
          onChange={handleChange}
          onBlur={onBlur}
          disabled={disabled}
          autoCapitalize={mono ? 'none' : undefined}
          autoCorrect={mono ? 'off' : undefined}
          spellCheck={mono ? false : undefined}
          style={{ ...inputStyle, minWidth: mono ? 220 : 0, fontFamily: mono ? 'var(--ol-font-mono)' : 'inherit' }}
        />
        {suggestions && suggestions.length > 0 && (
          <select
            aria-label={t('settings.providers.selectResourceId')}
            value={suggestions.some(option => option.value === value) ? value : ''}
            onChange={event => {
              if (event.target.value) setAndSave(event.target.value, 0);
            }}
            disabled={disabled}
            style={{ ...inputStyle, width: 188, flex: '0 0 188px', fontFamily: 'var(--ol-font-mono)' }}
          >
            <option value="">{t('settings.providers.selectResourceId')}</option>
            {suggestions.map(option => (
              <option key={option.value} value={option.value}>{option.label}</option>
            ))}
          </select>
        )}
        {defaultValue && !value && loaded && (
          <button onClick={fillDefault} title={t('settings.providers.fillDefault')} style={iconBtnStyle} disabled={!loaded}>
            <Icon name="check" size={13} />
          </button>
        )}
        {trailing}
        {mask && (
          <button
            onClick={() => setRevealed(r => !r)}
            title={revealed ? t('common.hide') : t('common.show')}
            style={iconBtnStyle}
            disabled={disabled}
          >
            <Icon name="eye" size={14} />
          </button>
        )}
        <button
          onClick={onCopy}
          title={t('common.copy')}
          style={iconBtnStyle}
          disabled={!value || disabled}
        >
          <Icon name="copy" size={14} />
        </button>
        {/* readError 是字段无法读取的持续错误，留在原位提示用户该字段不可用；
            其它瞬态状态（saving / saved / saveError / copied / copyError）都通过
            emitSaved 发到右上角统一 toast，不再内联占位。 */}
        {status === 'readError' && (
          <span
            style={{
              fontSize: 11,
              color: 'var(--ol-warn)',
              whiteSpace: 'nowrap',
            }}
          >
            {t('settings.providers.readFailed')}
          </span>
        )}
        {warningText && (
          <span
            style={{
              flexBasis: '100%',
              fontSize: 11.5,
              color: 'var(--ol-warn)',
              lineHeight: 1.45,
            }}
          >
            {warningText}
          </span>
        )}
      </div>
    </SettingRow>
  );
}

const miniBtnStyle: CSSProperties = {
  height: 32, padding: '0 10px',
  border: '0.5px solid var(--ol-line-strong)',
  borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface)',
  color: 'var(--ol-ink-2)', cursor: 'default', flexShrink: 0,
  fontSize: 12, fontWeight: 500,
  transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
};

const miniBtnDisabledStyle: CSSProperties = {
  opacity: 0.45,
  cursor: 'not-allowed',
};

const recordingHotkeyControlWidth = 178;

const hotkeyRecorderButtonStyle: CSSProperties = {
  width: recordingHotkeyControlWidth,
  height: 32,
  padding: '0 8px 0 11px',
  border: '0.5px solid var(--ol-line-strong)',
  borderRadius: 'var(--ol-r-md)',
  background: 'var(--ol-surface-2)',
  display: 'inline-flex',
  alignItems: 'center',
  justifyContent: 'space-between',
  gap: 8,
  fontFamily: 'var(--ol-font-mono)',
  fontSize: 12.5,
  cursor: 'default',
  transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
};

const recordingHotkeySegmentedStyle: CSSProperties = {
  width: recordingHotkeyControlWidth,
  display: 'inline-flex',
  padding: 2,
  borderRadius: 'var(--ol-r-md)',
  background: 'var(--ol-line-soft)',
};

const recordingHotkeyGroupStyle: CSSProperties = {
  display: 'grid',
  gridTemplateColumns: 'auto',
  rowGap: 10,
  justifyItems: 'start',
};

const recordingHotkeyLineStyle: CSSProperties = {
  display: 'grid',
  gridTemplateColumns: '64px auto',
  alignItems: 'center',
  columnGap: 10,
};

const recordingHotkeyFieldLabelStyle: CSSProperties = {
  fontSize: 12,
  color: 'var(--ol-ink-4)',
  textAlign: 'right',
  whiteSpace: 'nowrap',
};

const recordingHotkeyStatusStyle: CSSProperties = {
  marginLeft: 74,
  fontSize: 12,
  lineHeight: 1.3,
};

const hotkeyRecorderLabelStyle: CSSProperties = {
  minWidth: 0,
  overflow: 'hidden',
  textOverflow: 'ellipsis',
  whiteSpace: 'nowrap',
};

const hotkeyClearButtonStyle: CSSProperties = {
  width: 18,
  height: 18,
  borderRadius: 999,
  display: 'inline-flex',
  alignItems: 'center',
  justifyContent: 'center',
  flexShrink: 0,
  background: 'var(--ol-ink-5)',
  color: 'var(--ol-white)',
};

const iconBtnStyle: CSSProperties = {
  width: 32, height: 32,
  border: '0.5px solid var(--ol-line-strong)',
  borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface)',
  display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
  color: 'var(--ol-ink-3)', cursor: 'default', flexShrink: 0,
  transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
};






/// 本地 Qwen3-ASR 在 Settings → 服务商区里**不**让用户填空——展示当前激活模型
/// 是否已下载、列出所有已下载模型 + 删除按钮，并提示性能/质量预期，引导跳到
/// 「模型设置」页做下载。
function LocalAsrProviderHint({
  provider,
  selectedProvider,
}: {
  provider: 'local-qwen3' | 'foundry-local-whisper';
  selectedProvider: AsrPresetId;
}) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<LocalAsrSettings | null>(null);
  const [models, setModels] = useState<LocalAsrModelStatus[]>([]);
  const [loading, setLoading] = useState(true);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const refreshSeqRef = useRef(0);
  const providerStateRef = useRef({ provider, selectedProvider });
  providerStateRef.current = { provider, selectedProvider };

  const qwenReadyForFetch = () => {
    const state = providerStateRef.current;
    return state.provider === 'local-qwen3' && state.selectedProvider === 'local-qwen3';
  };

  const refresh = async (seq: number) => {
    try {
      const [s, list] = await Promise.all([getLocalAsrSettings(), listLocalAsrModels()]);
      if (seq !== refreshSeqRef.current) {
        return;
      }
      setSettings(s);
      setModels(list);
    } catch (err) {
      if (seq !== refreshSeqRef.current) {
        return;
      }
      console.warn('[settings] load local asr status failed', err);
    } finally {
      if (seq === refreshSeqRef.current) {
        setLoading(false);
      }
    }
  };

  const beginRefresh = () => {
    const seq = ++refreshSeqRef.current;
    setSettings(null);
    setModels([]);
    setDeletingId(null);
    if (provider !== selectedProvider) {
      setLoading(true);
      return;
    }
    if (provider === 'foundry-local-whisper') {
      setLoading(false);
      return;
    }
    setLoading(true);
    void refresh(seq);
  };

  useEffect(() => {
    beginRefresh();
    return () => {
      refreshSeqRef.current += 1;
    };
  }, [provider, selectedProvider]);

  const goToLocalAsr = () => {
    window.dispatchEvent(new CustomEvent(NAVIGATE_LOCAL_ASR_EVENT));
  };

  const handleDelete = async (modelId: string) => {
    const seq = refreshSeqRef.current;
    if (!qwenReadyForFetch()) {
      return;
    }
    setDeletingId(modelId);
    try {
      await deleteLocalAsrModel(modelId);
      if (seq !== refreshSeqRef.current || !qwenReadyForFetch()) {
        return;
      }
      beginRefresh();
    } catch (err) {
      console.warn('[settings] delete local model failed', err);
    } finally {
      if (seq === refreshSeqRef.current && provider === 'local-qwen3') {
        setDeletingId(null);
      }
    }
  };

  const hintKey = provider === 'foundry-local-whisper'
    ? 'settings.providers.foundryLocalAsrHint'
    : 'settings.providers.localAsrHint';

  if (loading) {
    return (
      <div style={{ padding: '12px 0', fontSize: 12.5, color: 'var(--ol-ink-4)' }}>
        {t('common.loading')}
      </div>
    );
  }

  const active = models.find(m => m.id === settings?.activeModel);
  const isReady = active?.isDownloaded ?? false;
  const downloaded = models.filter(m => m.isDownloaded);

  if (provider === 'foundry-local-whisper') {
    return (
      <div style={{ padding: '8px 0 4px', display: 'flex', flexDirection: 'column', gap: 12 }}>
        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
          {t(hintKey)}
        </div>
        <div>
          <Btn variant="ghost" size="sm" onClick={goToLocalAsr}>
            {t('settings.providers.localAsrManage')}
          </Btn>
        </div>
      </div>
    );
  }

  return (
    <div style={{ padding: '8px 0 4px', display: 'flex', flexDirection: 'column', gap: 12 }}>
      {/* 性能/质量预期警告 —— 用户硬要求要写清楚 */}
      <div
        style={{
          padding: '10px 12px',
          background: 'var(--ol-warn-soft)',
          borderRadius: 'var(--ol-r-md)',
          fontSize: 12.5,
          color: 'var(--ol-ink-2)',
          lineHeight: 1.6,
        }}>
        ⚠️ {t('settings.providers.localAsrPerformanceWarning')}
      </div>

      <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
        {t(hintKey)}
      </div>

      {/* 当前激活模型状态 + 跳转按钮 */}
      <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
        <Pill tone={isReady ? 'ok' : 'outline'} size="sm">
          {isReady
            ? t('settings.providers.localAsrReady', { model: active?.id ?? '' })
            : t('settings.providers.localAsrNotReady', { model: settings?.activeModel ?? '' })}
        </Pill>
        <Btn variant={isReady ? 'ghost' : 'primary'} size="sm" onClick={goToLocalAsr}>
          {isReady
            ? t('settings.providers.localAsrManage')
            : t('settings.providers.localAsrGoDownload')}
        </Btn>
      </div>

      {/* 已下载模型列表 + 删除按钮（用户：已下载的项目要在旁边显示 + 提供删除） */}
      {downloaded.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
          <div style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--ol-ink-4)', letterSpacing: '.04em', textTransform: 'uppercase' }}>
            {t('settings.providers.localAsrDownloadedTitle')}
          </div>
          {downloaded.map(m => (
            <div
              key={m.id}
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                padding: '6px 10px',
                borderRadius: 'var(--ol-r-sm)',
                background: 'var(--ol-surface-2)',
                fontSize: 12.5,
                color: 'var(--ol-ink-2)',
              }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                <span style={{ fontWeight: 500 }}>{m.id}</span>
                <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
                  {formatBytes(m.downloadedBytes)}
                </span>
              </div>
              <Btn
                variant="ghost"
                size="sm"
                disabled={deletingId === m.id}
                onClick={() => void handleDelete(m.id)}>
                {t('settings.providers.localAsrDelete')}
              </Btn>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(0)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}


/** 发音(TTS)设置:音色来源(豆包大模型/系统)+ speaker 名 + 试听。
 *  与 ASR/LLM 同住「提供商」页;豆包路径复用火山凭证,无需额外配置。 */
function TtsCard() {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [voiceDraft, setVoiceDraft] = useState<string | null>(null);
  if (!prefs) return null;
  const provider = prefs.ttsProvider === 'volcengine' ? 'volcengine' : 'local';
  const voice = voiceDraft ?? (prefs.ttsVoice || '');
  const commitVoice = () => {
    if (voiceDraft === null) return;
    const value = voiceDraft.trim();
    setVoiceDraft(null);
    if (value && value !== prefs.ttsVoice) {
      void updatePrefs({ ...prefs, ttsVoice: value });
    }
  };
  return (
    <div style={{ marginTop: 14 }}>
      <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>{t('settings.tts.title')}</div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginBottom: 6 }}>{t('settings.tts.desc')}</div>
      <SettingRow label={t('settings.tts.source')}>
        <select
          value={provider}
          onChange={event => void updatePrefs({ ...prefs, ttsProvider: event.target.value })}
          style={{ ...inputStyle, width: 220 }}
        >
          <option value="local">{t('settings.tts.sourceLocal')}</option>
          <option value="volcengine">{t('settings.tts.sourceVolc')}</option>
        </select>
      </SettingRow>
      {provider === 'volcengine' && (
        <SettingRow label={t('settings.tts.voice')} desc={t('settings.tts.voiceHint')}>
          <input
            value={voice}
            onChange={event => setVoiceDraft(event.target.value)}
            onBlur={commitVoice}
            placeholder="zh_female_cancan_mars_bigtts"
            style={{ ...inputStyle, width: 300, fontFamily: 'var(--ol-font-mono)', fontSize: 12 }}
          />
        </SettingRow>
      )}
      <SettingRow label={t('settings.tts.speed')} desc={t('settings.tts.speedDesc')}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
          <input
            type="range"
            min={0.5}
            max={2}
            step={0.1}
            value={prefs.ttsSpeed || 1}
            onChange={event => void updatePrefs({ ...prefs, ttsSpeed: Number(event.target.value) })}
            style={{ width: 180 }}
          />
          <span style={{ fontSize: 12, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-3)', minWidth: 34 }}>
            {(prefs.ttsSpeed || 1).toFixed(1)}x
          </span>
        </div>
      </SettingRow>
      <SettingRow label={t('settings.tts.preview')}>
        <button
          type="button"
          onClick={() => void qaSpeakText(t('settings.tts.previewText'))}
          style={{ fontSize: 12, padding: '5px 14px', background: 'var(--ol-blue)', color: 'var(--ol-white)', border: 0, borderRadius: 'var(--ol-r-sm)', fontFamily: 'inherit', fontWeight: 500, cursor: 'default' }}
        >
          {t('settings.tts.previewBtn')}
        </button>
      </SettingRow>
    </div>
  );
}
