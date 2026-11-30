// Waveform — 静态声纹签名(Soft Current 声纹母题的组件化落地)。
// L 稿语言:细圆头竖条,少数 hot 条用 accent(soft-current=琥珀/classic=电光蓝),
// 其余 dim 条用 var(--ol-ink-5)。纯装饰性节奏图形:条高来自内置伪随机常量序列
// (循环取值,不用 Math.random),每次渲染一致;不记录、不表达任何真实音频数据。
// 用法:<Waveform bars={12} height={14} />

import type { CSSProperties } from 'react';

// 固定伪随机振幅序列(0-1),手调成"一句话"的节奏包络。
const AMP_SEQ = [
  0.42, 0.78, 0.55, 0.9, 0.62, 0.35, 0.5, 0.82, 0.68, 0.3, 0.58, 0.44,
  0.72, 0.95, 0.6, 0.38, 0.52, 0.8, 0.46, 0.66, 0.34, 0.74, 0.5, 0.4,
];

// 固定伪随机 hot 判定序列(0-1):值 < heat 的条点亮为 accent。
const HOT_SEQ = [
  0.61, 0.07, 0.83, 0.29, 0.95, 0.47, 0.13, 0.71, 0.55, 0.89, 0.03, 0.37,
  0.67, 0.21, 0.79, 0.11, 0.93, 0.43, 0.59, 0.25, 0.87, 0.15, 0.51, 0.33,
];

const BAR_WIDTH = 2;
const GAP = 2;

interface WaveformProps {
  bars?: number;
  height?: number;
  /** 0-1,hot 条比例,默认 0.18 */
  heat?: number;
  style?: CSSProperties;
}

export function Waveform({ bars = 12, height = 14, heat = 0.18, style }: WaveformProps) {
  const step = BAR_WIDTH + GAP;
  const width = bars * step - GAP;
  const cy = height / 2;
  return (
    <svg
      width={width}
      height={height}
      viewBox={`0 0 ${width} ${height}`}
      aria-hidden="true"
      style={{ display: 'block', flexShrink: 0, ...style }}
    >
      {Array.from({ length: bars }, (_, i) => {
        const amp = AMP_SEQ[i % AMP_SEQ.length];
        const hot = HOT_SEQ[i % HOT_SEQ.length] < heat;
        // 圆头线帽两端各外扩 BAR_WIDTH/2,内段长度扣掉线帽,总视觉高度 ≈ amp * height。
        const half = Math.max(0.5, (amp * height - BAR_WIDTH) / 2);
        const x = i * step + BAR_WIDTH / 2;
        return (
          <line
            key={i}
            x1={x}
            y1={cy - half}
            x2={x}
            y2={cy + half}
            stroke={hot ? 'var(--ol-blue)' : 'var(--ol-ink-5)'}
            strokeWidth={BAR_WIDTH}
            strokeLinecap="round"
          />
        );
      })}
    </svg>
  );
}
