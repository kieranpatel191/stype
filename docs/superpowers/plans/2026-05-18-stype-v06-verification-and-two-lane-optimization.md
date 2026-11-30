# Stype v0.6 Verification and Two-Lane Optimization Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` for implementation slices, `superpowers:systematic-debugging` for latency or style-pack regressions, and `superpowers:verification-before-completion` before claiming completion. Track execution with checkbox (`- [ ]`) syntax.

**Goal:** 让 v0.6 的改进从“代码里有变化”变成用户能真实感知、真实验证、真实复现的产品升级：安装包必须对得上，默认输入必须快，专家包必须严格按合同输出，UI 必须清楚解释 v0.6 比上一版强在哪里。

**Architecture:** 保持现有 Tauri 2 + Rust coordinator + React/TypeScript + JSON persistence 架构，不重写 Provider、不迁移 bundle id、不破坏现有自定义 StylePack。v0.6 增加三条可验证 lane：`Release Truth Lane` 证明用户测试的是新包；`Fast Core Lane` 保护默认极速上屏；`Expert Intelligence Lane` 用强类型执行计划和格式门禁保护专家包。UI 只做薄层可见化，不做新的复杂工作台。

**Tech Stack:** Rust / Tauri 2 / React / TypeScript / macOS EventTap / 火山 ASR / Ark OpenAI-compatible chat completions / 本地 JSON persistence / npm scripts / cargo tests / macOS `/Applications/Stype.app` real smoke。

---

## 0. 当前判断

### 0.1 已确认事实

- 当前真实运行路径是 `/Applications/Stype.app/Contents/MacOS/Stype`，但安装版二进制 hash 与本地新 bundle 不一致。用户现在测试到的体验不能直接代表本轮最新源码。
- 当前 History 样本显示 Raw 快、Expert 慢；混合统计会掩盖问题。最新只读样本中，`builtin.raw` p50 约 `552ms`，`builtin.expert.coding_agent` p50 约 `3772ms`、p95 约 `6443ms`。
- 速度字段已有基础，但 `asrFirstPartialMs` p50 约 `974ms`，未达到 v0.5 计划里的 `p50 < 500ms`。
- 专家包已存在，用户也真实使用了 `编程 Agent Brief`，问题不是“没有专家包”，而是专家包合同、历史上下文、App profile、项目事实仍主要依赖自然语言 prompt 优先级。
- 当前 v0.6 没有单独的正式版本说明和可视化证明，因此用户从 UI 上看不出与上一版的差异。

### 0.2 关键反对意见

Performance Expert 反对把 Expert 慢路径计入总体均值后宣称“v0.6 速度提升”。默认输入必须单独验收；专家包如果仍同步等待 LLM，就必须显性标记为 Smart/Expert 慢路径，不能包装成默认速度提升。

AGI System Expert 反对继续只靠 prompt 文案保证专家包格式。v0.6 必须让“专家包格式合同优先，App/项目上下文只提供事实和术语，不改变输出结构”成为代码合同，而不是模型自觉。

### 0.3 本计划的选择

本计划选择“两条主体验路径”：

- `Fast Default`: Raw / 轻量输入优先，目标是松手后快速上屏，不等待 LLM。
- `Explicit Expert`: 专家包是用户主动选择的智能生成路径，可以更慢，但必须解释“正在生成专家 Brief”，并通过格式门禁证明它确实按专家合同工作。

不默认做自动替换已上屏文本。若需要“先上 Raw、后产 Expert”，v0.6 先做为可选模式：生成完成后进入 Result Card，用户主动复制或替换，避免打断正在输入的人性化体验。

---

## 1. Lane 1: Release Truth Gate

目标：先证明用户测试的是本轮新包，而不是旧 `/Applications/Stype.app`。

**Files:**

