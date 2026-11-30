# Stype Provider 可用模型验证体验报告

**日期:** 2026-05-16  
**阶段:** Phase 10  
**目标:** Settings 中仍只展示已验证可用模型，同时让普通用户看懂刷新过程，不把候选模型重新暴露出来。

## 变更

- `ProviderTools` 新增验证进度状态：当前检查进度、总数、已通过数、未通过数。
- “刷新可用模型”运行时显示进度条和人话说明：未通过模型会自动隐藏，不进入下拉列表。
- 验证完成后显示结果摘要：已验证可用模型数，以及被隐藏的未通过模型数。
- 新增 `zh-CN / zh-TW / en / ja / ko` 五套文案。

## 验证

- `npm run build` 通过。
- `npm run check:i18n-visible-copy` 通过。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过。
- `git diff --check` 通过。
- 主 chunk 为 `491.93 kB`，仍低于 500 kB warning 线。
- `SettingsModal` chunk 为 `101.35 kB`，本轮增长集中在 Provider 设置面板。
- Chrome headless 预览截图已保存：
  - `docs/superpowers/reports/stype-provider-progress-settings-zh-CN.png`
  - `docs/superpowers/reports/stype-provider-progress-settings-after-refresh-zh-CN.png`

## 边界

- 没有新增后端命令。
- 没有改变“只显示验证通过模型”的产品规则。
- 没有展示候选模型名称；用户只看到进度、通过数量和最终可选模型。
