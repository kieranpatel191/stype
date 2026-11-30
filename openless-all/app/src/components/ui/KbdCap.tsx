// KbdCap — 快捷键键帽徽章(Soft Current 视觉契约的灵魂元素)。
// 纸浮雕质感:纸色帽面 + 底边加深,无描边;accent 款(琥珀实心)全应用只授予
// 主听写键(RightOption),表达"一个特权键"的层级。经典主题下同一结构,
// token 自动回落为白帽+浅灰底边,视觉兼容旧版。
// 用法:<KbdCap keys={['⌘','⇧','0']} /> 或 <KbdCap keys={['RightOption']} accent />

import type { CSSProperties } from 'react';

interface KbdCapProps {
  keys: string[];
  /** 特权款:琥珀(soft-current)/电光蓝(classic)实心。全应用仅主听写键使用。 */
  accent?: boolean;
  size?: 'sm' | 'md';
}

export function KbdCap({ keys, accent = false, size = 'md' }: KbdCapProps) {
  const isSm = size === 'sm';
  const capBase: CSSProperties = {
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    minWidth: isSm ? 18 : 22,
    height: isSm ? 18 : 22,
    padding: '0 6px',
    borderRadius: 5,
    fontFamily: 'var(--ol-font-mono)',
    fontSize: isSm ? 10.5 : 11.5,
    fontWeight: 500,
    lineHeight: 1,
    whiteSpace: 'nowrap',
  };
  const paperCap: CSSProperties = {
    ...capBase,
    background: 'var(--ol-surface)',
    color: 'var(--ol-ink-2)',
    // 纸浮雕:无描边,靠下缘一线加深 + 微影浮起
    boxShadow: '0 1.5px 0 var(--ol-line-strong), 0 1px 2px var(--ol-line-soft)',
  };
  const accentCap: CSSProperties = {
    ...capBase,
    background: 'var(--ol-blue)',
    color: 'var(--ol-white)',
    fontWeight: 600,
    boxShadow: '0 1.5px 0 var(--ol-blue-hover), 0 1px 3px var(--ol-blue-ring)',
  };
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
      {keys.map((k, i) => (
        <kbd key={i} style={accent ? accentCap : paperCap}>{k}</kbd>
      ))}
    </span>
  );
}
