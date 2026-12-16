// SettingsModal.tsx — centered sheet with sub-nav on the left.
//
// 设计原则：每个可见控件都必须可用。没有后端支撑的占位（账号 / 主题切换 / 启动项 /
// 开机自启）已从此弹窗移除，避免 "看似可点实际无效" 的负面体感。
// 待 backend 就位后再补回（参见 issue #69）。

import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from './Icon';
import { useAutoUpdate } from './AutoUpdate';
import { AboutUpdateControl, Settings as SettingsContent, Toggle, type SettingsSectionId } from '../pages/Settings';
import { Row } from './ui/Row';
import { SavedToast } from './SavedToast';
import { useSavedToastListener } from '../lib/savedEvent';
import { readFontScale, setFontScale, type FontScaleId } from '../lib/fontScale';
import { readTheme, setTheme, type ThemeId } from '../lib/theme';
import {
  exportErrorLog,
  fetchLatestBetaRelease,
  getUpdateChannel,
  openExternal,
  setUpdateChannel,
  type LatestBetaRelease,
  type UpdateChannel,
} from '../lib/ipc';
import type { OS } from './WindowChrome';

interface SettingsModalProps {
  os: OS;
  onClose: () => void;
  initialSettingsSection?: SettingsSectionId;
}

// 稳定 ID（与 i18n key 一致，方便 modal.sections.* 渲染）。
type ModalSectionId = 'settings' | 'personalize' | 'about' | 'helpCenter' | 'releaseNotes';

interface ModalNavItem {
  id: string;
  icon: string;
  external?: boolean;
  href?: string;
}

interface ModalGroup {
  items: ModalNavItem[];
}

