// TrayPanel.tsx — 托盘自绘快捷面板（独立 webview，label="panel"，340×368 无边框透明）。
// 视觉契约：design/stype-pro-ui/variant-l-soft-current.html「01 托盘自绘面板」。
// L 稿语言：无分隔线，区块靠小标签与留白分段；当前选中项是一块 accent 染的纸
// （soft-current=琥珀 / classic=电光蓝，统一走 var(--ol-blue-soft) token 回落）。
// 跑在独立 webview，没有 HotkeySettingsContext 注入——跟 QaPanel 同款：
// 打开时拉一次 prefs，并监听 `prefs:changed` 实时刷新（主窗口/设置页改动即同步）。

import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { KbdCap } from '../components/ui/KbdCap';
import { SelectLite } from '../components/ui/SelectLite';
import { APP_VERSION_LABEL } from '../lib/appVersion';
import { formatComboLabel } from '../lib/hotkey';
import {
  getSettings,
  isTauri,
  listMicrophoneDevices,
  listStylePacks,
  setActiveStylePack,
  setSceneRecognitionMode,
  setSettings,
} from '../lib/ipc';
import type {
  MicrophoneDevice,
  SceneRecognitionMode,
  StylePack,
  UserPreferences,
} from '../lib/types';

// 内置四档输出风格（顺序即展示顺序）。
const BUILTIN_STYLE_IDS = ['builtin.raw', 'builtin.light', 'builtin.structured', 'builtin.formal'];

function isExpertPack(pack: StylePack): boolean {
  // 跟 Rust 侧同一判据（lib.rs is_expert_pack）：expertProfile 或 builtin.expert. 前缀。
  return Boolean(pack.expertProfile) || pack.id.startsWith('builtin.expert.');
}

async function hidePanelWindow() {
  if (!isTauri) return;
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().hide();
  } catch (error) {
    console.warn('[tray-panel] hide panel failed', error);
  }
}

