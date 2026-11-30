// HotkeyLine — 说明文案里的快捷键渲染为「映射真实配置的键帽」。
// 铁律:用户可自定义快捷键,任何使用说明不得写死键位。
// i18n 文案里用哨兵占位(如 ⟦hotkey⟧/⟦record⟧,不走 i18next 插值),
// 本组件按 caps 表把哨兵换成 KbdCap 键帽,其余原样为文本。

import type { ReactNode } from 'react';
import { KbdCap } from './KbdCap';

const TOKEN_PATTERN = /(⟦[a-z]+⟧)/g;

export function HotkeyLine({
  template,
  caps,
  accentKeys = [],
}: {
  template: string;
  /** 哨兵名(不含括号)→ 当前真实键位 label,如 { hotkey: '⌘2', record: 'Right ⌥' } */
  caps: Record<string, string>;
  /** 需要 accent 键帽的哨兵名(通常只给主听写键) */
  accentKeys?: string[];
}) {
  const parts = template.split(TOKEN_PATTERN);
  return (
    <>
      {parts.map((part, index): ReactNode => {
        const match = part.match(/^⟦([a-z]+)⟧$/);
        if (!match) {
          return part ? <span key={index}>{part}</span> : null;
        }
        const name = match[1];
        const label = caps[name];
        if (!label) return <span key={index}>{part}</span>;
        return (
          <KbdCap
            key={index}
            keys={[label]}
            size="sm"
            accent={accentKeys.includes(name)}
          />
        );
      })}
    </>
  );
}
