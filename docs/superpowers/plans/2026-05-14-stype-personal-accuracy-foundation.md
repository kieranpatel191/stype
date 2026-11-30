# Stype 个人准确性基座实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 OpenLess 基座上完成 Stype 第一阶段可落地能力：真实延迟记录、个人准确词条、one-shot 修正接入和低打扰用户反馈。

**Architecture:** 保持现有 OpenLess coordinator 和 persistence 设计。增量扩展 session、dictionary、history 和 Vocab 界面，不新增数据库或大型设置系统。新的本地确定性层位于 raw ASR transcript 与现有 correction/polish 步骤之间。

**Tech Stack:** Rust / Tauri 2 / React / TypeScript / 现有 JSON persistence / 现有 OpenLess 测试栈。

---

## 0. 当前边界

本计划只覆盖 Stype v0.1 foundation。它不执行工程级全量改名，不修改 bundle id，不迁移钥匙串服务名，不重写 Provider 抽象。

## 0.1 执行记录

2026-05-14 已完成第一轮工程落地：

- 已新增 `DictationLatency`、`TermPriority` 和个人准确词条字段。
- 已新增 `PersonalTermResolver`，支持常见误识别、可能说法、应用范围和高优先级。
- 已在 one-shot dictation 路径中接入个人词条修正；streaming insert 仍保持显性限制，不承诺同等后处理能力。
- 已在 History 记录 `personalTermCorrectionCount`、前台应用和真实延迟字段。
- 已把 Vocab 的普通词库区域升级成“我的常用说法”最小表单。
- 已修正 Overview 的延迟语义，不再把录音时长当作真实延迟。
- 已完成验证：`npm run build`、`cargo fmt --check`、`cargo test ... personal_terms`、`cargo test ... defaults`、`cargo test ... correction`、`git diff --check`。
- 本机 Rust 需要临时设置 `DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib`，原因是 `/opt/homebrew/opt/openssl@3` 与 `/opt/homebrew/opt/zstd` 当前指向的版本目录对当前用户不可读。

2026-05-14 已继续完成学习闭环增强：

- 已把 History 中的学习建议从只读提示升级为“预填常用说法”入口。
- 点击后会切到 Vocab，并预填正确写法、常被听成、适用应用和普通优先级。
- Vocab 只预填草稿，不自动保存；用户仍需确认后点击“添加”，符合“不黑箱学习”原则。
- 已完成验证：`npm run build`、`git diff --check`。

2026-05-14 已继续完成词级候选增强：

- 已新增 History 学习草稿 helper：优先从 raw/final 中提取单段变化，例如 `代码克斯` -> `Codex`。
- 已补英文 token 边界处理，避免 `code x` -> `Codex` 被错误裁成 `code` -> `Code`。
- 已过滤纯边界标点变化，避免把 `hello world` -> `hello, world` 当成词条候选。
- 已完成验证：临时 `tsc + node` helper 验证、`npm run build`、`git diff --check`。

2026-05-14 已继续完成个人修正明细增强：

- 已把个人词条修正从 count-only 升级为结构化明细：`from`、`to`、`phrase`。
- one-shot dictation 写入 history 时会保留本次命中的具体修正词对；旧历史缺字段时默认空数组。
- History 详情页会展示前 4 个修正词对，并保留 “另 N 处” 的低干扰摘要。
- 已完成验证：`cargo fmt --check`、`cargo test ... personal_terms`、`cargo test ... dictation_session`、`npm run build`。

2026-05-14 已继续完成历史语义校准：

- `rawTranscript` 保留进入个人词条和纠错规则前的 ASR 原文，避免 History 的“原始识别”被后处理结果覆盖。
- 后续 polish/insert 仍使用修正后的处理文本，不影响实际上屏质量。
- History 已避免在本次已有个人词条命中时继续提示“预填常用说法”，减少重复学习噪音。
- 已完成验证：`cargo fmt --check`、`cargo test ... personal_terms`、`cargo test ... dictation_session`、`npm run build`、`git diff --check`。

