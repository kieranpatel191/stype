// Onboarding.tsx — 首次运行权限引导。
//
// 触发条件：App.tsx 启动检查 accessibility + microphone，任一未授权则渲染本组件而非主 Shell。
// 与旧版 OpenLess 首次权限引导同语义，但简化为单页三步。

import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  checkAccessibilityPermission,
  checkMicrophonePermission,
  openSystemSettings,
  requestMicrophonePermission,
  revealStypeAppInFinder,
} from '../lib/ipc';
import { getHotkeyTriggerLabel } from '../lib/hotkey';
import type { PermissionStatus } from '../lib/types';
import { useHotkeySettings } from '../state/HotkeySettingsContext';

interface OnboardingProps {
  onComplete: () => void;
}

export function Onboarding({ onComplete }: OnboardingProps) {
  const { t } = useTranslation();
  const [accessibility, setAccessibility] = useState<PermissionStatus>('notDetermined');
  const [microphone, setMicrophone] = useState<PermissionStatus>('notDetermined');
  const [busy, setBusy] = useState(false);
  const refreshTimeoutRef = useRef<number | null>(null);
  const { capability } = useHotkeySettings();

  const refresh = async () => {
    const [a, m] = await Promise.all([
      checkAccessibilityPermission(),
      checkMicrophonePermission(),
    ]);
    setAccessibility(a);
    setMicrophone(m);
    if ((a === 'granted' || a === 'notApplicable') && (m === 'granted' || m === 'notApplicable')) {
      onComplete();
    }
  };

  useEffect(() => {
    refresh();
    const id = window.setInterval(refresh, 1000);
    // 用户从系统设置切回来时立刻刷新
    const onFocus = () => refresh();
    window.addEventListener('focus', onFocus);
    return () => {
      window.clearInterval(id);
      window.removeEventListener('focus', onFocus);
      if (refreshTimeoutRef.current) clearTimeout(refreshTimeoutRef.current);
    };
  }, []);

  const onOpenAccessibilitySettings = async () => {
    setBusy(true);
    try {
      await openSystemSettings('accessibility');
    } finally {
      setBusy(false);
    }
    if (refreshTimeoutRef.current) clearTimeout(refreshTimeoutRef.current);
    refreshTimeoutRef.current = window.setTimeout(refresh, 800);
  };

  const onRevealStypeApp = async () => {
    setBusy(true);
    try {
      await revealStypeAppInFinder();
    } finally {
      setBusy(false);
    }
  };

  const onRequestMicrophone = async () => {
    setBusy(true);
    try {
      if (microphone === 'denied') {
        await openSystemSettings('microphone');
      } else {
        const status = await requestMicrophonePermission();
        setMicrophone(status);
        if (status === 'denied' || status === 'restricted') {
          await openSystemSettings('microphone');
        }
      }
    } finally {
      setBusy(false);
    }
    if (refreshTimeoutRef.current) clearTimeout(refreshTimeoutRef.current);
    refreshTimeoutRef.current = window.setTimeout(refresh, 800);
  };

  return (
    <div
      style={{
        flex: 1,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: 40,
        fontFamily: 'var(--ol-font-sans)',
      }}
    >
      <div
        style={{
          width: 520,
          padding: 32,
          background: 'var(--ol-surface)',
          borderRadius: 14,
          border: '0.5px solid var(--ol-line)',
          boxShadow: 'var(--ol-shadow-lg)',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 14, marginBottom: 18 }}>
          <img
            src="AppIcon.png"
            alt=""
            style={{
              width: 52,
              height: 52,
              borderRadius: 13,
              boxShadow: '0 4px 10px rgba(0,0,0,.10), 0 0 0 0.5px rgba(0,0,0,.06)',
            }}
          />
          <div>
            <div style={{ fontSize: 18, fontWeight: 600 }}>{t('onboarding.welcome')}</div>
            <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', marginTop: 2 }}>
              {t('onboarding.intro')}
            </div>
          </div>
        </div>

        <PermissionStep
          index={1}
          title={capability?.requiresAccessibilityPermission ? t('onboarding.accessibilityTitle') : t('onboarding.hotkeyTitle')}
          desc={capability?.requiresAccessibilityPermission
            ? t('onboarding.accessibilityDesc', { trigger: getHotkeyTriggerLabel(capability.availableTriggers[0]) })
            : capability?.statusHint ?? t('onboarding.hotkeyDesc')}
          status={accessibility}
          actionLabel={
            !capability?.requiresAccessibilityPermission || accessibility === 'notApplicable'
              ? t('onboarding.actionNotApplicable')
              : accessibility === 'granted'
              ? t('onboarding.actionGranted')
              : t('onboarding.actionOpenSystem')
          }
          onAction={onOpenAccessibilitySettings}
          disabled={busy || !capability?.requiresAccessibilityPermission || accessibility === 'granted' || accessibility === 'notApplicable'}
          hint={capability?.requiresAccessibilityPermission ? t('onboarding.accessibilityHint') : undefined}
        />

        {capability?.requiresAccessibilityPermission && accessibility !== 'granted' && accessibility !== 'notApplicable' && (
          <AccessibilityConcierge
            busy={busy}
            onOpenSettings={onOpenAccessibilitySettings}
            onRevealApp={onRevealStypeApp}
            onRefresh={refresh}
          />
        )}

        <PermissionStep
          index={2}
          title={t('onboarding.micTitle')}
          desc={t('onboarding.micDesc')}
          status={microphone}
          actionLabel={
            microphone === 'granted'
              ? t('onboarding.actionGranted')
              : microphone === 'denied'
                ? t('onboarding.actionOpenSystem')
                : t('onboarding.actionRequestMic')
          }
          onAction={onRequestMicrophone}
          disabled={busy || microphone === 'granted'}
        />

        <div
          style={{
            marginTop: 18,
            padding: '12px 14px',
            borderRadius: 8,
            background: 'var(--ol-surface-2)',
            fontSize: 11.5,
            color: 'var(--ol-ink-3)',
            lineHeight: 1.6,
          }}
        >
          {t('onboarding.footerHint')}
        </div>
      </div>
    </div>
  );
}

