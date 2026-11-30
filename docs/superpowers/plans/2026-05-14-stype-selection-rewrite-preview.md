# Stype 选择文本语音改写 Preview 实施计划

**Goal:** 在现有“划词追问”链路上增加最小可验证的改写预览能力：用户选中文本后说“帮我润色/改写/变短/更正式”，LLM 应返回可替换选区的预览正文，而不是泛泛解释。

**Architecture:** 复用现有 QA 浮窗、选区捕获、ASR 和 LLM 流式回答链路。只在后端拼接第一轮 user prompt 时增加确定性意图判断，不新增窗口、不自动写回目标应用、不引入新 Provider 调用。

**Files:**

- `openless-all/app/src-tauri/src/coordinator.rs`

## 成功标准

- 第一轮、有选区、语音问题包含明确改写意图时，prompt 使用“语音改写指令”和“输出要求”结构。
- 改写预览要求 LLM 只输出可替换正文，不解释过程、不自动写入目标应用。
- 普通划词提问仍保持原有 `# 选区原文` + `# 我的问题` 结构。
- 没有选区或多轮追问时，不误判成改写预览。
- 增加纯函数测试，不依赖 ASR/LLM/窗口。

## 验证

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite
npm run build
git diff --check
```

## 执行记录

2026-05-14 已完成最小工程切片：

- 已新增 `compose_qa_user_content`，把 QA 第一轮 user prompt 组装从 inline 逻辑抽成可测试函数。
- 已新增 `qa_question_requests_rewrite`，用确定性关键词识别“改写/润色/变短/更正式”等明确改写意图。
- 有选区且首轮为改写意图时，prompt 改为 `# 选区原文`、`# 语音改写指令`、`# 输出要求`，并要求只输出可替换正文、不解释、不自动写入目标应用。
- 普通解释类问题、无选区问题、多轮追问继续沿用原 QA 对话语义。
- 已完成验证：`cargo test ... qa_rewrite`、`cargo test ... personal_terms`、`cargo test ... app_profile_context`、`cargo fmt --check`、`npm run build`、`git diff --check`。