export function SettingsModal({ os: _os, onClose, initialSettingsSection }: SettingsModalProps) {
  const { t } = useTranslation();
  const [section, setSection] = useState<ModalSectionId>('settings');
  const savedToast = useSavedToastListener();
  const groups: ModalGroup[] = [
    {
      items: [
        { id: 'settings', icon: 'settings' },
        { id: 'personalize', icon: 'sparkle' },
        { id: 'about', icon: 'info' },
      ],
    },
    {
      items: [
        { id: 'helpCenter', icon: 'help' },
        { id: 'releaseNotes', icon: 'doc' },
      ],
    },
  ];

  // 与 sidebar nav 一致的滑动指示器：仅第一组（可选中）有 pill；外链组永远不 active 不画 pill。
  const groupRefs = useRef<Array<Array<HTMLButtonElement | null>>>([[], []]);
  const [pillRect, setPillRect] = useState<{ group: number; top: number; height: number } | null>(null);
  useLayoutEffect(() => {
    const groupIndex = groups.findIndex(group => group.items.some(item => item.id === section));
    const idx = groupIndex >= 0 ? groups[groupIndex].items.findIndex(it => it.id === section) : -1;
    const el = groupIndex >= 0 && idx >= 0 ? groupRefs.current[groupIndex]?.[idx] : null;
    if (!el) return;
    setPillRect({ group: groupIndex, top: el.offsetTop, height: el.offsetHeight });
  }, [section]);

  return (
    <div
      onClick={onClose}
      style={{
        position: 'absolute', inset: 0,
        background: 'rgba(15,17,22,0.32)',
        backdropFilter: 'blur(8px) saturate(140%)',
        WebkitBackdropFilter: 'blur(8px) saturate(140%)',
        display: 'flex', alignItems: 'center', justifyContent: 'center',
        padding: 28,
        zIndex: 50,
        animation: 'ol-modal-fade .2s var(--ol-motion-soft)',
      }}>

      <div
        onClick={(e) => e.stopPropagation()}
        style={{
          width: '100%', maxWidth: 880, height: '100%', maxHeight: 600,
          background: 'var(--ol-surface)',
          borderRadius: 'var(--ol-r-lg)',
          border: '0.5px solid var(--ol-line)',
          boxShadow: 'var(--ol-shadow-xl)',
          display: 'flex', overflow: 'hidden',
          animation: 'ol-modal-pop .28s var(--ol-motion-spring)',
          position: 'relative',
        }}>

        {/* sub-sidebar */}
        <aside
          style={{
            width: 200, flexShrink: 0,
            background: 'var(--ol-surface-2)',
            borderRight: '0.5px solid var(--ol-line-soft)',
            padding: '18px 12px',
            display: 'flex', flexDirection: 'column', gap: 14,
          }}>

          {groups.map((g, gi) => (
            <div key={gi} style={{ position: 'relative', display: 'flex', flexDirection: 'column', gap: 1, paddingTop: gi === 1 ? 8 : 0, borderTop: gi === 1 ? '0.5px solid var(--ol-line-soft)' : 'none' }}>
              {pillRect?.group === gi && (
                <div
                  aria-hidden
                  style={{
                    position: 'absolute',
                    left: 0,
                    right: 0,
                    top: pillRect.top,
                    height: pillRect.height,
                    background: 'var(--ol-surface)',
                    borderRadius: 'var(--ol-r-md)',
                    boxShadow: 'var(--ol-shadow-sm)',
                    transition: 'top 0.36s var(--ol-motion-spring), height 0.36s var(--ol-motion-spring)',
                    pointerEvents: 'none',
                    zIndex: 0,
                  }}
                />
              )}
              {g.items.map((it, idx) => {
                const active = section === it.id && !it.external;
                return (
                  <button
                    key={it.id}
                    ref={el => {
                      if (!groupRefs.current[gi]) groupRefs.current[gi] = [];
                      groupRefs.current[gi][idx] = el;
                    }}
                    onClick={() => {
                      if (it.external && it.href) {
                        void openExternal(it.href);
                      } else {
                        setSection(it.id as ModalSectionId);
                      }
                    }}
                    className={active ? 'ol-nav-btn ol-nav-btn-active' : 'ol-nav-btn'}
                    style={{
                      display: 'flex', alignItems: 'center', gap: 10,
                      padding: '7px 10px',
                      borderRadius: 8, border: 0,
                      background: 'transparent',
                      fontFamily: 'inherit', fontSize: 13,
                      cursor: 'default', textAlign: 'left',
                      position: 'relative',
                      zIndex: 1,
                      transition: 'color 0.16s var(--ol-motion-quick), background 0.16s var(--ol-motion-quick)',
                    }}>

                    <Icon name={it.icon} size={14} />
                    <span style={{ flex: 1 }}>{t(`modal.sections.${it.id}`)}</span>
                    {it.external && <Icon name="external" size={11} />}
                  </button>
                );
              })}
            </div>
          ))}
        </aside>

        {/* content — 父容器 overflow:hidden + 列向 flex；X 和 h2 固定在头部，
            只有最里层的 scroll wrapper 真正滚动。这样模态左 sidebar、关闭按钮、
            section 标题都不会跟着内容一起飘。 */}
        <div style={{ flex: 1, minWidth: 0, overflow: 'hidden', position: 'relative', display: 'flex', flexDirection: 'column' }}>
          {/* "已保存"toast 在内容区右上角；right:54 避开 28×28 关闭按钮 + 12px gap。
              CredentialField 等通过 emitSaved 发事件，useSavedToastListener 接收。 */}
          <SavedToast
            saveState={savedToast.state}
            message={savedToast.message}
            offsetStyle={{ top: 16, right: 54 }}
          />
          <button
            onClick={onClose}
            style={{
              position: 'absolute', top: 14, right: 14, zIndex: 2,
              width: 28, height: 28, border: 0, borderRadius: 999,
              background: 'transparent', color: 'var(--ol-ink-3)',
              display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
              cursor: 'default',
              transition: 'background 0.16s var(--ol-motion-quick)',
            }}
            onMouseEnter={e => (e.currentTarget.style.background = 'rgba(0,0,0,0.05)')}
            onMouseLeave={e => (e.currentTarget.style.background = 'transparent')}
            title={t('common.close')}>

            <Icon name="close" size={14} />
          </button>

          <h2 style={{ margin: 0, padding: '22px 28px 8px', fontSize: 22, fontWeight: 600, letterSpacing: '-0.02em', flexShrink: 0 }}>{t(`modal.sections.${section}`)}</h2>

          {section === 'settings' ? (
            // SettingsContent 自己接管 flex:1 + 内部右栏 scroll，外层不能再加 overflow:auto。
            <div style={{ flex: 1, minHeight: 0, padding: '10px 28px 28px', display: 'flex', flexDirection: 'column' }}>
              <SettingsContent embedded initialSection={initialSettingsSection} />
            </div>
          ) : (
            // personalize / about 短内容：单一 scroll wrapper，超出时本块滚动。
            <div className="ol-thinscroll" style={{ flex: 1, minHeight: 0, overflow: 'auto', padding: '10px 28px 28px' }}>
              {section === 'personalize' && <PersonalizeSection />}
              {section === 'about' && <AboutMini />}
              {section === 'helpCenter' && <HelpCenterPanel />}
              {section === 'releaseNotes' && <ReleaseNotesPanel />}
            </div>
          )}
        </div>
      </div>

      <style>{`
        @keyframes ol-modal-fade {
          from { opacity: 0; backdrop-filter: blur(0); -webkit-backdrop-filter: blur(0); }
          to   { opacity: 1; backdrop-filter: blur(8px) saturate(140%); -webkit-backdrop-filter: blur(8px) saturate(140%); }
        }
        @keyframes ol-modal-pop {
          from { opacity: 0; transform: translateY(8px) scale(.98); filter: blur(8px); }
          to   { opacity: 1; transform: translateY(0) scale(1); filter: blur(0); }
        }
      `}</style>
    </div>
  );
}