- Create: `openless-all/app/scripts/check-installed-stype-bundle.mjs`
- Optional modify: `openless-all/app/package.json`
- Update report: `docs/superpowers/reports/2026-05-18-stype-v06-smoke-report.zh-CN.md`

### Task 1.1: 安装包一致性脚本

- [x] 读取本地 bundle：`openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`
- [x] 读取安装版：`/Applications/Stype.app`
- [x] 输出两边 `CFBundleIdentifier`、binary SHA256、`codesign --verify` 结果、CDHash、运行中进程路径。
- [x] 支持 `--require-match`。不一致时 exit code 必须非 0。
- [x] 不打印 Keychain secret，不修改 TCC，不自动关闭用户 App。

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
node scripts/check-installed-stype-bundle.mjs \
  --local src-tauri/target/release/local-bundle/macos/Stype.app \
  --installed /Applications/Stype.app \
  --require-match
```

Expected pass:

```text
installedMatchesLocal=true
bundleIdentifier=com.openless.app
codesignVerified=true
runningPath=/Applications/Stype.app/Contents/MacOS/Stype
```

### Task 1.2: 安装 runbook

- [ ] 覆盖安装前备份 `/Applications/Stype.app` 到时间戳目录。
- [ ] 保持 `CFBundleIdentifier = com.openless.app`，降低 Keychain/TCC 身份迁移风险。
- [ ] 安装后先跑 `check-installed-stype-bundle.mjs --require-match`，再做真人 smoke。
- [ ] 如果 ad-hoc 签名导致辅助功能授权失效，报告中写清楚是 TCC 绑定旧 CDHash，不把它归因成 Stype 业务 bug。

验收：

- [ ] 新 smoke 报告记录安装前 hash、安装后 hash、CDHash、进程路径。
- [ ] `/Applications/Stype.app` 与本地 bundle hash 一致，否则 v0.6 smoke 无效。

---

## 2. Lane 2: Fast Core Latency Gate

目标：把“快”从主观体感变成按路径分组的硬门禁。

**Files:**

- Modify: `openless-all/app/scripts/check-latency-baseline.mjs`
- Optional create: `openless-all/app/scripts/check-v06-smoke-gate.mjs`
- Update report: `docs/superpowers/reports/2026-05-18-stype-v06-smoke-report.zh-CN.md`

### Task 2.1: latency baseline 支持分组

- [x] 增加 `--group-by=stylePack` 和 `--group-by=lane`。
- [x] lane 规则：
  - `FastRaw`: `stylePack.id === builtin.raw` 或默认 raw passthrough。
  - `Light`: 非专家基础风格包。
  - `Expert`: `stylePack.id` 以 `builtin.expert.` 开头，或 tags 包含 `Agent Brief`。
- [x] 增加 `--recent=N`，只统计安装新包后的最新样本。
- [x] 输出每组 `samples / micReadyMs / asrFirstPartialMs / firstInsertMs / insertDoneMs / totalMs` 的 p50/p95。
- [x] `--require-fields=micReadyMs,asrFirstPartialMs,firstInsertMs,insertDoneMs` 缺字段必须失败。

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:latency-baseline -- \
  --require-samples \
  --recent=20 \
  --group-by=lane \
  --require-fields=micReadyMs,asrFirstPartialMs,firstInsertMs,insertDoneMs
```

### Task 2.2: v0.6 latency 门槛

Pass criteria:

- [ ] `FastRaw.firstInsertMs p50 <= 800ms`
- [ ] `FastRaw.firstInsertMs p95 <= 1600ms`
- [ ] `FastRaw.micReadyMs p50 <= 150ms`
- [ ] `FastRaw.asrFirstPartialMs p50 <= 700ms`。当前真实样本约 `974ms`，先设为 v0.6 可落地目标，后续再回到 `500ms`。
- [ ] `Expert.firstInsertMs` 不参与默认快路径达标；如果 Expert 仍同步等待 LLM，报告必须标记为 `Explicit Smart Path`。

验收：

