// 快捷键设置：开始/停止、翻译、问答、切风格、唤起 App、以及只读取消/确认提示。

import { useTranslation } from 'react-i18next';
import { ShortcutRecorder } from '../../components/ShortcutRecorder';
import { KbdCap } from '../../components/ui/KbdCap';
import { HotkeyConflictRadar } from '../../features/v2/HotkeyConflictRadar';
import { defaultQaShortcut } from '../../lib/hotkey';
import {
  setAcceptSceneSuggestionHotkey,
  setAiCommandHotkey,
  setAssistantHotkey,
  setAssistantHotkeyMode,
  setReadAloudHotkey,
  setScreenshotAreaHotkey,
  setScreenshotFullHotkey,
  setDictationHotkey,
  setOpenAppHotkey,
  setOutputLengthLevelHotkey,
  setPasteLastResultHotkey,
  setQaHotkey,
  setRawModeHotkey,
  setSceneRecognitionHotkey,
  setSwitchStyleHotkey,
  setTranslationHotkey,
} from '../../lib/ipc';
import type { HotkeyMode } from '../../lib/types';
import { useHotkeySettings } from '../../state/HotkeySettingsContext';
import { Card } from '../_atoms';
import { SettingRow } from './shared';

export function ShortcutsSection() {
  const { t } = useTranslation();
  const { prefs, hotkey, capability, updatePrefs: savePrefs, refresh } = useHotkeySettings();

  if (!prefs || !hotkey || !capability) {
    return (
      <Card>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>
      </Card>
    );
  }

  const desc = capability.requiresAccessibilityPermission
    ? t('settings.shortcuts.descAcc')
    : t('settings.shortcuts.descNoAcc');
  const readonlyRows: Array<[string, string]> = [
    [t('settings.shortcuts.cancel'), 'Esc'],
    [t('settings.shortcuts.confirm'), t('settings.shortcuts.confirmHint')],
  ];
  // 分组小标题:一长列平铺没法扫读(用户找不到划词问答就是这么来的)。
  const groupHeaderStyle = {
    fontSize: 11,
    fontWeight: 600,
    letterSpacing: '.05em',
    color: 'var(--ol-ink-4)',
    padding: '14px 0 4px',
    borderTop: '0.5px solid var(--ol-line-soft)',
  } as const;
  return (
    <Card>
      <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>{t('settings.shortcuts.title')}</div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginBottom: 6 }}>{desc}</div>
      <SettingRow label={t('settings.shortcuts.startStop')}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8, width: '100%' }}>
          <ShortcutRecorder
            value={prefs.dictationHotkey}
            alignRecordButton
            accent
            onSave={async binding => {
              await setDictationHotkey(binding);
              await savePrefs({ ...prefs, dictationHotkey: binding });
            }}
          />
          <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)', alignSelf: 'flex-start', flexWrap: 'wrap', gap: 2 }}>
            {([
              ['tapOrHold', t('v2.hotkey.modeTapOrHold')],
              ['toggle', t('settings.recording.modeToggle')],
              ['hold', t('settings.recording.modeHold')],
            ] as Array<[HotkeyMode, string]>).map(([mode, label]) => {
              const active = hotkey.mode === mode;
              return (
                <button
                  key={mode}
                  type="button"
                  onClick={async () => {
                    await savePrefs({
                      ...prefs,
                      hotkey: { ...prefs.hotkey, mode },
                      v2OmniHotkeyInitialized: true,
                    });
                  }}
                  style={{
                    padding: '5px 11px',
                    fontSize: 11.5,
                    fontWeight: 550,
                    border: 0,
                    borderRadius: 'var(--ol-r-sm)',
                    fontFamily: 'inherit',
                    background: active ? 'var(--ol-surface)' : 'transparent',
                    color: active ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                    boxShadow: active ? 'var(--ol-shadow-sm)' : 'none',
                    cursor: 'default',
                  }}
                >
                  {label}
                </button>
              );
            })}
          </div>
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
            {hotkey.mode === 'tapOrHold'
              ? t('v2.hotkey.modeTapOrHoldSuffix')
              : hotkey.mode === 'hold'
                ? t('hotkey.modeHoldSuffix')
                : t('hotkey.modeToggleSuffix')}
          </div>
        </div>
      </SettingRow>
      <HotkeyConflictRadar />
      <div style={groupHeaderStyle}>{t('settings.shortcuts.groupFeatures', '功能快捷键')}</div>
      <SettingRow
        label={t('settings.shortcuts.aiCommandRow')}
        desc={t('settings.shortcuts.aiCommandHint')}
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
      <SettingRow label={t('translation.hotkey.title', 'Translation shortcut')}>
        <ShortcutRecorder
          value={prefs.translationHotkey}
          alignRecordButton
          onSave={async binding => {
            await setTranslationHotkey(binding);
            await savePrefs({ ...prefs, translationHotkey: binding });
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.selectionAskRow', '划词问答（弹出浮窗）')}>
        {prefs.qaHotkey ? (
          <ShortcutRecorder
            value={prefs.qaHotkey}
            alignRecordButton
            onSave={async binding => {
              await setQaHotkey(binding);
              await refresh();
            }}
          />
        ) : (
          <button
            onClick={async () => {
              const binding = defaultQaShortcut();
              await setQaHotkey(binding);
              await refresh();
            }}
            style={{ fontSize: 12, padding: '5px 14px', background: 'var(--ol-blue)', color: 'var(--ol-white)', border: 0, borderRadius: 'var(--ol-r-sm)', fontFamily: 'inherit', fontWeight: 500, cursor: 'default' }}
          >
            {t('selectionAsk.hotkey.enable', 'Enable')}
          </button>
        )}
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.assistant', '语音助手')}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6, width: '100%' }}>
          <ShortcutRecorder
            value={prefs.assistantHotkey ?? { primary: '`', modifiers: ['cmd'] }}
            alignRecordButton
            onSave={async binding => {
              await setAssistantHotkey(binding);
              await refresh();
            }}
          />
          <div style={{ display: 'inline-flex', padding: 2, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)', alignSelf: 'flex-start' }}>
            {([
              ['hold', t('assistantPage.summonHotkey.modeHold')],
              ['toggle', t('assistantPage.summonHotkey.modeToggle')],
            ] as const).map(([mode, label]) => (
              <button
                key={mode}
                type="button"
                onClick={async () => {
                  await setAssistantHotkeyMode(mode);
                  await refresh();
                }}
                style={{
                  padding: '5px 12px', fontSize: 12, fontWeight: 500,
                  border: 0, borderRadius: 'var(--ol-r-sm)', fontFamily: 'inherit',
                  background: prefs.assistantHotkeyMode === mode ? 'var(--ol-surface)' : 'transparent',
                  color: prefs.assistantHotkeyMode === mode ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  boxShadow: prefs.assistantHotkeyMode === mode ? 'var(--ol-shadow-sm)' : 'none',
                  cursor: 'default',
                }}
              >
                {label}
              </button>
            ))}
          </div>
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
            {prefs.assistantHotkeyMode === 'hold'
              ? t('assistantPage.voice.recordingHold')
              : t('assistantPage.voice.recordingToggle')}
          </div>
        </div>
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.readAloud', '朗读选中/指向内容')}>
        <ShortcutRecorder
          value={prefs.readAloudHotkey}
          alignRecordButton
          onSave={async binding => {
            await setReadAloudHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.screenshotArea')}>
        <ShortcutRecorder
          value={prefs.screenshotAreaHotkey}
          alignRecordButton
          onSave={async binding => {
            await setScreenshotAreaHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.screenshotFull')}>
        <ShortcutRecorder
          value={prefs.screenshotFullHotkey}
          alignRecordButton
          onSave={async binding => {
            await setScreenshotFullHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.switchStyle')}>
        <ShortcutRecorder
          value={prefs.switchStyleHotkey}
          alignRecordButton
          onSave={async binding => {
            await setSwitchStyleHotkey(binding);
            await savePrefs({ ...prefs, switchStyleHotkey: binding });
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.sceneRecognition', '场景识别')}>
        <ShortcutRecorder
          value={prefs.sceneRecognitionHotkey}
          alignRecordButton
          onSave={async binding => {
            await setSceneRecognitionHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.openApp')}>
        <ShortcutRecorder
          value={prefs.openAppHotkey}
          alignRecordButton
          onSave={async binding => {
            await setOpenAppHotkey(binding);
            await savePrefs({ ...prefs, openAppHotkey: binding });
          }}
        />
      </SettingRow>
      {/* 输出长度 1-7 的七行是同一族档位：包一个视觉分组（小字组标题 + 缩进列表），功能不变。 */}
      <div style={{ fontSize: 11, fontWeight: 600, letterSpacing: '.05em', color: 'var(--ol-ink-4)', padding: '14px 0 4px', borderTop: '0.5px solid var(--ol-line-soft)' }}>
        {t('settings.shortcuts.outputLengthGroup', '输出长度档位')}
      </div>
      <div style={{ paddingLeft: 14 }}>
        {Array.from({ length: 7 }, (_, idx) => {
          const level = idx + 1;
          return (
            <SettingRow key={level} label={t('settings.shortcuts.outputLengthLevel', { level })}>
              <ShortcutRecorder
                value={prefs.outputLengthLevelHotkeys[idx]}
                alignRecordButton
                onSave={async binding => {
                  await setOutputLengthLevelHotkey(level, binding);
                  await refresh();
                }}
              />
            </SettingRow>
          );
        })}
      </div>
      <div style={groupHeaderStyle}>{t('settings.shortcuts.groupResults', '结果操作')}</div>
      <SettingRow label={t('settings.shortcuts.pasteLastResult')}>
        <ShortcutRecorder
          value={prefs.pasteLastResultHotkey}
          alignRecordButton
          onSave={async binding => {
            await setPasteLastResultHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.acceptSceneSuggestion', '采纳专家包建议')}>
        <ShortcutRecorder
          value={prefs.acceptSceneSuggestionHotkey}
          alignRecordButton
          onSave={async binding => {
            await setAcceptSceneSuggestionHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      <SettingRow label={t('settings.shortcuts.rawMode', '原文后悔药')}>
        <ShortcutRecorder
          value={prefs.rawModeHotkey}
          alignRecordButton
          onSave={async binding => {
            await setRawModeHotkey(binding);
            await refresh();
          }}
        />
      </SettingRow>
      {readonlyRows.map(([k, v]) => (
        <SettingRow key={k} label={k}>
          <KbdCap size="sm" keys={[v]} />
        </SettingRow>
      ))}
    </Card>
  );
}