2026-05-14 已继续完成学习候选可重复校验：

- 已新增 `npm run check:vocab-prefill`，把此前临时 `tsc + node` 验证固化为仓库脚本。
- 检查覆盖中文单段候选、英文 token 边界、纯标点变化降级、无变化不学习、无 appName 时使用 bundle id。
- 已完成验证：`npm run check:vocab-prefill`。

2026-05-14 已完成 v0.1 工程验收收口：

- 已更新 PRD 第一阶段验收清单，区分已自动验证项和真实麦克风口述待验收项。
- 已新增 `docs/superpowers/reports/2026-05-14-stype-v0.1-acceptance.zh-CN.md`。
- 已补设置页 streaming insert 文案，明确它优先低延迟，不承诺与一次性输入完全相同的个人词条 / 后处理修正。
- 已完成最终回归：`cargo test ... personal_terms`、`correction`、`dictation_session`、`app_profile_context`、`qa_rewrite`、`npm run check:vocab-prefill`、`npm run build`、`git diff --check`。

执行前检查：

```bash
git -C "~/Documents/New project/openless" status --short
```

预期：

- 可以看到本计划和 PRD 文档改动。
- 如果有用户未提交改动，执行者必须只改本计划列出的文件。

## 1. 文件地图

预计会触碰：

- `openless-all/app/src-tauri/src/types.rs`
- `openless-all/app/src-tauri/src/persistence.rs`
- `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- `openless-all/app/src-tauri/src/correction.rs`
- `openless-all/app/src-tauri/src/commands.rs`
- `openless-all/app/src/lib/types.ts`
- `openless-all/app/src/lib/ipc.ts`
- `openless-all/app/src/pages/Vocab.tsx`
- `openless-all/app/src/pages/Overview.tsx`
- `openless-all/app/src/components/Capsule.tsx`

新增文件建议：

- `openless-all/app/src-tauri/src/personal_terms.rs`
- `openless-all/app/src-tauri/src/personal_terms_tests.rs` 或同文件 `#[cfg(test)]` tests

## 2. 成功标准

- 旧 `DictionaryEntry` JSON 没有新增字段时仍能反序列化。
- 新个人词条能保存 `pronunciation_aliases`、`wrong_transcripts`、`app_matchers`、`priority`。
- one-shot dictation 在插入前能把常见误识别替换为正确写法。
- History 记录真实延迟字段，不再用音频时长冒充平均延迟。
- UI 用“我的常用说法”解释功能，不暴露 ASR/LLM/hotword 术语给普通用户。
- streaming insert 如果没有经过同等修正链路，必须保持显性限制。

## 3. 任务清单

### 任务 1: 添加延迟数据结构

- [ ] 在 `types.rs` 增加 `DictationLatency`。

建议结构：

```rust
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationLatency {
    pub asr_ready_ms: Option<u64>,
    pub asr_final_ms: Option<u64>,
    pub correction_ms: Option<u64>,
    pub llm_first_token_ms: Option<u64>,
    pub llm_done_ms: Option<u64>,
    pub insert_done_ms: Option<u64>,
    pub total_ms: Option<u64>,
}
```

- [ ] 在 `DictationSession` 增加：

```rust
#[serde(default)]
pub latency: Option<DictationLatency>,
```

- [ ] 在 `src/lib/types.ts` 增加匹配类型：

```ts
export interface DictationLatency {
  asrReadyMs?: number | null;
  asrFinalMs?: number | null;
  correctionMs?: number | null;
  llmFirstTokenMs?: number | null;
  llmDoneMs?: number | null;
  insertDoneMs?: number | null;
  totalMs?: number | null;
}
```