function PersonalizeSection() {
  const { t } = useTranslation();
  // 玻璃强度持久化到 localStorage，并实时写入 CSS var --ol-glass-blur。
  // 这是 CSS-only 的层（影响 backdrop-filter 的内层强度）；macOS NSVisualEffectView
  // 是另一层，由 Tauri 在窗口创建时一次性配置，运行时改动需要重启 App。
  const [blur, setBlur] = useState<number>(() => {
    const saved = window.localStorage.getItem('ol.glassBlur');
    return saved ? Number(saved) : 22;
  });

  useEffect(() => {
    document.documentElement.style.setProperty('--ol-glass-blur', `${blur}px`);
    window.localStorage.setItem('ol.glassBlur', String(blur));
  }, [blur]);

  const [fontScale, setFontScaleState] = useState<FontScaleId>(() => readFontScale());
  const applyFontScaleChoice = (next: FontScaleId) => {
    setFontScaleState(next);
    setFontScale(next);
  };
  const fontOptions: Array<[FontScaleId, string]> = [
    ['small', t('modal.personalize.fontSmall')],
    ['medium', t('modal.personalize.fontMedium')],
    ['large', t('modal.personalize.fontLarge')],
  ];

  // 外观主题 — 与字体档位同一模式(localStorage 单一事实源,见 lib/theme.ts)。
  const [theme, setThemeState] = useState<ThemeId>(() => readTheme());
  const applyThemeChoice = (next: ThemeId) => {
    setThemeState(next);
    setTheme(next);
  };
  const themeOptions: Array<[ThemeId, string]> = [
    ['soft-current', t('modal.personalize.themeSoft')],
    ['classic', t('modal.personalize.themeClassic')],
  ];

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <Row label={t('modal.personalize.theme')} desc={t('modal.personalize.themeDesc')}>
        <div style={{ display: 'flex', gap: 4, padding: 2, background: 'rgba(0,0,0,0.04)', borderRadius: 8 }}>
          {themeOptions.map(([id, label]) => {
            const selected = theme === id;
            return (
              <button
                key={id}
                onClick={() => applyThemeChoice(id)}
                style={{
                  minWidth: 88,
                  height: 28,
                  border: 0,
                  borderRadius: 6,
                  background: selected ? 'var(--ol-surface)' : 'transparent',
                  color: selected ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  fontFamily: 'inherit',
                  fontSize: 12,
                  fontWeight: selected ? 600 : 500,
                  cursor: 'default',
                  boxShadow: selected ? '0 1px 2px rgba(0,0,0,.06), 0 0 0 0.5px rgba(0,0,0,.06)' : 'none',
                  transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), box-shadow 0.18s var(--ol-motion-soft)',
                  padding: '0 12px',
                }}
              >
                {label}
              </button>
            );
          })}
        </div>
      </Row>
      <Row label={t('modal.personalize.font')} desc={t('modal.personalize.fontDesc')}>
        <div style={{ display: 'flex', gap: 4, padding: 2, background: 'rgba(0,0,0,0.04)', borderRadius: 8 }}>
          {fontOptions.map(([id, label]) => {
            const selected = fontScale === id;
            return (
              <button
                key={id}
                onClick={() => applyFontScaleChoice(id)}
                style={{
                  minWidth: 64,
                  height: 28,
                  border: 0,
                  borderRadius: 6,
                  background: selected ? '#fff' : 'transparent',
                  color: selected ? 'var(--ol-ink)' : 'var(--ol-ink-3)',
                  fontFamily: 'inherit',
                  fontSize: 12,
                  fontWeight: selected ? 600 : 500,
                  cursor: 'default',
                  boxShadow: selected ? '0 1px 2px rgba(0,0,0,.06), 0 0 0 0.5px rgba(0,0,0,.06)' : 'none',
                  transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), box-shadow 0.18s var(--ol-motion-soft)',
                  padding: '0 12px',
                }}
              >
                {label}
              </button>
            );
          })}
        </div>
      </Row>
      <Row label={t('modal.personalize.blur')} desc={t('modal.personalize.blurDesc')}>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
          <input
            type="range"
            min="0"
            max="48"
            value={blur}
            onChange={e => setBlur(Number(e.target.value))}
            style={{ width: 200, accentColor: 'var(--ol-blue)' }}
          />
          <span style={{ fontSize: 12, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-3)', minWidth: 36 }}>
            {blur}px
          </span>
        </div>
      </Row>
    </div>
  );
}

