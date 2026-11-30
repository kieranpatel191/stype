# Stype UI Phase 2：History → Vocab 纠错确认流

**日期:** 2026-05-16  
**范围:** History 学习候选进入 Vocab 后的确认体验  
**状态:** 已完成代码落地，已通过自动验证

## 目标

让“我的常用说法”不再像配置表单，而像一次可确认的纠错：用户看到“它刚刚把什么听错了”，确认后保存，Stype 下一次优先修正。

## 本轮完成

- Vocab 在收到 History 预填草稿时，顶部显示“确认这次听错”面板。
- 面板展示三件事：正确写法、它常被听成、适用范围。
- 面板提供三个轻量动作：只在当前应用生效、明确全局、提高优先级。
- 一键保存复用现有 `addVocab` 字段：`phrase`、`wrongTranscripts`、`appMatchers`、`priority`。
- 下方原表单保留，用户仍可继续编辑读法、误听、应用范围和优先级。

## 边界

- 不改 Rust 后端和持久化结构。
- 不自动静默学习，仍由用户确认后保存。
- 不改变冲突检测规则；已有冲突提示继续负责防止互相覆盖。

## 验证

- `npm run check:i18n-visible-copy` 通过。
- `npm run check:vocab-prefill` 通过。
- `npm run check:accuracy-eval` 通过。
- `npm run build` 通过，主 chunk `488.64 kB`。
- `git diff --check` 通过。
