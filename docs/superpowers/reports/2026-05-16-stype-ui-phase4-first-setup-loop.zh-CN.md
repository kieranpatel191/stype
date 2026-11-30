# Stype UI Phase 4 首次配置闭环

**日期:** 2026-05-16  
**范围:** Settings → Provider Doctor 首次配置路径、Overview 返回事件、多语言文案与浏览器视觉验证。

## 目标

让第一次配置 Provider 的用户按一个清楚的顺序完成验证：先确认语音识别，再确认系统权限，最后回到 Overview 做一次真实输入测试。

## 已完成

- 在 Provider Doctor 下新增三步路径卡：`语音识别 → 系统权限 → 真实输入`。
- 权限未就绪时跳到 `permissions`；热键未就绪时跳到 `shortcuts`。
- 当 ASR、权限和热键都就绪时，主按钮为“回概览测试”，点击后关闭 Settings 并回到 Overview。
- LLM 主动验证保留在 Provider Doctor 顶部，不作为第一次真实输入的前置条件。
- 新增五套 i18n 文案，Settings 可见文案门禁继续覆盖。

## 验证

- `npm run build` 通过；主 chunk `495.38 kB`，仍低于 `500 kB` warning 线。
- `npm run check:i18n-visible-copy` 通过：`i18n visible-copy guard ok: 4 files`。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过：`12 cases, 11 corrections`。
- 浏览器预览验证：Provider 页面能看到首次配置路径，点击“回概览测试”后 Settings 关闭并回到 Overview。

## 视觉证据

![Stype UI Phase 4 首次配置闭环](~/Documents/New project/openless/docs/superpowers/reports/stype-ui-phase4-first-setup-loop-zh-CN.png)

## 边界

- 本阶段只做前端配置引导和跳转闭环，不新增后端命令。
- 本阶段未做真人麦克风 smoke；真实听写闭环仍按 v0.4 smoke 流程另跑。
