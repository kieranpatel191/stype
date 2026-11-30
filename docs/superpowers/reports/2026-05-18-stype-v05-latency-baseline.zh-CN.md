# Stype v0.5 延迟基线报告

**日期:** 2026-05-18  
**阶段:** AGI Input Layer v0.5 / Phase 0  
**数据源:** `~/Library/Application Support/OpenLess/history.json`  
**脚本:** `openless-all/app/scripts/check-latency-baseline.mjs`  
**隐私边界:** 脚本只读取 History 的 `latency` 数值字段，不输出 `rawTranscript`、`finalText` 或 prompt。

## 1. 运行命令

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:latency-baseline
```

## 2. 当前样本

| 项目 | 值 |
|---|---:|
| History sessions | 55 |
| 可用 `asrFinalMs` 样本 | 55 |
| 可用 `insertDoneMs` 样本 | 53 |
| 可用 `totalMs` 样本 | 55 |

## 3. 当前延迟基线

| 指标 | samples | missing | p50 | p95 | min | max | v0.5 判断 |
|---|---:|---:|---:|---:|---:|---:|---|
| `micReadyMs` | 0 | 55 | - | - | - | - | 当前缺埋点，Phase 3 补 |
| `asrFirstPartialMs` | 0 | 55 | - | - | - | - | 当前缺埋点，不伪造数据 |
| `asrReadyMs` | 0 | 55 | - | - | - | - | 当前缺埋点 |
| `asrFinalMs` | 55 | 0 | 639ms | 1154ms | 104ms | 1319ms | ASR 主体速度可用 |
| `correctionMs` | 53 | 2 | 0ms | 0ms | 0ms | 1ms | 确定性修正成本可忽略 |
| `llmDoneMs` | 53 | 2 | 748ms | 5371ms | 148ms | 8422ms | LLM 尾延迟明显，不能阻塞首版上屏 |
| `firstInsertMs` | 0 | 55 | - | - | - | - | 当前缺埋点，Phase 3 补 |
| `insertDoneMs` | 53 | 2 | 880ms | 5560ms | 347ms | 8613ms | 需要 Two-Lane / Result Card 保护体感速度 |
| `totalMs` | 55 | 0 | 870ms | 5560ms | 104ms | 8614ms | p95 受 LLM/插入尾延迟影响 |

## 4. 结论

- v0.5 不能把更多智能能力串到首版上屏前，否则 `insertDoneMs p95` 会继续变差。
- `correctionMs` 几乎为 0，说明个人词条这类确定性修正可以保留在默认链路。
- `llmDoneMs` p95 已经达到 5371ms，风格包和 Agent Brief 应继续被设计成后台增强或用户主动触发。
- 当前缺少 `micReadyMs`、`asrFirstPartialMs`、`firstInsertMs`，所以 Phase 3 的首要任务是补埋点，不先承诺常驻音频或 Provider race。

## 5. v0.5 门禁

- 默认输入路径以 `firstInsertMs` / `insertDoneMs` 为主门禁。
- `totalMs` 可以变长，但只能来自后台增强，不得阻塞用户继续输入。
- Result Card 事件 payload 必须保持短小，不能把 raw/final 全文和 prompt 塞进实时事件。