- [ ] 在 `DictationSession` TS 类型加入 `latency?: DictationLatency | null`。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo test --manifest-path src-tauri/Cargo.toml dictation_session
npm run build
```

预期：

- Rust 测试通过。
- TypeScript 类型检查通过。

### 任务 2: 修正 Overview 延迟语义

- [ ] 阅读 `Overview.tsx` 当前 `durationMs` 聚合逻辑。
- [ ] 把 “avg latency” 改为真实 `session.latency.totalMs` 的平均值。
- [ ] 无 `latency.totalMs` 时显示“暂无真实延迟数据”或隐藏该指标。
- [ ] 保留音频时长指标时，命名为“平均录音时长”。

实现约束：

- 不把 `durationMs` 继续叫做 latency。
- 不新增复杂图表。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
```

预期：

- 类型检查通过。
- UI 文案不误导。

### 任务 3: 扩展个人准确词条模型

- [ ] 在 Rust `DictionaryEntry` 增加字段：

```rust
#[serde(default)]
pub pronunciation_aliases: Vec<String>,
#[serde(default)]
pub wrong_transcripts: Vec<String>,
#[serde(default)]
pub app_matchers: Vec<String>,
#[serde(default)]
pub priority: TermPriority,
```

- [ ] 增加 `TermPriority`：

```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TermPriority {
    Normal,
    High,
}

impl Default for TermPriority {
    fn default() -> Self {
        Self::Normal
    }
}
```

- [ ] TS `DictionaryEntry` 同步字段：

```ts
export type TermPriority = "normal" | "high";

export interface DictionaryEntry {
  phrase: string;
  pronunciationAliases?: string[];
  wrongTranscripts?: string[];
  appMatchers?: string[];
  priority?: TermPriority;
  enabled: boolean;
}
```

- [ ] 如果现有 TS 类型字段不同，必须保留现有字段并只做增量扩展。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo test --manifest-path src-tauri/Cargo.toml dictionary
npm run build
```

预期：

- 旧数据兼容测试通过。
- TypeScript 类型检查通过。

### 任务 4: 添加 PersonalTermResolver

- [ ] 新增 `src-tauri/src/personal_terms.rs`。
- [ ] 暴露一个纯函数，不依赖 Provider，不调用 LLM。

建议接口：

```rust
pub struct PersonalTermMatch {
    pub from: String,
    pub to: String,
    pub phrase: String,
}

pub struct PersonalTermResolution {
    pub text: String,
    pub matches: Vec<PersonalTermMatch>,
}

pub fn resolve_personal_terms(
    input: &str,
    entries: &[DictionaryEntry],
    app_name: Option<&str>,
    app_bundle_id: Option<&str>,
) -> PersonalTermResolution
```

行为：

- `enabled == false` 的词条不生效。
- `wrong_transcripts` 命中时替换成 `phrase`。
- `pronunciation_aliases` 可作为弱匹配来源，但第一阶段只做精确包含替换。
- `app_matchers` 为空时全局生效。
- `app_matchers` 非空时，仅在 app name 或 bundle id 包含 matcher 时生效。
- `priority == high` 的词条先处理。
- 长词优先于短词，避免短词抢先替换长词。

验证测试：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo test --manifest-path src-tauri/Cargo.toml personal_terms
```

必要用例：

- `代码克斯` -> `Codex`
- disabled entry 不替换。
- app 不匹配不替换。
- high priority 先替换。
- 旧空字段不 panic。

### 任务 5: 集成 one-shot dictation 路径

- [ ] 阅读 `coordinator/dictation.rs` 里 raw transcript、correction rules、polish、insert 的顺序。
- [ ] 在 raw ASR 之后、现有 correction rules 之前调用 `resolve_personal_terms`。
- [ ] 把 personal term correction 耗时写入 `latency.correction_ms` 或 correction 阶段的子计时。
- [ ] 把命中数量写入 `DictationSession`。

建议在 `DictationSession` 增加：

```rust
#[serde(default)]
pub personal_term_correction_count: usize,
```

TS 同步：

```ts
personalTermCorrectionCount?: number;
```

约束：