export function TrayPanel() {
  const { t } = useTranslation();
  const [prefs, setPrefs] = useState<UserPreferences | null>(null);
  const [packs, setPacks] = useState<StylePack[]>([]);
  const [mics, setMics] = useState<MicrophoneDevice[]>([]);

  const refresh = useCallback(async () => {
    try {
      const [nextPrefs, nextPacks, nextMics] = await Promise.all([
        getSettings(),
        listStylePacks(),
        listMicrophoneDevices().catch(() => [] as MicrophoneDevice[]),
      ]);
      setPrefs(nextPrefs);
      setPacks(nextPacks);
      setMics(nextMics);
    } catch (error) {
      console.warn('[tray-panel] refresh failed', error);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // prefs:changed — 后端在任何偏好变更后广播（含 set_active_style_pack /
  // set_scene_recognition_mode / 设置页改动），面板保持实时同步。
  // 风格包本体（名字/启停）也可能变，跟着重拉一次列表。
  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlistenPrefs: (() => void) | undefined;
    let unlistenMics: (() => void) | undefined;
    void (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        const prefsHandle = await listen<UserPreferences>('prefs:changed', event => {
          if (event.payload) setPrefs(event.payload);
          void listStylePacks().then(setPacks).catch(() => undefined);
        });
        const micsHandle = await listen('microphone:devices-changed', () => {
          void listMicrophoneDevices().then(setMics).catch(() => undefined);
        });
        if (cancelled) {
          prefsHandle();
          micsHandle();
        } else {
          unlistenPrefs = prefsHandle;
          unlistenMics = micsHandle;
        }
      } catch (error) {
        console.warn('[tray-panel] listener setup failed', error);
      }
    })();
    return () => {
      cancelled = true;
      unlistenPrefs?.();
      unlistenMics?.();
    };
  }, []);

  // Esc 隐藏面板（Rust 侧失焦自动隐藏是另一条路径，这里补键盘路径）。
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        void hidePanelWindow();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);

  const activeId = prefs?.activeStylePackId ?? '';
  const builtinPacks = useMemo(
    () =>
      BUILTIN_STYLE_IDS
        .map(id => packs.find(pack => pack.id === id && pack.enabled))
        .filter((pack): pack is StylePack => Boolean(pack)),
    [packs],
  );
  const expertPacks = useMemo(
    () => packs.filter(pack => pack.enabled && isExpertPack(pack)),
    [packs],
  );

  const onSelectPack = async (id: string) => {
    if (id === activeId) return;
    try {
      await setActiveStylePack(id);
      // Tauri 下 prefs:changed 会跟进；浏览器 mock 没事件，手动补一轮。
      await refresh();
    } catch (error) {
      console.warn('[tray-panel] set active style pack failed', error);
    }
  };

  const onSceneMode = async (mode: SceneRecognitionMode) => {
    if (!prefs || prefs.sceneRecognition.globalMode === mode) return;
    try {
      setPrefs(await setSceneRecognitionMode(mode));
    } catch (error) {
      console.warn('[tray-panel] set scene recognition mode failed', error);
    }
  };

  const onMicrophoneChange = async (deviceName: string) => {
    if (!prefs) return;
    try {
      await setSettings({ ...prefs, microphoneDeviceName: deviceName });
      setPrefs(await getSettings());
    } catch (error) {
      console.warn('[tray-panel] set microphone failed', error);
    }
  };

  // 打开主窗口：Rust 未暴露 show_main_window 命令，走窗口 API 直接唤起 main。
  // openSettings=true 时再广播 main:open-settings，主窗口收到后直接弹设置。
  const onOpenMainWindow = async (openSettings = false) => {
    if (!isTauri) return;
    try {
      const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow');
      const main = await WebviewWindow.getByLabel('main');
      if (main) {
        await main.show();
        await main.setFocus();
      }
      if (openSettings) {
        const { emit } = await import('@tauri-apps/api/event');
        await emit('main:open-settings');
      }
      await hidePanelWindow();
    } catch (error) {
      console.warn('[tray-panel] open main window failed', error);
    }
  };

  const triggerLabel = prefs ? formatComboLabel(prefs.dictationHotkey) : '';
  const isHold = prefs?.hotkey?.mode === 'hold';
  const sceneMode = prefs?.sceneRecognition.globalMode ?? 'off';

  const preferredMicAvailable = Boolean(
    prefs?.microphoneDeviceName && mics.some(device => device.name === prefs.microphoneDeviceName),
  );
  const micValue = prefs?.microphoneDeviceName && (mics.length === 0 || preferredMicAvailable)
    ? prefs.microphoneDeviceName
    : '';
  const micOptions = useMemo(
    () => [
      { value: '', label: t('trayPanel.microphoneDefault') },
      ...mics
        .filter(device => device.name)
        .map(device => ({ value: device.name, label: device.name })),
    ],
    [mics, t],
  );

  return (
    <div
      style={{
        width: '100vw',
        height: '100vh',
        boxSizing: 'border-box',
        display: 'flex',
        flexDirection: 'column',
        overflow: 'hidden',
        background: 'var(--ol-surface)',
        borderRadius: 'var(--ol-r-lg)',
        boxShadow: 'var(--ol-shadow-xl)',
        fontFamily: 'var(--ol-font-sans)',
        color: 'var(--ol-ink)',
        userSelect: 'none',
      }}
    >
      {/* ── 品牌行 ── */}
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '13px 20px 2px', flexShrink: 0 }}>
        <img src="AppIcon.png" alt="" style={{ width: 18, height: 18, borderRadius: 4 }} />
        <span style={{ fontSize: 13, fontWeight: 700, letterSpacing: 0.3 }}>{t('app.name')}</span>
        <span
          style={{
            marginLeft: 'auto',
            fontFamily: 'var(--ol-font-mono)',
            fontSize: 9,
            letterSpacing: 1,
            color: 'var(--ol-ink-4)',
          }}
        >
          {APP_VERSION_LABEL}
        </span>
      </div>

      {/* ── 中部可滚动区 ── */}
      <div style={{ flex: 1, minHeight: 0, overflowY: 'auto', overflowX: 'hidden' }}>
        {/* 输出风格：内置四档收成一条分段控件（选中即当前，不再逐行铺开） */}
        <Block label={t('trayPanel.styleGroup')}>
          <Seg
            options={builtinPacks.map(pack => ({ value: pack.id, label: pack.name }))}
            value={activeId}
            onSelect={id => void onSelectPack(id)}
          />
        </Block>

        {/* 专家包：下拉收纳。选中即启用；选「未启用」或点上面任一输出风格即退出专家包 */}
        {expertPacks.length > 0 && (
          <Block label={t('trayPanel.expertGroup')}>
            <SelectLite
              value={expertPacks.some(pack => pack.id === activeId) ? activeId : ''}
              onChange={value => {
                if (value) {
                  void onSelectPack(value);
                  return;
                }
                // 选回「未启用」= 退出专家包,落回轻度润色(没有则第一档内置风格)。
                if (!expertPacks.some(pack => pack.id === activeId)) return;
                const fallback = builtinPacks.find(pack => pack.id === 'builtin.light') ?? builtinPacks[0];
                if (fallback) void onSelectPack(fallback.id);
              }}
              options={[
                { value: '', label: t('trayPanel.expertNone') },
                ...expertPacks.map(pack => ({ value: pack.id, label: pack.name })),
              ]}
              ariaLabel={t('trayPanel.expertGroup')}
              style={{ width: '100%', minWidth: 0, height: 30, fontSize: 12 }}
            />
          </Block>
        )}

        {/* 场景识别 / 麦克风：单行「标签 + 控件」 */}
        <InlineRow label={t('trayPanel.sceneGroup')}>
          <Seg
            options={[
              { value: 'off', label: t('trayPanel.sceneOff') },
              { value: 'suggest', label: t('trayPanel.sceneSuggest') },
              { value: 'auto', label: t('trayPanel.sceneAuto') },
            ]}
            value={sceneMode}
            onSelect={mode => void onSceneMode(mode as SceneRecognitionMode)}
          />
        </InlineRow>
        <InlineRow label={t('trayPanel.microphone')}>
          <SelectLite
            value={micValue}
            onChange={value => void onMicrophoneChange(value)}
            options={micOptions}
            ariaLabel={t('trayPanel.microphone')}
            style={{ width: '100%', minWidth: 0, height: 28, fontSize: 11.5 }}
          />
        </InlineRow>
      </div>

      {/* ── 底部动作行 ──
          「退出」按钮省略：后端没有暴露 exit/quit IPC 命令（托盘原生菜单已有退出）。 */}
      <div
        style={{
          flexShrink: 0,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          margin: '10px 10px 8px',
          padding: '10px 14px',
          borderRadius: 'var(--ol-r-md)',
          background: 'var(--ol-canvas)',
        }}
      >
        <FootLink accent onClick={() => void onOpenMainWindow()}>
          {t('trayPanel.openMain')}
        </FootLink>
        <FootLink onClick={() => void onOpenMainWindow(true)}>
          {t('trayPanel.settings')}
        </FootLink>
      </div>
      <div style={{ flexShrink: 0, textAlign: 'center', padding: '0 16px 11px' }}>
        <span
          style={{
            fontFamily: 'var(--ol-font-display)',
            fontStyle: 'italic',
            fontSize: 11,
            color: 'var(--ol-ink-4)',
          }}
        >
          Language is the world.
        </span>
      </div>
    </div>
  );
}