function AccessibilityConcierge({
  busy,
  onOpenSettings,
  onRevealApp,
  onRefresh,
}: {
  busy: boolean;
  onOpenSettings: () => void;
  onRevealApp: () => void;
  onRefresh: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      style={{
        margin: '-2px 0 10px 36px',
        padding: 14,
        borderRadius: 10,
        background: 'linear-gradient(180deg, rgba(42, 104, 255, 0.07), rgba(0,0,0,0.025))',
        border: '0.5px solid rgba(42, 104, 255, 0.18)',
      }}
    >
      <div style={{ fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
        {t('onboarding.accessibilityGuideTitle')}
      </div>
      <div style={{ marginTop: 5, fontSize: 11.5, lineHeight: 1.6, color: 'var(--ol-ink-3)' }}>
        {t('onboarding.accessibilityGuideDesc')}
      </div>
      <div style={{ display: 'grid', gap: 7, marginTop: 12 }}>
        <GuideStep number="1" text={t('onboarding.accessibilityGuideStepOpen')} />
        <GuideStep number="2" text={t('onboarding.accessibilityGuideStepFinder')} />
        <GuideStep number="3" text={t('onboarding.accessibilityGuideStepDone')} />
      </div>
      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 13 }}>
        <GuideButton disabled={busy} onClick={onOpenSettings} variant="primary">
          {t('onboarding.accessibilityGuideOpenSettings')}
        </GuideButton>
        <GuideButton disabled={busy} onClick={onRevealApp} variant="secondary">
          {t('onboarding.accessibilityGuideShowFinder')}
        </GuideButton>
        <GuideButton disabled={busy} onClick={onRefresh} variant="ghost">
          {t('onboarding.accessibilityGuideRecheck')}
        </GuideButton>
      </div>
      <div style={{ marginTop: 9, fontSize: 10.8, lineHeight: 1.5, color: 'var(--ol-ink-4)' }}>
        {t('onboarding.accessibilityGuideDevHint')}
      </div>
    </div>
  );
}