- 不为个人词条单独调用 LLM。
- streaming insert 路径如果没有经过该 resolver，必须保持注释和 UI 限制。
- 现有 correction rule 仍继续工作。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo test --manifest-path src-tauri/Cargo.toml personal_terms correction
npm run build
```

预期：

- 个人词条测试通过。
- 现有 correction 测试不回退。

### 任务 6: Vocab 页面改成“我的常用说法”最小体验

- [ ] 阅读 `Vocab.tsx` 当前表单和 command 调用。
- [ ] 在不重写整个页面的前提下，把主标题或局部文案调整为“我的常用说法”。
- [ ] 添加字段：
  - 正确写法。
  - 我可能会这样说。
  - 它常被听成。
  - 适用应用。
  - 优先级。
- [ ] 多值字段使用逗号或换行输入，保存时 trim 空值。
- [ ] 保留现有 correction rules 区域，不删除高级功能。

文案约束：

- 普通区域不出现 “ASR hotwords”。
- 高级规则区域可以保留 `{num}` 说明。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
```

预期：

- 类型检查通过。
- lint 通过，或现有 lint 问题明确列出且与本改动无关。

### 任务 7: History/Capsule 低打扰反馈

- [ ] 在 History 详情或已有 history row 中展示：

```text
按你的常用说法修正 1 处
```

- [ ] 如果 `personalTermCorrectionCount` 为 0，不展示该提示。
- [ ] Capsule 完成态可以显示同样短句，但不要新增弹窗。

约束：

- 不显示冗长解释。
- 不让反馈遮挡继续输入。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
```

预期：

- UI 类型通过。
- 无 correction count 时界面不出现空提示。

### 任务 8: History 学习建议先做只读原型

- [ ] 基于 raw/final 文本差异，在 History 详情中显示一条建议文案。
- [ ] 第一阶段可以先不自动生成复杂 diff，仅当 raw 和 final 都存在且不同，显示：

```text
这次你修改过识别结果。可以把常错的词加入“我的常用说法”。
```

- [ ] 增加跳转到 Vocab 的入口。
- [ ] 不自动写入词库。

验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
```

预期：

- 有 raw/final 差异时出现建议。
- 无差异时不出现。

### 任务 9: 文档和手动验收脚本

- [ ] 在 PRD 文档旁补充本计划引用，不需要新增英文 PRD。
- [ ] 在计划执行完成后记录手动验收：

```text
说“代码克斯 帮我写一个 tauri 的 prd”
期望最终文本包含 “Codex” 和 “Tauri”。
```

- [ ] 明确 streaming insert 限制。

验证：

```bash
rg -n "Stype|我的常用说法|streaming insert|latency" docs openless-all/app/src
```

预期：

- PRD、计划、UI 文案和限制说明可检索。

## 4. 执行顺序

推荐顺序：

1. 任务 1 + 任务 2：先修正速度信任和指标语义。
2. 任务 3 + 任务 4：建立个人准确词库模型和纯函数。
3. 任务 5：接入 one-shot dictation。
4. 任务 6 + 任务 7：做用户可见的最小体验。
5. 任务 8 + 任务 9：补学习建议和验收。

## 5. 检查点

每完成一个任务组，必须汇报：

- 改了哪些文件。
- 当前通过了哪些验证。
- 哪些能力仍未完成。
- 是否发现与现有架构冲突。

## 6. 最终验证

执行完成后运行：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo test --manifest-path src-tauri/Cargo.toml personal_terms correction
npm run check:vocab-prefill
npm run build
```

当前 `package.json` 没有 `typecheck` 或 `lint` script，且仓库存在 `package-lock.json` 而非 `pnpm-lock.yaml`；TypeScript 构建验证使用 `npm run build`，学习候选意图验证使用 `npm run check:vocab-prefill`。如后续补充 lint script，再把它加入最终验证。

## 7. 后续独立计划

以下内容不进入本计划，后续单独开 Superpowers plan：

- Stype 工程级 rename 和 bundle id 迁移。
- App Profile v0。
- Selection voice rewrite preview。
- 新手 onboarding 重构。
- 本地 ASR 模型管理体验。