function AboutMini() {
  const { t } = useTranslation();
  const [exportStatus, setExportStatus] = useState<'idle' | 'busy' | 'ok' | 'err'>('idle');
  const [exportMessage, setExportMessage] = useState<string>('');

  const onExportLog = async () => {
    setExportStatus('busy');
    setExportMessage('');
    try {
      const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
      const target = await exportErrorLog(`openless-${ts}.log`);
      if (target == null) {
        setExportStatus('idle');
        return;
      }
      setExportStatus('ok');
      setExportMessage(target);
      window.setTimeout(() => setExportStatus('idle'), 4000);
    } catch (err) {
      setExportStatus('err');
      setExportMessage(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 14, marginBottom: 16 }}>
        <img src="AppIcon.png" alt="" style={{ width: 56, height: 56, borderRadius: 13, boxShadow: '0 4px 10px rgba(0,0,0,.10), 0 0 0 0.5px rgba(0,0,0,.06)' }} />
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 17, fontWeight: 600 }}>Stype</div>
          <AboutUpdateControl tagline={t('modal.about.tagline')} />
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginTop: 8 }}>
            <InfoPill>{ABOUT_PANEL_COPY.badges.trial}</InfoPill>
            <InfoPill>{ABOUT_PANEL_COPY.badges.localFirst}</InfoPill>
            <InfoPill>{ABOUT_PANEL_COPY.badges.openlessBase}</InfoPill>
          </div>
        </div>
      </div>
      <InfoGrid>
        <InfoCard title={ABOUT_PANEL_COPY.whatTitle} body={ABOUT_PANEL_COPY.whatBody} />
        <InfoCard title={ABOUT_PANEL_COPY.versionTitle} body={ABOUT_PANEL_COPY.versionBody} />
        <InfoCard title={ABOUT_PANEL_COPY.privacyTitle} body={ABOUT_PANEL_COPY.privacyBody} />
      </InfoGrid>
      <InfoSection title={ABOUT_PANEL_COPY.thanksTitle}>
        <div style={calloutStyle}>
          <span style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
            {ABOUT_PANEL_COPY.thanksBody}
          </span>
        </div>
      </InfoSection>
      <InfoSection title={ABOUT_PANEL_COPY.advantagesTitle}>
        <InfoGrid>
          <InfoCard title={ABOUT_PANEL_COPY.advantages.typeless.title} body={ABOUT_PANEL_COPY.advantages.typeless.body} />
          <InfoCard title={ABOUT_PANEL_COPY.advantages.openless.title} body={ABOUT_PANEL_COPY.advantages.openless.body} />
          <InfoCard title={ABOUT_PANEL_COPY.advantages.taste.title} body={ABOUT_PANEL_COPY.advantages.taste.body} />
        </InfoGrid>
      </InfoSection>
      <Row label={t('modal.about.exportErrorLog')} desc={t('modal.about.exportErrorLogDesc')}>
        <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
          <button style={btnGhost} onClick={onExportLog} disabled={exportStatus === 'busy'}>
            {exportStatus === 'busy' ? t('modal.about.exporting') : t('modal.about.exportErrorLogBtn')}
          </button>
          {exportStatus === 'ok' && (
            <span style={{ fontSize: 11, color: 'var(--ol-ok)', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', maxWidth: 220 }}
                  title={exportMessage}>
              {t('modal.about.exportSuccess')}
            </span>
          )}
          {exportStatus === 'err' && (
            <span style={{ fontSize: 11, color: 'var(--ol-err)', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', maxWidth: 220 }}
                  title={exportMessage}>
              {t('modal.about.exportFailed')}
            </span>
          )}
        </div>
      </Row>
      <Row label={t('modal.about.privacy')} desc={t('modal.about.privacyDesc')}>
        <span style={{ fontSize: 11, padding: '3px 8px', borderRadius: 999, background: 'var(--ol-blue-soft)', color: 'var(--ol-blue)', fontWeight: 500 }}>{t('modal.about.localFirst')}</span>
      </Row>
      <AutoCheckUpdatesRow />
      <BetaChannelControl />
    </div>
  );
}

function AutoCheckUpdatesRow() {
  const { t } = useTranslation();
  const u = useAutoUpdate();
  return (
    <Row label={t('settings.about.autoCheckUpdatesLabel')} desc={t('settings.about.autoCheckUpdatesDesc')}>
      <Toggle on={u.autoCheckUpdates} onToggle={next => void u.setAutoCheck(next)} />
    </Row>
  );
}

function HelpCenterPanel() {
  const quickSteps = [
    HELP_CENTER_COPY.quick.steps.open,
    HELP_CENTER_COPY.quick.steps.configure,
    HELP_CENTER_COPY.quick.steps.permission,
    HELP_CENTER_COPY.quick.steps.test,
  ];
  const setupSteps = [
    [HELP_CENTER_COPY.setup.providers.title, HELP_CENTER_COPY.setup.providers.body],
    [HELP_CENTER_COPY.setup.permissions.title, HELP_CENTER_COPY.setup.permissions.body],
    [HELP_CENTER_COPY.setup.overview.title, HELP_CENTER_COPY.setup.overview.body],
  ];
  const faqs = [
    [HELP_CENTER_COPY.faq.hotkey.q, HELP_CENTER_COPY.faq.hotkey.a],
    [HELP_CENTER_COPY.faq.insert.q, HELP_CENTER_COPY.faq.insert.a],
    [HELP_CENTER_COPY.faq.models.q, HELP_CENTER_COPY.faq.models.a],
    [HELP_CENTER_COPY.faq.vocab.q, HELP_CENTER_COPY.faq.vocab.a],
    [HELP_CENTER_COPY.faq.llm.q, HELP_CENTER_COPY.faq.llm.a],
  ];

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <PanelHero
        eyebrow={HELP_CENTER_COPY.eyebrow}
        title={HELP_CENTER_COPY.title}
        body={HELP_CENTER_COPY.desc}
        icon="help"
      />
      <InfoSection title={HELP_CENTER_COPY.quick.title}>
        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4, minmax(0, 1fr))', gap: 8 }}>
          {quickSteps.map((step, idx) => (
            <div key={idx} style={miniStepStyle}>
              <span style={stepIndexStyle}>{idx + 1}</span>
              <span style={{ fontSize: 11.5, lineHeight: 1.45, color: 'var(--ol-ink-2)' }}>{step}</span>
            </div>
          ))}
        </div>
      </InfoSection>
      <InfoSection title={HELP_CENTER_COPY.setup.title}>
        <InfoGrid>
          {setupSteps.map(([title, body]) => <InfoCard key={title} title={title} body={body} />)}
        </InfoGrid>
      </InfoSection>
      <InfoSection title={HELP_CENTER_COPY.faq.title}>
        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
          {faqs.map(([q, a]) => <InfoCard key={q} title={q} body={a} />)}
        </div>
      </InfoSection>
      <div style={calloutStyle}>
        <span style={{ fontSize: 12, fontWeight: 700, color: 'var(--ol-ink)' }}>{HELP_CENTER_COPY.testSentenceTitle}</span>
        <span style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>{HELP_CENTER_COPY.testSentence}</span>
      </div>
    </div>
  );
}

