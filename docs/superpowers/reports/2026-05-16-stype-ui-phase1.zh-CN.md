# Stype UI Phase 1 工程推进记录

**日期:** 2026-05-16  
**范围:** 可见品牌、Overview 首屏状态层级  
**状态:** 已完成代码落地，待继续做真人视觉走查

## 目标

让小白用户打开 Stype 后第一眼先知道“现在能不能开始说话”，再去看 Provider、指标和诊断细节。

## 本轮完成

- 外壳窗口标题、侧栏品牌和基础 `app.name` 已统一为 `Stype`。
- 设置 About 标题已从 `OpenLess` 改为 `Stype`。
- Overview 首屏顺序改为：首次测试状态 → Stype Doctor → Provider → 指标。
- 首次测试状态卡改为主状态面板：更大的状态图标、标题、快捷键 keycap 和更明显的行动按钮。

## 边界

- 不迁移 bundle id / Keychain service，避免破坏本机权限与已保存凭据。
- 不做大规模视觉换肤，不引入新主题系统。
- 不改变 Provider、ASR、LLM、个人词条和插入链路逻辑。

## 下一步建议

1. UI Phase 2：Vocab “我的常用说法”学习流做成更像纠错确认，而不是表单。
2. UI Phase 3：Settings Provider 配置页增加“已验证可调用 / 候选模型 / 不可调用”的明确分层。
3. 视觉走查：用真实打包 app 截图检查 Overview 首屏是否在小窗口中仍然不拥挤。

## 验证

- `npm run check:i18n-visible-copy` 通过。
- `npm run build` 通过，主 chunk `486.48 kB`。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过，`12 cases / 11 corrections`。
- `git diff --check` 通过。
- Vite 预览 `http://127.0.0.1:5174/` 已截图验证：`stype-ui-phase1-overview-zh-CN.png` 中 `首次测试` 出现在 `ASR/LLM Provider` 之前。
