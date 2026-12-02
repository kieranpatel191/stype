import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../../components/Icon';
import { getHotkeyTriggerLabel } from '../../lib/hotkey';
import {
  getSettings,
  inspectHotkeyConflicts,
  openExternal,
  resolveHotkeyConflict,
} from '../../lib/ipc';
import type { HotkeyConflictReport, HotkeyTrigger } from '../../lib/types';
import { Btn } from '../../pages/_atoms';
import { useHotkeySettings } from '../../state/HotkeySettingsContext';

export function HotkeyConflictRadar({ hideGestureMatrix = false }: { hideGestureMatrix?: boolean } = {}) {
  const { t } = useTranslation();
  const { prefs, refresh } = useHotkeySettings();
  const [report, setReport] = useState<HotkeyConflictReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  const loadReport = useCallback(async () => {
    try {
      const next = await inspectHotkeyConflicts();
      setReport(next);
    } catch (err) {
      console.warn('[v2] inspectHotkeyConflicts failed', err);
    }
  }, []);

  useEffect(() => {
    void loadReport();
  }, [loadReport, prefs?.hotkey.trigger, prefs?.hotkey.mode, prefs?.exclusiveHotkeyTakeover]);

  const handleAction = async (
    action: 'takeover' | 'restoreTakeover' | 'rebind' | 'enableOmni4In1',
    opts?: { conflictId?: string; targetTrigger?: HotkeyTrigger },
  ) => {
    if (busy) return;
    setBusy(true);
    setToast(null);
    try {
      const updatedReport = await resolveHotkeyConflict(action, {
        conflictId: opts?.conflictId,
        targetTrigger: opts?.targetTrigger,
        enableOmniMode: true,
      });
      setReport(updatedReport);
      await getSettings();
      await refresh();
      setToast(t('v2.hotkey.toastResolved'));
    } catch (err) {
      setToast(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const isOmniActive = prefs?.hotkey.mode === 'tapOrHold';

  return (
    <div
      style={{
        marginTop: 10,
        marginBottom: 8,
        padding: '12px 14px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
        border: '0.5px solid var(--ol-line-strong)',
        display: 'grid',
        gap: 10,
      }}
    >
      {/* 1. Single-Key 4-in-1 Gesture Matrix */}
      {!hideGestureMatrix && (
        <>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
            <div style={{ fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
              {t('v2.hotkey.omniMatrixTitle')}
            </div>
            {!isOmniActive && (
              <Btn
                size="sm"
                variant="primary"
                disabled={busy}
                onClick={() => void handleAction('enableOmni4In1')}
              >
                {t('v2.hotkey.enableOmniBtn')}
              </Btn>
            )}
          </div>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(210px, 1fr))',
              gap: 6,
            }}
          >
            {[
              { text: t('v2.hotkey.omniSingle'), accent: 'var(--ol-ink-2)' },
              { text: t('v2.hotkey.omniHold'), accent: 'var(--ol-ink-2)' },
              { text: t('v2.hotkey.omniDouble'), accent: 'var(--ol-accent-text)' },
              { text: t('v2.hotkey.omniShift'), accent: 'var(--ol-ink-3)' },
            ].map((item, idx) => (
              <div
                key={idx}
                style={{
                  padding: '6px 9px',
                  borderRadius: 'var(--ol-r-sm)',
                  background: 'var(--ol-surface)',
                  border: '0.5px solid var(--ol-line)',
                  fontSize: 11.5,
                  fontWeight: 550,
                  color: item.accent,
                }}
              >
                {item.text}
              </div>
            ))}
          </div>
        </>
      )}

      {/* 2. Global Hotkey Conflict Radar */}
      <div
        style={{
          paddingTop: hideGestureMatrix ? 0 : 8,
          borderTop: hideGestureMatrix ? 'none' : '0.5px solid var(--ol-line-soft)',
          display: 'grid',
          gap: 8,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 12, fontWeight: 650, color: 'var(--ol-ink)' }}>
            <Icon name={report?.hasActiveConflict ? 'info' : 'check'} size={13} />
            <span>{t('v2.hotkey.conflictTitle')}</span>
          </div>
          <Btn size="sm" variant="ghost" icon="refresh" disabled={busy} onClick={() => void loadReport()}>
            {t('v2.hotkey.conflictRescan')}
          </Btn>
        </div>

        {report && !report.hasActiveConflict && report.conflicts.length === 0 && (
          <div
            style={{
              padding: '7px 10px',
              borderRadius: 'var(--ol-r-sm)',
              background: 'var(--ol-ok-soft)',
              color: 'var(--ol-ok)',
              fontSize: 11.5,
              fontWeight: 550,
            }}
          >
            {t('v2.hotkey.conflictClean')}
          </div>
        )}

        {report && report.conflicts.map(conflict => {
          const isResolved = conflict.severity === 'resolved';
          return (
            <div
              key={conflict.id}
              style={{
                padding: '9px 11px',
                borderRadius: 'var(--ol-r-sm)',
                background: isResolved ? 'var(--ol-ok-soft)' : 'var(--ol-warn-soft)',
                border: isResolved
                  ? '0.5px solid rgba(22, 163, 74, 0.28)'
                  : '0.5px solid rgba(217, 119, 6, 0.38)',
                display: 'grid',
                gap: 6,
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <span style={{ fontSize: 12, fontWeight: 700, color: isResolved ? 'var(--ol-ok)' : 'var(--ol-warn)' }}>
                    {conflict.appName}
                  </span>
                  <span
                    style={{
                      padding: '1px 7px',
                      borderRadius: 999,
                      background: 'var(--ol-surface)',
                      fontSize: 11,
                      fontWeight: 600,
                      color: 'var(--ol-ink-2)',
                    }}
                  >
                    {conflict.shortcutLabel}
                  </span>
                  <span style={{ fontSize: 11, color: 'var(--ol-ink-3)' }}>
                    {conflict.gesture === 'doubleTap'
                      ? t('v2.hotkey.conflictGestureDouble')
                      : t('v2.hotkey.conflictGestureSingle')}
                  </span>
                </div>
              </div>

              <div style={{ fontSize: 11.5, color: 'var(--ol-ink-2)', lineHeight: 1.5 }}>
                {conflict.detail}
              </div>

              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginTop: 2 }}>
                {conflict.canTakeover && !conflict.takenOver && (
                  <Btn
                    size="sm"
                    variant="primary"
                    disabled={busy}
                    onClick={() => void handleAction('takeover', { conflictId: conflict.id })}
                  >
                    {t('v2.hotkey.btnTakeover')}
                  </Btn>
                )}
                {conflict.canTakeover && conflict.takenOver && (
                  <Btn
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => void handleAction('restoreTakeover', { conflictId: conflict.id })}
                  >
                    {t('v2.hotkey.btnRestoreTakeover')}
                  </Btn>
                )}
                {!isResolved && report.recommendedCleanTriggers.slice(0, 2).map(cleanTrig => (
                  <Btn
                    key={cleanTrig}
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => void handleAction('rebind', { targetTrigger: cleanTrig })}
                  >
                    {t('v2.hotkey.btnRebindTo', { trigger: getHotkeyTriggerLabel(cleanTrig) })}
                  </Btn>
                ))}
                {conflict.settingsPane === 'keyboard' && (
                  <Btn
                    size="sm"
                    variant="ghost"
                    onClick={() => void openExternal('x-apple.systempreferences:com.apple.Keyboard-Settings.extension')}
                  >
                    {t('v2.hotkey.btnOpenKeyboardSettings')}
                  </Btn>
                )}
              </div>
            </div>
          );
        })}

        {toast && (
          <div style={{ fontSize: 11.5, color: 'var(--ol-blue)', fontWeight: 550 }}>
            {toast}
          </div>
        )}
      </div>
    </div>
  );
}