function GuideStep({ number, text }: { number: string; text: string }) {
  return (
    <div style={{ display: 'flex', gap: 8, alignItems: 'center', minWidth: 0 }}>
      <span
        style={{
          width: 18,
          height: 18,
          borderRadius: 999,
          display: 'inline-flex',
          alignItems: 'center',
          justifyContent: 'center',
          background: 'rgba(42, 104, 255, 0.12)',
          color: 'var(--ol-blue)',
          fontSize: 10.5,
          fontWeight: 700,
          flexShrink: 0,
        }}
      >
        {number}
      </span>
      <span style={{ fontSize: 11.5, color: 'var(--ol-ink-2)', lineHeight: 1.45 }}>{text}</span>
    </div>
  );
}

function GuideButton({
  children,
  disabled,
  onClick,
  variant,
}: {
  children: string;
  disabled: boolean;
  onClick: () => void;
  variant: 'primary' | 'secondary' | 'ghost';
}) {
  const primary = variant === 'primary';
  const secondary = variant === 'secondary';
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={disabled ? undefined : onClick}
      style={{
        minHeight: 30,
        padding: '6px 10px',
        borderRadius: 7,
        border: primary ? 0 : '0.5px solid var(--ol-line)',
        background: primary ? 'var(--ol-ink)' : secondary ? '#fff' : 'rgba(255,255,255,0.55)',
        color: primary ? '#fff' : 'var(--ol-ink-2)',
        fontFamily: 'inherit',
        fontSize: 11.5,
        fontWeight: 600,
        cursor: disabled ? 'not-allowed' : 'default',
        opacity: disabled ? 0.58 : 1,
      }}
    >
      {children}
    </button>
  );
}

interface StepProps {
  index: number;
  title: string;
  desc: string;
  status: PermissionStatus;
  actionLabel: string;
  onAction: () => void;
  disabled: boolean;
  hint?: string;
}

function PermissionStep({ index, title, desc, status, actionLabel, onAction, disabled, hint }: StepProps) {
  const granted = status === 'granted' || status === 'notApplicable';
  return (
    <div
      style={{
        padding: '14px 0',
        borderTop: '0.5px solid var(--ol-line-soft)',
        display: 'flex',
        gap: 14,
        alignItems: 'flex-start',
      }}
    >
      <div
        style={{
          width: 22,
          height: 22,
          borderRadius: 999,
          background: granted ? 'var(--ol-blue)' : 'rgba(0,0,0,0.06)',
          color: granted ? '#fff' : 'var(--ol-ink-3)',
          display: 'inline-flex',
          alignItems: 'center',
          justifyContent: 'center',
          fontSize: 11,
          fontWeight: 600,
          flexShrink: 0,
        }}
      >
        {granted ? '✓' : index}
      </div>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontSize: 13.5, fontWeight: 600 }}>{title}</div>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', marginTop: 3, lineHeight: 1.5 }}>{desc}</div>
        {hint && (
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 4, lineHeight: 1.5 }}>
            {hint.split('**').map((seg, i) => (i % 2 === 0 ? seg : <b key={i} style={{ color: 'var(--ol-ink-2)' }}>{seg}</b>))}
          </div>
        )}
      </div>
      <button
        onClick={disabled ? undefined : onAction}
        disabled={disabled}
        style={{
          flexShrink: 0,
          padding: '7px 14px',
          fontSize: 12.5,
          fontWeight: 500,
          fontFamily: 'inherit',
          border: 0,
          borderRadius: 8,
          background: granted ? 'var(--ol-surface-2)' : 'var(--ol-ink)',
          color: granted ? 'var(--ol-ink-3)' : '#fff',
          cursor: disabled ? 'not-allowed' : 'default',
          opacity: disabled && !granted ? 0.6 : 1,
          transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), opacity 0.18s var(--ol-motion-soft), transform 0.12s var(--ol-motion-quick)',
        }}
      >
        {actionLabel}
      </button>
    </div>
  );
}
