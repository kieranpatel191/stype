# Stype Settings 可见文案门禁报告

**日期:** 2026-05-16  
**阶段:** Phase 11  
**目标:** Provider 设置体验完成五语言化后，把 `Settings.tsx` 纳入可见文案自动门禁。

## 变更

- `openless-all/app/scripts/check-i18n-visible-copy.mjs` 新增扫描目标：`src/pages/Settings.tsx`。
- 保留现有 Overview / Vocab / History 扫描。
- 对 Settings 中两个内部错误分类 token 做窄豁免：`凭据被拒`、`超时`。
- 豁免条件限定为 `message.includes(...)` 参数，避免把普通 UI 文案误放行。

## 验证

- `npm run check:i18n-visible-copy` 通过。
- 输出为：`i18n visible-copy guard ok: 4 files`。
- `npm run build` 通过，主 chunk 仍为 `491.93 kB`。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过。
- `git diff --check` 通过。

## 边界

- 本轮不改 UI，不改 Provider 行为。
- 本轮只提升自动门禁覆盖面，防止后续 Settings Provider 文案回退到硬编码中文。