function ReleaseNotesPanel() {
  const updates = [
    [RELEASE_NOTES_COPY.updates.setup.title, RELEASE_NOTES_COPY.updates.setup.body],
    [RELEASE_NOTES_COPY.updates.doctor.title, RELEASE_NOTES_COPY.updates.doctor.body],
    [RELEASE_NOTES_COPY.updates.models.title, RELEASE_NOTES_COPY.updates.models.body],
    [RELEASE_NOTES_COPY.updates.trial.title, RELEASE_NOTES_COPY.updates.trial.body],
    [RELEASE_NOTES_COPY.updates.vocab.title, RELEASE_NOTES_COPY.updates.vocab.body],
    [RELEASE_NOTES_COPY.updates.privacy.title, RELEASE_NOTES_COPY.updates.privacy.body],
  ];
  const limits = [
    RELEASE_NOTES_COPY.limits.trial,
    RELEASE_NOTES_COPY.limits.smoke,
    RELEASE_NOTES_COPY.limits.localAsr,
    RELEASE_NOTES_COPY.limits.permissions,
  ];

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <PanelHero
        eyebrow={RELEASE_NOTES_COPY.eyebrow}
        title={RELEASE_NOTES_COPY.title}
        body={RELEASE_NOTES_COPY.desc}
        icon="doc"
      />
      <InfoSection title={RELEASE_NOTES_COPY.updatesTitle}>
        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
          {updates.map(([title, body]) => <InfoCard key={title} title={title} body={body} />)}
        </div>
      </InfoSection>
      <InfoSection title={RELEASE_NOTES_COPY.limitsTitle}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 7 }}>
          {limits.map(item => (
            <div key={item} style={{ display: 'flex', gap: 8, alignItems: 'flex-start', fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.55 }}>
              <span style={{ width: 6, height: 6, borderRadius: 999, background: 'var(--ol-warn)', marginTop: 6, flexShrink: 0 }} />
              <span>{item}</span>
            </div>
          ))}
        </div>
      </InfoSection>
    </div>
  );
}

