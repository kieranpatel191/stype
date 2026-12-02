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
    gap: 5,
    minWidth: isSm ? 20 : 23,
    height: isSm ? 20 : 22,
    padding: isSm ? '0 7px' : '0 8px',
    borderRadius: 5,
    fontFamily: 'var(--ol-font-sans)',
    fontSize: isSm ? 11 : 11.5,
    fontWeight: 450,
    lineHeight: 1,
    whiteSpace: 'nowrap',
    background: 'var(--ol-surface)',
    color: 'var(--ol-ink)',
    boxShadow: '0 0.5px 1px rgba(0, 0, 0, 0.06), 0 0 0 0.5px rgba(0, 0, 0, 0.11)',
  };
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
      {keys.map((k, i) => (
        <kbd key={i} style={capBase}>
          {accent && i === 0 && (
            <span
              aria-hidden="true"
              style={{
                width: 4.5,
                height: 4.5,
                borderRadius: '50%',
                background: 'var(--ol-blue)',
                flexShrink: 0,
              }}
            />
          )}
          {k}
        </kbd>
      ))}
    </span>
  );
}
