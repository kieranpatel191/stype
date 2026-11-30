// ReadAloud.tsx — 语音朗读页:试读、调节(语速/音色来源/speaker)、链路状态可视化。
// 与 ⌘3 全局朗读同一引擎(speech.rs reading 队列):这里只是它的驾驶舱。
// 设计契约见 docs/zh-CN/2026-07-07-read-aloud-design.zh-CN.md。

import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { HotkeyLine } from '../components/ui/HotkeyLine';
import { KbdCap } from '../components/ui/KbdCap';
import { formatComboLabel } from '../lib/hotkey';
import {
  getCredentials,
  readAloudStatus,
  readAloudStop,
  readAloudText,
  type ReadAloudStatus,
} from '../lib/ipc';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Btn, Card, PageHeader, Pill } from './_atoms';

export function ReadAloud() {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [draft, setDraft] = useState('');
  const [status, setStatus] = useState<ReadAloudStatus>({ reading: false, phase: 'idle', engine: 'cold', localModelReady: false });
  const [volcReady, setVolcReady] = useState(false);
  const pollTimer = useRef<number | null>(null);

  const refreshStatus = useCallback(async () => {
    try {
      setStatus(await readAloudStatus());
    } catch (error) {
      console.warn('[read-aloud] status failed', error);
    }
  }, []);

  useEffect(() => {
    void refreshStatus();
    getCredentials()
      .then(creds => setVolcReady(Boolean(creds.volcengineConfigured)))
      .catch(() => setVolcReady(false));
  }, [refreshStatus]);

  // 播放中或引擎预热中轮询状态(600ms);两者都不在时不轮询。
  const shouldPoll = status.reading || status.engine === 'warming';
  useEffect(() => {
    if (!shouldPoll) {
      if (pollTimer.current !== null) {
        window.clearInterval(pollTimer.current);
        pollTimer.current = null;
      }
      return;
    }
    if (pollTimer.current === null) {
      pollTimer.current = window.setInterval(() => void refreshStatus(), 600);
    }
    return () => {
      if (pollTimer.current !== null) {
        window.clearInterval(pollTimer.current);
        pollTimer.current = null;
      }
    };
  }, [shouldPoll, refreshStatus]);

  const onToggleRead = async () => {
    if (status.reading) {
      await readAloudStop();
      await refreshStatus();
      return;
    }
    const text = draft.trim();
    if (!text) return;
    try {
      await readAloudText(text);
      setStatus(current => ({ ...current, reading: true }));
    } catch (error) {
      console.error('[read-aloud] start failed', error);
    }
  };

  const hotkeyLabel = prefs ? formatComboLabel(prefs.readAloudHotkey) : '';
  const speed = prefs?.ttsSpeed || 1;
  const provider = prefs?.ttsProvider === 'volcengine' ? 'volcengine' : 'local';

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16, minHeight: 0 }}>
      <PageHeader
        kicker={t('readAloud.kicker')}
        title={t('readAloud.title')}
        desc={t('readAloud.desc')}
        right={(
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            {hotkeyLabel && <KbdCap keys={[hotkeyLabel]} size="sm" />}
            <Pill tone={status.reading ? 'ok' : status.engine === 'warming' ? 'blue' : 'outline'}>
              {status.reading
                ? (status.phase === 'synthesizing' ? t('readAloud.stateSynth') : t('readAloud.stateReading'))
                : status.engine === 'warming'
                  ? t('readAloud.stateWarming')
                  : t('readAloud.stateIdle')}
            </Pill>
          </div>
        )}
      />

      {/* ── 试读:粘贴或听写一段文字,立即听效果 ── */}
      <Card>
        <SectionTitle title={t('readAloud.tryTitle')} desc={t('readAloud.tryDesc')} />
        <textarea
          value={draft}
          onChange={event => setDraft(event.target.value)}
          placeholder={t('readAloud.tryPlaceholder')}
          style={{
            width: '100%',
            minHeight: 96,
            resize: 'vertical',
            border: '0.5px solid var(--ol-line-strong)',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-surface-2)',
            padding: '10px 11px',
            fontFamily: 'inherit',
            fontSize: 12.5,
            color: 'var(--ol-ink)',
            lineHeight: 1.6,
            boxSizing: 'border-box',
          }}
        />
        <div style={{ display: 'flex', alignItems: 'center', gap: 12, marginTop: 10 }}>
          <Btn
            variant={status.reading ? 'soft' : 'blue'}
            icon={status.reading ? undefined : 'mic'}
            onClick={() => void onToggleRead()}
            disabled={!status.reading && !draft.trim()}
          >
            {status.reading ? t('readAloud.stop') : t('readAloud.play')}
          </Btn>
          {status.reading && (
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
              <LiveEq active={status.phase === 'playing'} />
              <span style={{ fontSize: 11.5, color: 'var(--ol-ink-3)' }}>
                {status.phase === 'synthesizing' ? t('readAloud.synthHint') : t('readAloud.playingHint')}
              </span>
            </span>
          )}
          {!status.reading && status.engine === 'warming' && (
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 11.5, color: 'var(--ol-ink-3)' }}>
              <span aria-hidden style={{ width: 7, height: 7, borderRadius: 999, background: 'var(--ol-blue)', animation: 'ra-pulse 1s ease-in-out infinite' }} />
              {t('readAloud.warmingHint')}
            </span>
          )}
        </div>
      </Card>

      {/* ── 调节:语速 / 短文音色来源 / speaker ── */}
      <Card>
        <SectionTitle title={t('readAloud.tuneTitle')} desc={t('readAloud.tuneDesc')} />
        <RowLine label={t('settings.tts.speed')}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <input
              type="range"
              min={0.5}
              max={2}
              step={0.1}
              value={speed}
              onChange={event => {
                if (!prefs) return;
                void updatePrefs({ ...prefs, ttsSpeed: Number(event.target.value) });
              }}
              style={{ width: 200 }}
            />
            <span style={{ fontSize: 12, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-3)', minWidth: 34 }}>
              {speed.toFixed(1)}x
            </span>
          </div>
        </RowLine>
        <RowLine label={t('settings.tts.source')}>
          <select
            value={provider}
            onChange={event => {
              if (!prefs) return;
              void updatePrefs({ ...prefs, ttsProvider: event.target.value });
            }}
            style={{
              border: '0.5px solid var(--ol-line-strong)',
              borderRadius: 'var(--ol-r-sm)',
              background: 'var(--ol-surface-2)',
              padding: '5px 8px',
              fontFamily: 'inherit',
              fontSize: 12,
              color: 'var(--ol-ink)',
              width: 220,
            }}
          >
            <option value="local">{t('settings.tts.sourceLocal')}</option>
            <option value="volcengine">{t('settings.tts.sourceVolc')}</option>
          </select>
        </RowLine>
        <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 8, lineHeight: 1.6 }}>
          {t('readAloud.tuneMoreHint')}
        </div>
      </Card>

      {/* ── 链路状态:三通道一眼看清谁在服务 ── */}
      <Card>
        <SectionTitle title={t('readAloud.chainTitle')} desc={t('readAloud.chainDesc')} />
        <div style={{ display: 'grid', gap: 8 }}>
          <ChainRow
            ok={provider === 'volcengine' ? volcReady : status.localModelReady}
            label={t('readAloud.chainShort')}
            value={
              provider === 'volcengine'
                ? (volcReady ? t('readAloud.chainVolcReady') : t('readAloud.chainVolcMissing'))
                : t('settings.tts.sourceLocal')
            }
          />
          <ChainRow
            ok={status.localModelReady}
            label={t('readAloud.chainLong')}
            value={
              status.engine === 'warming'
                ? t('readAloud.stateWarming')
                : status.localModelReady
                  ? t('readAloud.chainLocalReady')
                  : t('readAloud.chainLocalMissing')
            }
          />
        </div>
      </Card>

      {/* ── 用法:三行说清 ── */}
      <Card padding={14}>
        <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 6 }}>
          {t('readAloud.howTitle')}
        </div>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 2.1 }}>
          {(['how1', 'how2', 'how3'] as const).map(line => (
            <div key={line}>
              <HotkeyLine template={t(`readAloud.${line}`)} caps={{ hotkey: hotkeyLabel }} />
            </div>
          ))}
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