function PanelHero({ eyebrow, title, body, icon }: { eyebrow: string; title: string; body: string; icon: string }) {
  return (
    <div style={{
      display: 'flex',
      gap: 12,
      alignItems: 'flex-start',
      padding: 14,
      borderRadius: 12,
      border: '0.5px solid var(--ol-line)',
      background: 'linear-gradient(180deg, rgba(255,255,255,0.86), rgba(247,249,252,0.76))',
    }}>
      <div style={{ width: 34, height: 34, borderRadius: 10, background: 'var(--ol-blue-soft)', color: 'var(--ol-blue)', display: 'flex', alignItems: 'center', justifyContent: 'center', flexShrink: 0 }}>
        <Icon name={icon} size={17} />
      </div>
      <div style={{ minWidth: 0 }}>
        <div style={{ fontSize: 10.5, fontWeight: 700, color: 'var(--ol-blue)', letterSpacing: 0, marginBottom: 4 }}>{eyebrow}</div>
        <div style={{ fontSize: 16, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 4 }}>{title}</div>
        <div style={{ fontSize: 12, lineHeight: 1.55, color: 'var(--ol-ink-3)' }}>{body}</div>
      </div>
    </div>
  );
}

function InfoSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
      <h3 style={{ margin: 0, fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)' }}>{title}</h3>
      {children}
    </section>
  );
}

function InfoGrid({ children }: { children: ReactNode }) {
  return (
    <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 8 }}>
      {children}
    </div>
  );
}

function InfoCard({ title, body }: { title: string; body: string }) {
  return (
    <div style={{
      minWidth: 0,
      borderRadius: 10,
      border: '0.5px solid var(--ol-line)',
      background: 'rgba(255,255,255,0.74)',
      padding: '10px 11px',
    }}>
      <div style={{ fontSize: 12, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 4 }}>{title}</div>
      <div style={{ fontSize: 11.5, lineHeight: 1.5, color: 'var(--ol-ink-3)' }}>{body}</div>
    </div>
  );
}

function InfoPill({ children }: { children: ReactNode }) {
  return (
    <span style={{ fontSize: 11, padding: '3px 8px', borderRadius: 999, background: 'rgba(37,99,235,0.08)', color: 'var(--ol-blue)', fontWeight: 700 }}>
      {children}
    </span>
  );
}

