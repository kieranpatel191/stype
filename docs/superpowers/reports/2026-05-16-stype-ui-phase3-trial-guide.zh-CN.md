# Stype UI Phase 3：真实输入测试向导

**日期:** 2026-05-16  
**范围:** Overview 首屏真实试用路径  
**状态:** 已完成代码落地，已通过自动验证和浏览器预览截图

## 目标

让小白用户不用看日志、不用理解 ASR/LLM，也能照着 Overview 完成一次真实输入验证。

## 本轮完成

- 在首测状态卡下方新增“真实输入测试”向导。
- 向导分为三步：准备好、录一句、看结果。
- 三步状态复用现有 `firstTestKind`，自动显示已完成、进行中、需处理、待开始或可继续。
- 阻塞时复用已有行动按钮：权限设置、模型设置、查看历史或刷新状态。
- 新增五套 i18n 文案，无硬编码中文 UI。

## 边界

- 不自动打开 TextEdit，不主动触发热键，不执行外部可见操作。
- 不改 ASR/LLM/插入链路，只消费现有状态。
- 不把浏览器 mock 预览当成真人麦克风 smoke。

## 验证

- `npm run check:i18n-visible-copy` 通过。
- `npm run build` 通过，主 chunk `494.06 kB`。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过，`12 cases / 11 corrections`。
- `git diff --check` 通过。
- Vite 预览截图：`stype-ui-phase8-trial-guide-zh-CN.png`。

## 风险提示

主 chunk 已接近 500 kB warning 线。后续若继续增加 Overview 首屏逻辑，建议优先拆分 Doctor 或低频诊断 UI，而不是继续堆到主入口。