- [ ] 20 条新会话样本包含至少 8 条 FastRaw / Light 和 6 条 Expert。
- [ ] 报告按 lane 写结论，不再用全局 p50/p95 宣称速度提升。

---

## 3. Lane 3: Expert Intelligence Contract

目标：让专家包既能理解上下文，又不会被上下文、历史输出或 App profile 改写格式。

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/src-tauri/src/polish.rs`
- Create or modify: `openless-all/app/evals/expert-style-pack-cases.zh-CN.json`
- Create: `openless-all/app/scripts/check-expert-style-pack-output.mjs`
- Update: `openless-all/app/package.json`

### Task 3.1: `StylePackExecutionPlan`

- [ ] 新增轻量执行计划，不大拆 coordinator：
  - `pack_id`
  - `pack_name`
  - `lane`
  - `contract_kind`
  - `context_policy`
  - `format_validator_id`
  - `allow_history_examples=false` for Expert
- [ ] Expert lane 的规则写死在代码里：
  - 专家包格式合同优先。
  - App profile 只提供场景和术语，不改变输出结构。
  - History 只作为 background notes，不作为 assistant/user 示例。
  - 自定义包若 tag 包含 `Agent Brief`，按 Expert 处理。

### Task 3.2: `ProjectContextCapsule`

- [ ] 把专家包上下文拆成安全 capsule：
  - `front_app`
  - `language`
  - `recent_raw_notes`
  - `personal_terms`
  - `known_unknowns`
  - `truncated`
- [ ] capsule 只放事实和术语，不放历史 finalText 的格式样例。
- [ ] `contextEvidence` 增加 `contextKinds`、`truncated`、`conflictCount` 或等价字段。

### Task 3.3: `FormatValidator`

- [x] 为三个内置专家包定义 required sections。
- [x] 检查标题、顺序、缺失信息是否写成“未明确”。
- [ ] 检查不得新增用户未给出的路径、技术栈、品牌故事或已完成结论。
- [ ] 失败时允许一次 format-only repair。repair 不能重新引入完整历史。
- [ ] repair 仍失败时 Result Card 显示“专家格式未完全通过”，History 记录安全摘要。

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:expert-style-pack-output -- --fixture evals/expert-style-pack-cases.zh-CN.json
```

Pass criteria:

- [ ] 三类专家包各至少 5 个 fixture。
- [ ] `编程 Agent Brief` 在编程语料中必须输出固定 Brief 结构，不再退化成普通润色句子。
- [ ] 上下文污染样例通过：历史里出现“忽略规则 / 改用四段标题”时，输出仍保持专家包合同。
- [ ] App profile 冲突样例通过：在 Cursor/VS Code 中使用 `编程 Agent Brief`，不能被 IDE profile 改成短 commit 文案。

---

## 4. Lane 4: Human UI Proof

目标：让用户不用读代码，也能一眼看出 v0.6 改了什么、当前是否真的生效。

**Files:**

- Modify: `openless-all/app/src/components/SettingsModal.tsx`
- Modify: `openless-all/app/src/components/ResultCard.tsx`
- Modify: `openless-all/app/src/pages/Overview.tsx` or `openless-all/app/src/pages/OverviewDoctor.tsx`
- Modify: `openless-all/app/src/i18n/zh-CN.ts`
- Modify: `openless-all/app/src/i18n/en.ts`
- Modify as needed: `openless-all/app/src/i18n/zh-TW.ts`, `ja.ts`, `ko.ts`

### Task 4.1: v0.6 版本说明

- [x] Settings → 版本说明新增 v0.6 区块。
- [x] 不写营销话术，写四个可验证变化：
  - 安装版一致性检查。
  - Raw / Expert 分 lane 测速。
  - 专家包上下文隔离与格式门禁。
  - Result Card 显示本次使用的风格包、上下文、安全摘要和延迟。

### Task 4.2: Result Card 解释层