// ── 局部原子（仅本面板使用） ─────────────────────────────────────────────

function Block({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div style={{ padding: '12px 20px 0' }}>
      <div style={{ fontSize: 10.5, letterSpacing: 2, color: 'var(--ol-ink-4)', marginBottom: 7 }}>{label}</div>
      {children}
    </div>
  );
}

/** 单行「标签 + 控件」:场景识别 / 麦克风这类一眼可扫的次要设置。 */
function InlineRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 12, padding: '12px 20px 0' }}>
      <span style={{ fontSize: 10.5, letterSpacing: 2, color: 'var(--ol-ink-4)', flexShrink: 0 }}>{label}</span>
      <div style={{ flex: 1, minWidth: 0 }}>{children}</div>
    </div>
  );
}

/** 分段控件(输出风格四档 / 场景识别三态共用),选中段=纸底浮起 + accent 文字。 */
function Seg({
  options,
  value,
  onSelect,
}: {
  options: Array<{ value: string; label: string }>;
  value: string;
  onSelect: (value: string) => void;
}) {
  return (
    <div style={{ display: 'flex', gap: 2, padding: 3, borderRadius: 'var(--ol-r-md)', background: 'var(--ol-line-soft)' }}>
      {options.map(opt => {
        const on = value === opt.value;
        return (
          <button
            key={opt.value}
            type="button"
            className="ol-focus-ring"
            onClick={() => onSelect(opt.value)}
            title={opt.label}
            style={{
              flex: 1,
              minWidth: 0,
              padding: '5.5px 2px',
              fontSize: 11.5,
              fontFamily: 'inherit',
              fontWeight: on ? 600 : 500,
              border: 0,
              borderRadius: 'var(--ol-r-sm)',
              background: on ? 'var(--ol-surface)' : 'transparent',
              color: on ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)',
              boxShadow: on ? 'var(--ol-shadow-sm)' : 'none',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
              cursor: 'default',
            }}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

function FootLink({ accent = false, onClick, children }: { accent?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      className="ol-focus-ring"
      onClick={onClick}
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        gap: 6,
        padding: 0,
        border: 0,
        background: 'transparent',
        fontFamily: 'inherit',
        fontSize: 12,
        fontWeight: accent ? 600 : 400,
        color: accent ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
        cursor: 'default',
      }}
    >
      {children}
    </button>
  );
}