function RowLine({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, padding: '8px 0', borderBottom: '0.5px solid var(--ol-line-soft)' }}>
      <span style={{ fontSize: 12.5, color: 'var(--ol-ink-2)' }}>{label}</span>
      {children}
    </div>
  );
}

/** 朗读中的简洁均衡器:五根琥珀条循环起伏;合成阶段(还没出声)放慢淡显。 */
function LiveEq({ active }: { active: boolean }) {
  return (
    <span style={{ display: 'inline-flex', alignItems: 'flex-end', gap: 2, height: 16 }} aria-hidden>
      {[0, 1, 2, 3, 4].map(i => (
        <span
          key={i}
          style={{
            width: 3,
            borderRadius: 999,
            background: 'var(--ol-blue)',
            opacity: active ? 0.9 : 0.35,
            height: 6,
            animation: `ra-eq ${active ? '0.9s' : '1.8s'} ease-in-out ${i * 0.12}s infinite`,
          }}
        />
      ))}
    </span>
  );
}

function ChainRow({ ok, label, value }: { ok: boolean; label: string; value: string }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 10, padding: '9px 11px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-surface-2)' }}>
      <span aria-hidden style={{ width: 7, height: 7, borderRadius: 999, background: ok ? 'var(--ol-ok)' : 'var(--ol-warn)', flexShrink: 0 }} />
      <span style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)', minWidth: 150 }}>{label}</span>
      <span style={{ fontSize: 12, color: 'var(--ol-ink-3)' }}>{value}</span>
    </div>
  );
}


const readAloudCss = `
@keyframes ra-eq {
  0%, 100% { height: 5px; }
  50%      { height: 15px; }
}
@keyframes ra-pulse {
  0%, 100% { opacity: 0.35; }
  50%      { opacity: 1; }
}
`;

if (typeof document !== 'undefined' && !document.getElementById('read-aloud-style')) {
  const tag = document.createElement('style');
  tag.id = 'read-aloud-style';
  tag.textContent = readAloudCss;
  document.head.appendChild(tag);
}
