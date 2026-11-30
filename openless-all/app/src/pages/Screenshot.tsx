// Screenshot.tsx — 主窗口「截图」功能页:三种模式一览(键帽映射真实绑定)、
// 自动保存目录、标注工具说明。快捷键的**修改**统一在 设置 → 快捷键(用户定的规矩:
// 所有快捷键设定放一处),本页只展示当前绑定并给跳转指引。

import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { KbdCap } from '../components/ui/KbdCap';
import { formatComboLabel } from '../lib/hotkey';
import { isTauri, setScreenshotSaveDir } from '../lib/ipc';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Btn, Card, PageHeader, Pill } from './_atoms';

export function Screenshot() {
  const { t } = useTranslation();
  const { prefs, refresh } = useHotkeySettings();
  const [dirError, setDirError] = useState('');

  const saveDir = prefs?.screenshotSaveDir || '';

  const pickFolder = async () => {
    setDirError('');
    try {
      if (!isTauri) return;
      const { open } = await import('@tauri-apps/plugin-dialog');
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== 'string' || !picked) return;
      await setScreenshotSaveDir(picked);
      await refresh();
    } catch (error) {
      setDirError(String(error));
    }
  };

  const clearFolder = async () => {
    setDirError('');
    try {
      await setScreenshotSaveDir('');
      await refresh();
    } catch (error) {
      setDirError(String(error));
    }
  };

  const modes: Array<{ key: string; label: string; desc: string }> = [
    { key: prefs ? formatComboLabel(prefs.screenshotAreaHotkey) : '', label: t('shotPage.modeArea'), desc: t('shotPage.modeAreaDesc') },
    { key: prefs ? formatComboLabel(prefs.screenshotFullHotkey) : '', label: t('shotPage.modeFull'), desc: t('shotPage.modeFullDesc') },
  ];

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16, minHeight: 0 }}>
      <PageHeader
        kicker={t('shotPage.kicker')}
        title={t('shotPage.title')}
        desc={t('shotPage.desc')}
        right={(
          <Pill tone={saveDir ? 'ok' : 'outline'}>
            {saveDir ? t('shotPage.saveOnPill') : t('shotPage.saveOffPill')}
          </Pill>
        )}
      />

      {/* ── 三种模式 ── */}
      <Card>
        <SectionTitle title={t('shotPage.modesTitle')} desc={t('shotPage.modesDesc')} />
        <div style={{ display: 'grid', gap: 8 }}>
          {modes.map(mode => (
            <div
              key={mode.label}
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 12,
                padding: '11px 13px',
                borderRadius: 'var(--ol-r-md)',
                background: 'var(--ol-surface-2)',
              }}
            >
              {mode.key && <KbdCap keys={[mode.key]} size="sm" />}
              <span style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)', minWidth: 118 }}>{mode.label}</span>
              <span style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.5 }}>{mode.desc}</span>
            </div>
          ))}
        </div>
        <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 10, lineHeight: 1.6 }}>
          {t('shotPage.hotkeyHint')}
        </div>
      </Card>

      {/* ── 自动保存 ── */}
      <Card>
        <SectionTitle title={t('settings.screenshot.saveTitle')} desc={t('settings.screenshot.saveDesc')} />
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <span
            style={{
              flex: '1 1 260px',
              minWidth: 0,
              fontSize: 12,
              fontFamily: 'var(--ol-font-mono)',
              color: saveDir ? 'var(--ol-ink-2)' : 'var(--ol-ink-4)',
              background: 'var(--ol-surface-2)',
              border: '0.5px solid var(--ol-line-strong)',
              borderRadius: 'var(--ol-r-sm)',
              padding: '7px 10px',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
            title={saveDir}
          >
            {saveDir || t('settings.screenshot.saveOff')}
          </span>
          <Btn variant="soft" size="sm" onClick={() => void pickFolder()}>
            {saveDir ? t('settings.screenshot.changeFolder') : t('settings.screenshot.chooseFolder')}
          </Btn>
          {saveDir && (
            <Btn variant="ghost" size="sm" onClick={() => void clearFolder()}>
              {t('settings.screenshot.disableSave')}
            </Btn>
          )}
        </div>
        {dirError && <div style={{ marginTop: 8, fontSize: 11.5, color: 'var(--ol-err)' }}>{dirError}</div>}
        <div style={{ marginTop: 10, fontSize: 11, color: 'var(--ol-ink-4)', lineHeight: 1.6 }}>
          {t('settings.screenshot.saveNaming')}
        </div>
      </Card>

      {/* ── 标注工具 ── */}
      <Card padding={14}>
        <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 6 }}>
          {t('shotPage.annotateTitle')}
        </div>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.8 }}>
          <div>{t('shotPage.annotate1')}</div>
          <div>{t('shotPage.annotate2')}</div>
          <div>{t('shotPage.annotate3')}</div>
        </div>
      </Card>
    </div>
  );
}

function SectionTitle({ title, desc }: { title: string; desc: string }) {
  return (
    <div style={{ marginBottom: 10 }}>
      <div style={{ fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 3 }}>{title}</div>
      {desc && <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>{desc}</div>}
    </div>
  );
}