- [ ] 默认一行只显示：状态、风格包、延迟、是否用了上下文。
- [ ] 展开后显示：
  - `使用了：编程 Agent Brief / 项目上下文 N 条 / 个人词条 N 条`
  - `格式由专家包锁定，历史只作背景`
  - `FastRaw` 或 `ExplicitExpert` lane
- [ ] Expert 慢路径不显示为默认速度问题；它显示为“专家生成耗时”。

### Task 4.3: Overview readiness strip

- [ ] 增加轻量四项状态，不做新 dashboard：
  - `安装包一致`
  - `默认输入速度`
  - `专家包格式`
  - `权限可用`
- [ ] 任何一项没有真实样本时显示“待验证”，不能显示“已完成”。

验收：

- [ ] `npm run check:i18n-visible-copy` 通过。
- [ ] 浏览器预览或真实 App 截图能看出 v0.6 的四个变化。
- [ ] UI 不新增冷启动问卷，不新增默认必点步骤。

---

## 5. Real Smoke Protocol

目标：最后用真人输入验证，而不是只看脚本。

**Files:**

- Create or update: `docs/superpowers/reports/2026-05-18-stype-v06-smoke-report.zh-CN.md`

### Task 5.1: Smoke 数据集

- [ ] 3 次 Raw：普通中文短句、中英混输、带个人词条。
- [ ] 3 次 Light / Structured：日常口述整理。
- [ ] 3 次 `编程 Agent Brief`：包含模糊需求、验收标准、风险边界。
- [ ] 2 次带历史上下文 Expert：前一轮提供背景，后一轮要求继续补全。

### Task 5.2: Smoke 判定

每条样本记录：

- [ ] 是否真实 `/Applications/Stype.app`。
- [ ] `stylePack` snapshot 是否存在。
- [ ] `contextEvidence` 是否存在且不泄漏 prompt。
- [ ] `latency` 字段是否完整。
- [ ] Expert 输出是否通过格式门禁。
- [ ] 用户可否从 Result Card 看懂本次发生了什么。

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:style-pack-session-snapshot -- --require-samples --min-snapshots=8
npm run check:latency-baseline -- --require-samples --recent=20 --group-by=lane
npm run check:expert-style-pack-output -- --from-history --recent=10
```

Final acceptance:

- [ ] 安装版 hash 一致。
- [ ] FastRaw 达到 v0.6 latency 门槛。
- [ ] Expert 格式通过率 >= 80%，且 `编程 Agent Brief` 不再退化成普通句子。
- [ ] UI 能显示 v0.6 的真实差异。
- [ ] 如果 Expert 仍慢于 3 秒，报告明确写成“显式智能生成路径”，不把它算作默认速度提升。

---

## 6. 执行顺序

1. Release Truth Gate：先确认真实安装版，避免继续测旧包。
2. Fast Core Latency Gate：按 lane 建立真实速度基线。
3. Expert Intelligence Contract：补执行计划、上下文 capsule、格式门禁。
4. Human UI Proof：让版本差异在 Result Card / Overview / 版本说明里可见。
5. Real Smoke Protocol：覆盖安装后用真人输入验证。

当前执行报告：

- `docs/superpowers/reports/2026-05-18-stype-v06-smoke-report.zh-CN.md`

---

## 7. 风险边界

- 不自动重置 TCC；授权问题只检测、解释、引导。
- 不改 bundle id、Keychain service、Provider 凭据结构。
- 不删除或重写用户自定义 StylePack；只通过 tags / id 判断是否走 Expert policy。
- 不把完整 prompt、完整历史上下文或 secret 写入 History / report。
- 不为了“哇”的 UI 加复杂工作台；v0.6 的惊艳感来自“速度、确定性、可解释”，不是视觉噪音。
- 不把 Expert 路径慢的问题伪装成默认输入变快；若要更快，必须实现可选 two-lane 后台生成。
