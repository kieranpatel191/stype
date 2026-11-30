// 外观主题(经典 / 新版软纸)— 与 fontScale 同一模式:localStorage 是单一事实源,
// 窗口启动时读一次应用到 documentElement 的 data-ol-theme,个性化里改了就直接覆盖。
// token 值的双主题定义在 styles/tokens.css 的 :root[data-ol-theme='...'] 块里。

export type ThemeId = 'soft-current' | 'classic';

const THEME_KEY = 'ol-theme';

export function readTheme(): ThemeId {
  try {
    const v = window.localStorage.getItem(THEME_KEY);
    if (v === 'soft-current' || v === 'classic') return v;
  } catch { /* localStorage 不可用:忽略,落回默认 */ }
  return 'soft-current';
}

export function applyTheme(id: ThemeId): void {
  document.documentElement.setAttribute('data-ol-theme', id);
}

export function setTheme(id: ThemeId): void {
  applyTheme(id);
  try { window.localStorage.setItem(THEME_KEY, id); } catch { /* 忽略 */ }
}
