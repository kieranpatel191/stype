// SelectionAsk.tsx — 独立的"划词追问"页（issue #118 / PR #119 配置 UI 拆分版）。
// 功能：用户在任意 app 选中一段文字 → 按 hotkey → 浮窗弹出 + 进入语音录音 →
// 用户口述提问 → ASR + 选区 + 提问 一起送 LLM → 答案以 markdown 显示在浮窗。
//
// 这一页把原本散在 Settings → 录音 里的两条配置（hotkey 预设 / 保存 Q&A 历史）
// 集中起来 + 加完整使用指南，跟"翻译"页平级。

import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Card, PageHeader } from './_atoms';
import { HotkeyLine } from '../components/ui/HotkeyLine';
import { SavedToast } from '../components/SavedToast';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { defaultQaShortcut, formatComboLabel } from '../lib/hotkey';
import type { UserPreferences } from '../lib/types';

type SaveState = 'idle' | 'saving' | 'saved' | 'failed';

export function SelectionAsk() {
  const { t } = useTranslation();
  const { prefs, refresh, updatePrefs: savePrefs } = useHotkeySettings();
  const [saveState, setSaveState] = useState<SaveState>('idle');
  // 一键即答:与 QA 浮窗共享 localStorage(同源),这里改了浮窗即刻生效。
  const [autoAnswer, setAutoAnswer] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem('openless:qa-auto-answer') !== '0';
    } catch {
      return true;
    }
  });
  const onToggleAutoAnswer = () => {
    setAutoAnswer(prev => {
      const next = !prev;
      try {
        window.localStorage.setItem('openless:qa-auto-answer', next ? '1' : '0');
      } catch {
        // localStorage 不可用:仅本次生效
      }
      return next;
    });
  };
  const [saveMessage, setSaveMessage] = useState('');
  const statusTimer = useRef<number | null>(null);
  const defaultHotkeyLabel = formatComboLabel(defaultQaShortcut());
  const recordHotkeyLabel = prefs ? formatComboLabel(prefs.dictationHotkey) : '快捷键';

  useEffect(() => () => {
    if (statusTimer.current !== null) window.clearTimeout(statusTimer.current);
  }, []);

  const showSaveStatus = (state: SaveState, message: string, temporary = false) => {
    if (statusTimer.current !== null) {
      window.clearTimeout(statusTimer.current);
      statusTimer.current = null;
    }
    setSaveState(state);
    setSaveMessage(message);
    if (temporary) {
      statusTimer.current = window.setTimeout(() => {
        setSaveState('idle');
        setSaveMessage('');
        statusTimer.current = null;
      }, 1600);
    }
  };

  const persistPrefs = async (
    resolveNext: (current: UserPreferences) => UserPreferences,
    failureMessage: string,
  ) => {
    try {
      await savePrefs(resolveNext);
      showSaveStatus('saved', t('common.saved'), true);
      return true;
    } catch (error) {
      console.error('[selection-ask] failed to save preferences', error);
      showSaveStatus('failed', failureMessage);
      await refresh().catch(refreshError => {
        console.warn('[selection-ask] failed to refresh preferences after save error', refreshError);
      });
      return false;
    }
  };

  if (!prefs) {
    return (
      <>
        <PageHeader title={t('selectionAsk.title')} />
        <Card>
          <div style={{ fontSize: 12, color: 'var(--ol-ink-4)' }}>{t('common.loading')}</div>
        </Card>
      </>
    );
  }

  const onSaveHistoryChange = (qaSaveHistory: boolean) => {
    showSaveStatus('saving', t('common.saving'));
    void persistPrefs(
      current => ({ ...current, qaSaveHistory }),
      t('selectionAsk.save.historySaveFailed'),
    );
  };

  const enabled = prefs.qaHotkey !== null;
  const currentLabel = prefs.qaHotkey ? formatComboLabel(prefs.qaHotkey) : defaultHotkeyLabel;
  const saving = saveState === 'saving';

  return (
    <>
      <PageHeader title={t('selectionAsk.title')} />

      <SavedToast saveState={saveState} message={saveMessage} />

      <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        {/* 1. 历史保存 — 小型自适宽度模块，避免在宽页面里拉成一条长横条 */}
        <div
          style={{
            display: 'inline-flex',
            alignSelf: 'flex-start',
            alignItems: 'center',
            gap: 12,
            padding: '8px 14px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-line-soft)',
            border: '0.5px solid var(--ol-line)',
          }}
        >
          <span style={{ fontSize: 12.5, fontWeight: 500, color: 'var(--ol-ink-2)' }}>
            {t('selectionAsk.history.title')}
          </span>
          <button
            onClick={() => onSaveHistoryChange(!prefs.qaSaveHistory)}
            aria-pressed={prefs.qaSaveHistory}
            disabled={saving}
            style={{
              position: 'relative',
              width: 36,
              height: 20,
              borderRadius: 999,
              border: 0,
              background: prefs.qaSaveHistory ? 'var(--ol-blue)' : 'rgba(0,0,0,0.18)',
              cursor: saving ? 'not-allowed' : 'default',
              opacity: saving ? 0.68 : 1,
              transition: 'background 0.16s var(--ol-motion-quick)',
              padding: 0,
            }}
          >
            <span
              style={{
                position: 'absolute',
                top: 2,
                left: prefs.qaSaveHistory ? 18 : 2,
                width: 16,
                height: 16,
                borderRadius: 999,
                background: 'var(--ol-white)',
                boxShadow: '0 1px 2px rgba(0,0,0,.2)',
                transition: 'left .16s var(--ol-motion-spring)',
              }}
            />
          </button>
        </div>

        {/* 1.5 一键即答 */}
        <div
          style={{
            display: 'inline-flex',
            alignSelf: 'flex-start',
            alignItems: 'center',
            gap: 12,
            padding: '8px 14px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-line-soft)',
            border: '0.5px solid var(--ol-line)',
          }}
        >
          <span style={{ fontSize: 12.5, fontWeight: 500, color: 'var(--ol-ink-2)' }}>
            {t('selectionAsk.autoAnswer.title')}
          </span>
          <button
            onClick={onToggleAutoAnswer}
            aria-pressed={autoAnswer}
            style={{
              position: 'relative',
              width: 36,
              height: 20,
              borderRadius: 999,
              border: 0,
              background: autoAnswer ? 'var(--ol-blue)' : 'rgba(0,0,0,0.18)',
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick)',
              padding: 0,
            }}
          >
            <span
              style={{
                position: 'absolute',
                top: 2,
                left: autoAnswer ? 18 : 2,
                width: 16,
                height: 16,
                borderRadius: 999,
                background: 'var(--ol-white)',
                boxShadow: '0 1px 2px rgba(0,0,0,.2)',
                transition: 'left .16s var(--ol-motion-spring)',
              }}
            />
          </button>
          <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
            {t('selectionAsk.autoAnswer.desc')}
          </span>
        </div>

        {/* 2. 面板能力清单 */}
        <Card>
          <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 10 }}>{t('selectionAsk.features.title')}</div>
          <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12.5, color: 'var(--ol-ink-2)', lineHeight: 1.8 }}>
            <li>{t('selectionAsk.features.quick')}</li>
            <li>{t('selectionAsk.features.hover')}</li>
            <li>{t('selectionAsk.features.followup')}</li>
            <li>{t('selectionAsk.features.drill')}</li>
            <li>{t('selectionAsk.features.speak')}</li>
            <li>{t('selectionAsk.features.readAnswer')}</li>
          </ul>
        </Card>

        {/* 3. 使用方法 */}
        <Card>
          <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 10 }}>{t('selectionAsk.howto.title')}</div>
          {/* 快捷键渲染为映射真实配置的键帽(用户可自定义,说明不得写死键位) */}
          <ol style={{ margin: 0, paddingLeft: 18, fontSize: 12.5, color: 'var(--ol-ink-2)', lineHeight: 2 }}>
            {(['step1', 'step2', 'step3', 'step4', 'step5'] as const).map(step => (
              <li key={step}>
                <HotkeyLine
                  template={t(`selectionAsk.howto.${step}`)}
                  caps={{
                    hotkey: enabled ? currentLabel : defaultHotkeyLabel,
                    record: recordHotkeyLabel,
                  }}
                  accentKeys={['record']}
                />
              </li>
            ))}
          </ol>
        </Card>
      </div>
    </>
  );
}