// Beta 渠道开关：物理隔离的 opt-in，不接 auto-update。
// - 关闭状态 = 正式版渠道，默认行为，用户从「检查更新」拿正式 release
// - 打开 = 用户主动加入 Beta；写 prefs（无重启需要）+ 拉一次最新 prerelease 信息
// - 点"打开 GitHub"跳浏览器到具体的 Beta release 页面，用户手动下载安装
// 不在 Beta 渠道时不发起 GitHub API 请求，避免空切换浪费配额。
function BetaChannelControl() {
  const { t } = useTranslation();
  const [channel, setChannel] = useState<UpdateChannel>('stable');
  const [latest, setLatest] = useState<LatestBetaRelease | null>(null);
  const [status, setStatus] = useState<'idle' | 'fetching' | 'empty' | 'error'>('idle');
  const [errorMessage, setErrorMessage] = useState<string>('');

  useEffect(() => {
    let cancelled = false;
    void getUpdateChannel()
      .then(c => { if (!cancelled) setChannel(c); })
      .catch(() => { /* fall back to stable already in initial state */ });
    return () => { cancelled = true; };
  }, []);

  const fetchBeta = async () => {
    setStatus('fetching');
    setErrorMessage('');
    try {
      const info = await fetchLatestBetaRelease();
      if (info == null) {
        setLatest(null);
        setStatus('empty');
      } else {
        setLatest(info);
        setStatus('idle');
      }
    } catch (err) {
      setStatus('error');
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  };

  const onToggle = async (next: boolean) => {
    const target: UpdateChannel = next ? 'beta' : 'stable';
    setChannel(target);
    try {
      await setUpdateChannel(target);
    } catch (err) {
      setStatus('error');
      setErrorMessage(err instanceof Error ? err.message : String(err));
      // 写入失败时回滚 UI，免得用户以为切成功了。
      setChannel(target === 'beta' ? 'stable' : 'beta');
      return;
    }
    if (target === 'beta') {
      void fetchBeta();
    } else {
      setLatest(null);
      setStatus('idle');
      setErrorMessage('');
    }
  };

  return (
    <>
      <Row label={t('settings.about.betaChannelLabel')} desc={t('settings.about.betaChannelDesc')}>
        <Toggle on={channel === 'beta'} onToggle={onToggle} />
      </Row>
      {channel === 'beta' && (
        <div style={{ fontSize: 11, color: 'var(--ol-ink-3)', marginTop: -4, marginBottom: 12, lineHeight: 1.6 }}>
          {status === 'fetching' && <span>{t('settings.about.betaChannelFetching')}</span>}
          {status === 'empty' && <span>{t('settings.about.betaChannelNoBeta')}</span>}
          {status === 'error' && (
            <span style={{ color: 'var(--ol-err)' }} title={errorMessage}>
              {t('settings.about.betaChannelFetchError')}
            </span>
          )}
          {status === 'idle' && latest && (
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <span>
                {t('settings.about.betaChannelLatestPrefix')} <code style={{ fontFamily: 'var(--ol-font-mono)' }}>{latest.tagName}</code>
              </span>
              <button style={btnGhost} onClick={() => openExternal(latest.htmlUrl)}>
                {t('settings.about.betaChannelDownloadBtn')}
              </button>
              <button style={btnGhost} onClick={fetchBeta} title={t('settings.about.betaChannelRefresh')}>
                <Icon name="refresh" size={12} />
              </button>
            </div>
          )}
          {status === 'idle' && !latest && (
            <button style={btnGhost} onClick={fetchBeta}>
              {t('settings.about.betaChannelFetchBtn')}
            </button>
          )}
        </div>
      )}
    </>
  );
}

const ABOUT_PANEL_COPY = {
  badges: {
    trial: 'v1.6 正式版',
    localFirst: '本地优先',
    openlessBase: '基于 OpenLess (MIT)',
  },
  whatTitle: 'Stype 是什么',
  whatBody: '一款本地优先的桌面智能语音输入与 AI 原位创作套件，把口述与指令瞬间转化为落入光标的高质量文本。',
  versionTitle: '当前版本定位',
  versionBody: 'v1.6.0 全面落地全栈识别与语境判断闭环（光标 8 秒原位改字自动沉淀词库、中英音译与口语数字自纠真值锁协同）及署名级极速常驻引擎（常驻内存直降 73%、2.2s 听写硬看门狗与物理级零丢字）。',
  privacyTitle: '隐私原则',
  privacyBody: '历史、词库、24h 音频黑匣子与偏好默认仅存本机；支持应用级隐私气隙保护，API 密钥仅存系统钥匙串。',
  thanksTitle: '致谢',
  thanksBody: '感谢 OpenLess 提供开源基座。Stype 继承了它的本地桌面能力、快捷键链路和基础设置框架，并在此基础上继续打磨中文语音输入体验。感谢 xyz 恒总提供的《学习app》对「划词问答」的基座支持。',
  advantagesTitle: '相较 Typeless / OpenLess 的优势',
  advantages: {
    typeless: {
      title: '比 Typeless 更可解释',
      body: '不只追求“说完就写”，还把 Provider 是否可用、权限是否就绪、模型是否验证过清楚展示出来。',
    },
    openless: {
      title: '比 OpenLess 更贴近中文使用',
      body: '强化火山 ASR、常用词纠错、History → Vocab 学习流和首次配置闭环，更适合中文口述和小白上手。',
    },
    taste: {
      title: '更有人味的细节',
      body: '把真实输入测试、错误原因、模型验证和隐私边界做成用户能看懂的界面，而不是只留给工程日志。',
    },
  },
};

const HELP_CENTER_COPY = {
  eyebrow: 'GET STARTED',
  title: '第一次使用，从这里开始',
  desc: '按顺序完成 Provider、权限和真实输入测试，不需要先理解 ASR、LLM 或日志。',
  quick: {
    title: '快速开始',
    steps: {
      open: '打开 Stype',
      configure: '完成 Provider 配置',
      permission: '确认麦克风和辅助功能',
      test: '回概览录一句测试',
    },
  },
  setup: {
    title: '第一次配置应该看哪里',
    providers: {
      title: '先看提供商',
      body: '确认语音识别服务已配置，并通过连接检查。',
    },
    permissions: {
      title: '再看权限',
      body: '确认麦克风、辅助功能和全局快捷键可用。',
    },
    overview: {
      title: '最后回概览',
      body: '把光标放到输入框，按快捷键说一句，确认写入结果。',
    },
  },
  faq: {
    title: '常见问题',
    hotkey: {
      q: '为什么按快捷键没反应？',
      a: '先检查辅助功能权限和全局快捷键状态，授权后通常要完全退出并重开。',
    },
    insert: {
      q: '为什么识别了但没写入？',
      a: '多半是辅助功能、目标应用焦点或输入法状态问题，先用 TextEdit 测试。',
    },
    models: {
      q: '为什么模型列表很少？',
      a: 'Stype 只展示真实调用验证通过的模型，没有通过的候选会被隐藏。',
    },
    vocab: {
      q: '为什么有些词总听错？',
      a: '去历史里把这次听错加入“我的常用说法”，之后会优先修正。',
    },
    llm: {
      q: 'LLM 未验证还能用吗？',
      a: '可以先测原文输入；LLM 验证只影响 AI 润色，不影响基础转写。',
    },
  },
  testSentenceTitle: '推荐测试句',
  testSentence: '“你好 Stype，这是一次本机语音输入测试。” 如果能写入 TextEdit，基础链路就可用。',
};

const RELEASE_NOTES_COPY = {
  eyebrow: 'RELEASE v1.6.0',
  title: 'Stype v1.6.0 · 语言即世界',
  desc: '全面打通全栈语音识别与语境判断闭环，实测高难中英混说准确率跃升至 100%，并落地署名级零丢字与超低内存常驻架构。',
  updatesTitle: 'v1.6.0 核心升级',
  updates: {
    setup: {
      title: '全栈语境偏置与中英音译精准还原',
      body: '融合宿主应用词表、活跃代码仓符号雷达与光标上下文实时注入 52 词声学热词，精准还原 GitHub issue / MD 文件 / 喂给主会话 / Codex App 等中英音译与行业专名。',
    },
    doctor: {
      title: '8 秒原位改字自动沉淀个人词库',
      body: '上屏后 8 秒内在光标处顺手修改的同音或音译错词将自动学习并写入「词库」，下一句即刻生效且支持随时透明开关。',
    },
    models: {
      title: '署名级零丢字与 2.2s 硬看门狗',
      body: '新增听写 1.4s 首包 / 2.2s 定稿双层硬超时、流式中间稿无损回收及停录转圈按 Esc 保稿直出，彻底终结弱网与代理抖动卡顿丢字。',
    },
    trial: {
      title: '常驻物理内存直降 73% 与智能连接保活',
      body: '182MB 本地朗读引擎改为按需懒加载（常驻内存降至 ~120MB），火山流式通道支持 3 分钟活跃窗口平滑续热，实现按下即出字。',
    },
    vocab: {
      title: '语义真值锁支持口语数字自纠',
      body: '智能识别“两点呃不对三点半”等口语即时撤回与音译纠偏，在放行自然改口的同时严密拦截大模型数字与否定词幻觉篡改。',
    },
    privacy: {
      title: '密码管理器隐私气隙默认开启',
      body: '内置密码管理器隐私气隙默认激活并支持静默开机自启常驻菜单栏，API 密钥仅存系统钥匙串。',
    },
  },
  limitsTitle: '使用说明与注意事项',
  limits: {
    trial: '若直接从只读 .dmg 磁盘镜像双击运行，应用会智能提示先拖入 /Applications 文件夹后再执行原位自动更新。',
    smoke: '端侧离线模型首次切换需在「离线语音引擎」页面一键下载（国内网络自动启用镜像加速）。',
    localAsr: '开启「双擎实时字幕协同」需同时下载通用极速版与千问专业版，松手后自动用上下文引擎高精度重评定稿。',
    permissions: '升级版本继续保持 com.openless.app 签名身份，覆盖升级无需重新配置 macOS 辅助功能与麦克风授权。',
  },
};

const btnGhost: CSSProperties = {
  padding: '5px 10px', fontSize: 12, borderRadius: 6,
  border: '0.5px solid var(--ol-line-strong)',
  background: '#fff', color: 'var(--ol-ink-2)',
  cursor: 'default', fontFamily: 'inherit',
  transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
};

const miniStepStyle: CSSProperties = {
  minWidth: 0,
  display: 'flex',
  gap: 8,
  alignItems: 'flex-start',
  padding: 10,
  borderRadius: 10,
  border: '0.5px solid var(--ol-line)',
  background: 'rgba(255,255,255,0.72)',
};

const stepIndexStyle: CSSProperties = {
  width: 18,
  height: 18,
  borderRadius: 999,
  background: 'var(--ol-blue)',
  color: '#fff',
  display: 'inline-flex',
  alignItems: 'center',
  justifyContent: 'center',
  fontSize: 10,
  fontWeight: 800,
  flexShrink: 0,
};

const calloutStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 5,
  padding: 12,
  borderRadius: 10,
  border: '0.5px solid rgba(37,99,235,0.18)',
  background: 'rgba(37,99,235,0.06)',
};
