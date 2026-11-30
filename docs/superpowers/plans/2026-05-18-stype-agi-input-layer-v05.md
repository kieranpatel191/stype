# Stype AGI Input Layer v0.5 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 Stype 从“本地优先语音输入工具”推进到“低延迟、可解释、风格包优先的 AGI 输入层”，在不牺牲默认输入速度的前提下完成速度核心、结果卡片、风格包身份、自然语言复写和上下文授权体验。

**Architecture:** 保持现有 Tauri 2 + Rust coordinator + React/TypeScript + JSON persistence 架构；不重写 Provider、不重写风格包系统、不把旧 `PolishMode` 作为新交互主轴。新增能力分成 Fast Core、Smart Layer、Interaction Layer 三层，默认输入链路永远先完成，智能增强只能后台跟随或用户主动触发。

**Tech Stack:** Rust / Tauri 2 / React / TypeScript / macOS EventTap / 火山 ASR / Ark OpenAI-compatible chat completions / 本地 JSON persistence / npm scripts / cargo tests。

---

## 0. 执行前备份

已先完成一次不改工作树的全量 Git 备份。

备份目录：

```text
~/Documents/New project 2/git-backups/stype-openless-20260518-211346
```

备份内容：

- `all-refs.bundle`：当前仓库全部 Git refs 和提交历史。
- `working-tree-tracked.patch`：已跟踪文件的未提交改动，包含二进制 patch。
- `index-staged.patch`：暂存区改动；本次为 0 字节，说明当前没有 staged changes。
- `untracked-files.tgz`：未跟踪文件归档。
- `status-short-branch.txt`：备份时的分支和工作树状态。
- `SHA256SUMS.txt`：备份产物校验值。

恢复检查命令：

```bash
cd "~/Documents/New project 2/git-backups/stype-openless-20260518-211346"
git bundle verify all-refs.bundle
shasum -a 256 -c SHA256SUMS.txt
```

恢复到新目录的参考命令：

```bash
mkdir -p "~/Documents/New project 2/restore-test"
cd "~/Documents/New project 2/restore-test"
git clone "~/Documents/New project 2/git-backups/stype-openless-20260518-211346/all-refs.bundle" openless-restored
cd openless-restored
git apply "~/Documents/New project 2/git-backups/stype-openless-20260518-211346/working-tree-tracked.patch"
tar -xzf "~/Documents/New project 2/git-backups/stype-openless-20260518-211346/untracked-files.tgz"
```

执行边界：

- 后续实现前再次运行 `git status --short --branch`。
- 不使用 `git reset --hard`、`git checkout -- .`、`git clean`。
- 若需要提交，只 stage 本计划实际触碰的文件，不夹带当前已有未提交改动。

---

## 1. 产品与工程原则

### 1.1 必守原则

- **默认路径极速:** 热键、录音、识别、上屏不能因为 AGI 能力变慢。
- **智能后台跟随:** 风格包、个人词库、上下文、LLM 只能增强，不阻塞首版上屏。
- **风格包一等公民:** 新交互必须使用 `StylePack.id`，不能退回只认 `raw/light/structured/formal`。
- **可解释但不吵:** 默认只显示一行结果反馈；展开后才显示 raw/final、风格包、词库、延迟。
- **可撤回:** 用户必须能还原原文、用当前风格重写、用当时风格重写。
- **隐私显性:** 读取选中文本、当前 App、剪贴板、历史上下文时必须能在 UI 里解释。

### 1.2 非目标

- 不做账号、云同步、团队后台。
- 不做公开 Style Pack Marketplace。
- 不做新的大弹窗工作台。
- 不默认开启 Agent 模式。
- 不把全部历史自动喂给 LLM。
- 不把完整风格包 prompt 写进 History 或结果卡片。
- 不迁移 bundle id、Keychain service 或 TCC 身份。

### 1.3 成功指标

| 指标 | v0.5 目标 | 验证来源 |
|---|---:|---|
| `micReadyMs` | p50 < 150ms, p95 < 300ms | latency baseline script + History |
| `asrFirstPartialMs` | p50 < 500ms | ASR partial event |
| 松手到首版上屏 | p50 < 800ms, p95 < 1600ms | `insertDoneMs` |
| Smart Layer 完成 | 不阻塞首版上屏 | `llmDoneMs > insertDoneMs` 允许 |
| 普通输入新增点击 | 0 | 真实 smoke |
| 自定义风格包兼容 | 100% 保留 | style pack tests |
| Result Card 可解释 | 不展示完整 prompt | UI tests + visual check |

---

## 2. 当前代码事实

### 2.1 已有速度基础

- `DictationLatency` 已记录 `asrReadyMs`、`asrFinalMs`、`correctionMs`、`llmFirstTokenMs`、`llmDoneMs`、`insertDoneMs`、`totalMs`。
- `coordinator/dictation.rs` 已在 `end_session` 中分段记录 ASR、修正、LLM、插入和 total。
- `History` / `Overview` 已开始使用真实延迟，不能再把录音时长当处理延迟。

### 2.2 已有风格包基础

- 听写主链路已经从 `prefs.active_style_pack_id` 获取 active pack，并通过 `style_pack_runtime_prompt(&pack)` 生成运行时 prompt。
- `Style.tsx` 激活风格包时已调用 `setActiveStylePack(pack.id)`。
- 兼容命令仍存在 mode-centric 路径，后续新 UI 不能调用它作为主入口。

### 2.3 当前缺口

- `DictationSession` 只保存 `mode`，没有保存当时使用的 `stylePackId/stylePackName/stylePackKind`。
- `repolish` 只能用当前 active pack，无法用历史当时的 pack 精确复写。
- History 只显示 `MODE_LABEL[item.mode]`，自定义风格包身份不可见。
- 风格包列表对大量自定义包缺少最近使用、搜索、当前 App 推荐。
- 速度指标缺少 `micReadyMs` 和 `asrFirstPartialMs` 这两个更贴近用户体感的字段。

---

## 3. 系统分层

```mermaid
flowchart LR
  A["Hotkey"] --> B["Fast Core"]
  B --> C["Prewarm / Ring Buffer / VAD"]
  C --> D["Streaming ASR"]
  D --> E["Instant Insert 或 Ghost Text"]

  D --> F["Smart Layer"]
  F --> G["Personal Terms"]
  F --> H["StylePack Runtime"]
  F --> I["App / Selection Context"]
  F --> J["LLM Polish"]

  E --> K["Result Card 2.0"]
  J --> L["Minimal Diff Replace"]
  L --> K
  K --> M["Undo / Rewrite / Learn"]
```

分层规则：

- Fast Core 只负责“可输入、可上屏、可回退”。
- Smart Layer 负责“更准、更像用户、更适合当前 App”。
- Interaction Layer 负责“解释、撤回、复写、学习”。
- Agent Output 只能用户主动触发，不能抢默认输入路径。

---

## 4. 文件地图

### 后端 Rust

- `openless-all/app/src-tauri/src/types.rs`：新增 session 风格包快照、上下文授权快照、延迟字段。
- `openless-all/app/src-tauri/src/coordinator/dictation.rs`：保存风格包快照、记录体感延迟、发出结果事件。
- `openless-all/app/src-tauri/src/coordinator.rs`：扩展 `repolish`，支持 current/original pack；保留现有 mode 参数兼容。
- `openless-all/app/src-tauri/src/commands.rs`：新增或扩展 Tauri commands，暴露结果卡片、复写和只读延迟基线能力。
- `openless-all/app/src-tauri/src/persistence.rs`：保证旧 History 兼容，新字段 default 安全。
- `openless-all/app/src-tauri/src/polish.rs`：保持 LLM 链路可复用，不在 v0.5 重写 Provider。

### 前端 TypeScript / React

- `openless-all/app/src/lib/types.ts`：镜像 Rust 新类型。
- `openless-all/app/src/lib/ipc.ts`：新增 IPC wrapper 和 mock。
- `openless-all/app/src/pages/History.tsx`：显示风格包身份、当时/当前风格复写入口、导出元数据。
- `openless-all/app/src/pages/Style.tsx`：轻量 Quick Switcher、最近使用、搜索。
- `openless-all/app/src/pages/Overview.tsx`：展示速度健康指标和最新结果状态。
- `openless-all/app/src/components/ResultCard.tsx`：新增输入结果卡片，保持轻量。
- `openless-all/app/src/i18n/zh-CN.ts`、`en.ts`、`ja.ts`、`ko.ts`、`zh-TW.ts`：补文案。

### 脚本 / 测试

- `openless-all/app/scripts/check-latency-baseline.mjs`：读取 History 延迟，输出 p50/p95。
- `openless-all/app/scripts/check-style-pack-session-snapshot.mjs`：验证 History 风格包快照不泄漏 prompt。
- `openless-all/app/src/lib/stylePrefs.test.ts`：补自定义包不被 mode-centric 逻辑覆盖的测试。
- `openless-all/app/src/lib/historyFilters.test.ts`：补风格包筛选与导出测试。

---

## 5. 实施阶段

## Phase 0: 基线与安全护栏

目标：先证明当前速度、风格包和 History 状态，避免后续优化没有比较对象。

### Task 0.1: 备份校验和工作区确认

**Files:** 不改源码。

- [ ] **Step 1: 校验备份**

Run:

```bash
cd "~/Documents/New project 2/git-backups/stype-openless-20260518-211346"
git bundle verify all-refs.bundle
shasum -a 256 -c SHA256SUMS.txt
```

Expected:

```text
The bundle contains these refs:
...
SHA256SUMS.txt: OK
```

- [ ] **Step 2: 确认工作区**

Run:

```bash
cd "~/Documents/New project/openless"
git status --short --branch
```

Expected:

- 分支仍是 `codex/stype-personal-accuracy-foundation`。
- 能看到既有 dirty files；不要清理它们。

### Task 0.2: 当前延迟基线报告

**Files:**

- Create: `openless-all/app/scripts/check-latency-baseline.mjs`
- Create: `docs/superpowers/reports/2026-05-18-stype-v05-latency-baseline.zh-CN.md`

- [ ] **Step 1: 写只读脚本**

脚本只读取 History JSON，不写入用户数据。脚本输出：

```text
samples
asrFinalMs.p50
asrFinalMs.p95
correctionMs.p50
llmDoneMs.p50
insertDoneMs.p50
totalMs.p50
totalMs.p95
missingLatencyCount
```

实现要求：

- 从 macOS 标准数据目录读取 `~/Library/Application Support/OpenLess/history.json`。
- 找不到文件时返回清晰提示，exit code 为 0。
- 忽略没有 `latency` 的旧记录，但统计 `missingLatencyCount`。
- 不打印 raw/final 文本内容。

- [ ] **Step 2: 增加 npm script**

Modify `openless-all/app/package.json`:

```json
"check:latency-baseline": "node scripts/check-latency-baseline.mjs"
```

- [ ] **Step 3: 运行基线**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:latency-baseline
```

Expected:

- 输出延迟统计。
- 不输出用户听写文本。

- [ ] **Step 4: 写报告**

报告必须包含：

```markdown
# Stype v0.5 延迟基线

| 指标 | 当前值 | v0.5 目标 | 备注 |
|---|---:|---:|---|
| asrFinalMs.p50 | 读取脚本输出 | - | 当前字段 |
| insertDoneMs.p50 | 读取脚本输出 | < 800ms | 首版上屏 |
| totalMs.p95 | 读取脚本输出 | 不因默认功能恶化 | 总耗时 |

结论：
- 当前缺少 micReadyMs / asrFirstPartialMs，Phase 1 补。
- 默认输入性能门禁以 insertDoneMs 为主，totalMs 为辅。
```

Verification:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:latency-baseline
git diff --check
```

---

## Phase 1: 风格包身份打穿

目标：先把“这次到底用了哪个风格包”写进数据层。没有这个，后面的结果卡片和复写都不可信。

### Task 1.1: 增加 StylePack session snapshot

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Test: `cargo test --manifest-path src-tauri/Cargo.toml dictation_session`

- [ ] **Step 1: 写 Rust 类型**

Add near `DictationSession` in `types.rs`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StylePackSessionSnapshot {
    pub id: String,
    pub name: String,
    pub kind: StylePackKind,
    pub base_mode: PolishMode,
    #[serde(default)]
    pub tags: Vec<String>,
}
```

Add field to `DictationSession`:

```rust
#[serde(default)]
pub style_pack: Option<StylePackSessionSnapshot>,
```

Intent:

- 保存非敏感元数据。
- 不保存 `prompt`、`tone_instruction`、`format_instruction`、`examples`。
- 旧 History 无字段时反序列化为 `None`。

- [ ] **Step 2: 写 TS mirror**

Add to `src/lib/types.ts`:

```ts
export interface StylePackSessionSnapshot {
  id: string;
  name: string;
  kind: StylePackKind;
  baseMode: PolishMode;
  tags?: string[];
}
```

Add to `DictationSession`:

```ts
stylePack?: StylePackSessionSnapshot | null;
```

- [ ] **Step 3: 在成功/失败 History 中写入 snapshot**

In `coordinator/dictation.rs`, after active `pack` is resolved:

```rust
let style_pack_snapshot = StylePackSessionSnapshot {
    id: pack.id.clone(),
    name: pack.name.clone(),
    kind: pack.kind,
    base_mode: pack.base_mode,
    tags: pack.tags.clone(),
};
```

Use it in final `DictationSession`:

```rust
style_pack: Some(style_pack_snapshot),
```

For `emptyTranscript` path, resolve current active pack before building session. If resolution fails, use `None` and keep failure history writable.

- [ ] **Step 4: 写兼容测试**

Add tests in `types.rs`:

```rust
#[test]
fn old_dictation_session_json_defaults_style_pack_snapshot() {
    let json = r#"{
      "id": "s1",
      "createdAt": "2026-05-18T00:00:00Z",
      "rawTranscript": "hello",
      "finalText": "hello",
      "mode": "raw",
      "appBundleId": null,
      "appName": null,
      "insertStatus": "inserted",
      "errorCode": null,
      "durationMs": 1000,
      "dictionaryEntryCount": 0
    }"#;

    let session: DictationSession = serde_json::from_str(json).unwrap();
    assert!(session.style_pack.is_none());
}

#[test]
fn dictation_session_style_pack_snapshot_does_not_store_prompt() {
    let json = serde_json::to_string(&StylePackSessionSnapshot {
        id: "custom.agent".to_string(),
        name: "编程 Agent Brief".to_string(),
        kind: StylePackKind::Imported,
        base_mode: PolishMode::Structured,
        tags: vec!["agent".to_string()],
    })
    .unwrap();

    assert!(json.contains("custom.agent"));
    assert!(!json.contains("prompt"));
    assert!(!json.contains("toneInstruction"));
    assert!(!json.contains("formatInstruction"));
}
```

- [ ] **Step 5: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
npm run build
git diff --check
```

Expected:

- 旧 History 兼容。
- 新 snapshot 序列化不含 prompt。

### Task 1.2: History 显示和导出风格包身份

**Files:**

- Modify: `openless-all/app/src/pages/History.tsx`
- Modify: `openless-all/app/src/i18n/zh-CN.ts`
- Modify: `openless-all/app/src/i18n/en.ts`
- Modify: `openless-all/app/src/i18n/ja.ts`
- Modify: `openless-all/app/src/i18n/ko.ts`
- Modify: `openless-all/app/src/i18n/zh-TW.ts`
- Test: `openless-all/app/src/lib/historyFilters.test.ts`

- [ ] **Step 1: 增加显示 helper**

In `History.tsx`:

```ts
function stylePackLabel(item: DictationSession, modeLabel: Record<PolishMode, string>): string {
  return item.stylePack?.name?.trim() || modeLabel[item.mode] || item.mode;
}
```

- [ ] **Step 2: 替换列表和详情页 mode pill**

Replace user-visible `MODE_LABEL[item.mode]` for session identity with:

```tsx
{stylePackLabel(item, MODE_LABEL)}
```

Keep `item.mode` only for fallback tone and legacy filtering.

- [ ] **Step 3: 导出 markdown 增加 metadata**

Export should include:

```text
Style Pack: 编程 Agent Brief
Style Pack ID: builtin.expert.coding_agent
Mode: structured
```

Rule:

- 不导出 prompt。
- 旧记录没有 snapshot 时只导出 `Mode`。

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:i18n-visible-copy
git diff --check
```

Expected:

- History 能看到真实风格包名。
- 没有新增不可翻译硬编码文案。

---

## Phase 2: 可信 Result Card 2.0

目标：用户默认只看到干净反馈；需要时能展开理解这次输入为什么变成这样。

### Task 2.1: 新增结果卡片数据模型

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/src-tauri/src/lib.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src/lib/ipc.ts`

- [ ] **Step 1: 定义最小 payload**

Add Rust type:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationResultCardPayload {
    pub session_id: String,
    pub created_at: String,
    pub final_text_preview: String,
    pub style_pack: Option<StylePackSessionSnapshot>,
    pub app_name: Option<String>,
    pub app_bundle_id: Option<String>,
    pub insert_status: InsertStatus,
    pub error_code: Option<String>,
    pub latency: Option<DictationLatency>,
    pub personal_term_correction_count: usize,
    pub used_app_context: bool,
    pub used_personal_terms: bool,
    pub used_style_pack: bool,
}
```

Preview rule:

- `final_text_preview` max 120 chars。
- 不发 raw transcript。
- 不发 prompt。

- [ ] **Step 2: 听写完成后 emit event**

In `dictation.rs`, after history append:

```rust
if let Some(app) = inner.app.lock().clone() {
    let payload = DictationResultCardPayload {
        session_id: history_session_id,
        created_at: history_created_at,
        final_text_preview: preview_text(&polished, 120),
        style_pack: Some(style_pack_snapshot),
        app_name: front_app_name.clone(),
        app_bundle_id: front_app_bundle_id.clone(),
        insert_status: status,
        error_code: error_code.clone(),
        latency: Some(latency.clone()),
        personal_term_correction_count,
        used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
        used_personal_terms: personal_term_correction_count > 0 || total_hits > 0,
        used_style_pack: mode != PolishMode::Raw || raw_uses_llm,
    };
    let _ = app.emit("dictation:result-card", payload);
}
```

If Rust ownership makes this exact placement noisy, clone `latency` and `error_code` before session construction. Do not restructure the entire dictation function.

- [ ] **Step 3: TS mirror and IPC listener**

Add TS type:

```ts
export interface DictationResultCardPayload {
  sessionId: string;
  createdAt: string;
  finalTextPreview: string;
  stylePack?: StylePackSessionSnapshot | null;
  appName?: string | null;
  appBundleId?: string | null;
  insertStatus: InsertStatus;
  errorCode?: string | null;
  latency?: DictationLatency | null;
  personalTermCorrectionCount: number;
  usedAppContext: boolean;
  usedPersonalTerms: boolean;
  usedStylePack: boolean;
}
```

Add listener wrapper in `ipc.ts` following existing event subscription style.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
npm run build
git diff --check
```

### Task 2.2: 前端 Result Card 组件

**Files:**

- Create: `openless-all/app/src/components/ResultCard.tsx`
- Modify: `openless-all/app/src/App.tsx` or `openless-all/app/src/components/FloatingShell.tsx`
- Modify: `openless-all/app/src/i18n/zh-CN.ts`
- Modify: `openless-all/app/src/i18n/en.ts`
- Modify: `openless-all/app/src/i18n/ja.ts`
- Modify: `openless-all/app/src/i18n/ko.ts`
- Modify: `openless-all/app/src/i18n/zh-TW.ts`

- [ ] **Step 1: 组件行为**

Default collapsed text:

```text
已上屏 · 使用「编程 Agent Brief」 · 1.1s
```

Collapsed chips:

```text
个人词库
风格包
当前 App
```

Expanded fields:

```text
输出预览
使用的风格包
当前应用
延迟
修正来源
```

Interaction rules:

- 默认 4 秒后淡出。
- 鼠标 hover 或展开时不自动消失。
- 不抢焦点。
- 不遮挡输入正文；优先靠近 FloatingShell 当前位置。
- 无 style pack snapshot 时显示 mode fallback。

- [ ] **Step 2: 视觉约束**

CSS rules:

```text
border-radius <= 8px
font-size 11-13px
max-width 360px
no nested cards
no decorative gradients/orbs
chips max 3 visible
```

- [ ] **Step 3: 绑定 event**

In shell root:

```ts
useEffect(() => {
  return listenDictationResultCard(payload => {
    setResultCard(payload);
  });
}, []);
```

Use existing Tauri event helpers from `ipc.ts`.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:i18n-visible-copy
git diff --check
```

Manual smoke:

- 真实 `/Applications/Stype.app` 中完成一次 Notes/TextEdit 输入。
- 卡片出现。
- 卡片不抢目标 App 焦点。
- 展开不显示完整 prompt。

---

## Phase 3: 速度核心 v0.5

目标：不承诺一步到位做完整本地低延迟引擎，先补体感延迟指标和可安全落地的预热。

### Task 3.1: 增加体感延迟字段

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/scripts/check-latency-baseline.mjs`

- [ ] **Step 1: 扩展 DictationLatency**

Add optional fields:

```rust
pub mic_ready_ms: Option<u64>,
pub asr_first_partial_ms: Option<u64>,
pub first_insert_ms: Option<u64>,
```

TS mirror:

```ts
micReadyMs?: number | null;
asrFirstPartialMs?: number | null;
firstInsertMs?: number | null;
```

Intent:

- `micReadyMs`：从热键按下到 recorder/ASR 可收音。
- `asrFirstPartialMs`：从处理开始到第一个 partial 或等价 first transcript 信号。
- `firstInsertMs`：从处理开始到用户看到首版文本。

- [ ] **Step 2: 先用已有阶段填充可观测值**

If exact partial event is not available yet:

- `mic_ready_ms` 先记录 begin_session 阶段已有 ASR ready 值或 recorder started elapsed。
- `asr_first_partial_ms` 保持 `None`，不要假数据。
- `first_insert_ms` 在非流式路径等于 `insert_done_ms`；流式路径记录第一个 streaming insert 时间。

- [ ] **Step 3: 更新基线脚本**

Add p50/p95 for:

```text
micReadyMs
asrFirstPartialMs
firstInsertMs
```

Missing values should be counted separately.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
npm run check:latency-baseline
npm run build
git diff --check
```

### Task 3.2: Prewarm 状态，不先做激进常驻录音

**Files:**

- Modify: `openless-all/app/src-tauri/src/coordinator.rs`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/src-tauri/src/commands.rs`
- Modify: `openless-all/app/src/lib/ipc.ts`
- Modify: `openless-all/app/src/pages/Overview.tsx`

- [ ] **Step 1: 定义 PrewarmStatus**

Fields:

```text
microphonePermission: "unknown" | "granted" | "denied"
accessibilityPermission: "unknown" | "granted" | "denied"
asrConfigured: bool
asrConnectionWarm: bool
llmConfigured: bool
activeStylePackId: string
checkedAt: string
```

Rule:

- 不常驻录音。
- 不读取音频内容。
- 只做权限、凭据、active style pack、provider 轻检查。

- [ ] **Step 2: 新增只读命令**

Command name:

```text
get_prewarm_status
```

Expected:

- 失败时返回结构化状态，不 panic。
- 不泄漏 key。

- [ ] **Step 3: Overview 展示一行健康状态**

Copy:

```text
准备就绪
需要麦克风权限
需要辅助功能权限
语音识别未配置
```

No modal. One action only.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:i18n-visible-copy
git diff --check
```

Manual:

- 启动 App 后不弹无关录音授权。
- Settings/Doctor 仍能独立验证 Provider。

### Task 3.3: Ghost Streaming 最小可用版

**Files:**

- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src/components/ResultCard.tsx`

- [ ] **Step 1: 不改默认插入策略**

Initial rollout:

- Ghost text 只显示在 Stype UI 中，不直接写入目标 App。
- 首版上屏仍由现有 inserter 完成。
- 只有当 streaming insert 已启用时，才允许实际 streaming 到目标 App。

- [ ] **Step 2: ASR partial 可用时才显示 Ghost**

If provider exposes partial:

```text
dictation:ghost-partial
```

Payload:

```text
sessionId
textPreview
elapsedMs
```

If provider currently has no stable partial API:

- 不伪造 partial。
- Result Card 显示 `识别中` 状态即可。

- [ ] **Step 3: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
git diff --check
```

Manual:

- 没有 partial 时 UI 不闪烁。
- 有 partial 时不抢焦点。
- final insert 仍准确。

---

## Phase 4: StylePack-aware Quick Switcher

目标：让大量自定义风格包可被高效选择，但普通用户不被复杂性打扰。

### Task 4.1: 最近使用和排序规则

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/persistence.rs`
- Modify: `openless-all/app/src-tauri/src/commands.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src/lib/ipc.ts`

- [ ] **Step 1: 扩展偏好**

Add to `UserPreferences`:

```rust
#[serde(default)]
pub recent_style_pack_ids: Vec<String>,
```

Rule:

- Max 8 ids。
- 激活风格包后更新。
- 删除风格包后同步清理不存在的 id。

- [ ] **Step 2: set_active_style_pack 更新 recent**

In command path after active pack is set:

```rust
remember_recent_style_pack(&mut prefs, &pack_id);
```

Helper behavior:

- Move id to front。
- Deduplicate。
- Truncate to 8。

- [ ] **Step 3: 测试**

Add Rust test:

```rust
#[test]
fn recent_style_pack_ids_move_active_to_front_and_truncate() {
    let mut prefs = UserPreferences::default();
    for id in ["a", "b", "c", "d", "e", "f", "g", "h", "i"] {
        remember_recent_style_pack(&mut prefs, id);
    }
    assert_eq!(prefs.recent_style_pack_ids[0], "i");
    assert_eq!(prefs.recent_style_pack_ids.len(), 8);
    remember_recent_style_pack(&mut prefs, "c");
    assert_eq!(prefs.recent_style_pack_ids[0], "c");
}
```

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml style_pack
npm run build
git diff --check
```

### Task 4.2: Style 页轻量搜索和分组

**Files:**

- Modify: `openless-all/app/src/pages/Style.tsx`
- Modify: `openless-all/app/src/i18n/zh-CN.ts`
- Modify: `openless-all/app/src/i18n/en.ts`
- Modify: `openless-all/app/src/i18n/ja.ts`
- Modify: `openless-all/app/src/i18n/ko.ts`
- Modify: `openless-all/app/src/i18n/zh-TW.ts`

- [ ] **Step 1: 分组**

Display order:

```text
当前使用
最近使用
我的自定义
专家包
基础包
```

Rules:

- Imported/custom packs cannot be hidden below all builtins.
- Current pack always first.
- Groups with zero items are not shown.
- Each group title <= 6 Chinese chars or equivalent width.

- [ ] **Step 2: 搜索**

Search fields:

```text
name
description
tags
baseMode
```

No fuzzy library. Use simple lowercase includes.

- [ ] **Step 3: 卡片动作**

Keep only:

```text
启用
编辑
导出
更多
```

Delete/reset move under `更多` to reduce accidental action.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:i18n-visible-copy
git diff --check
```

Manual:

- 创建或导入多个 custom pack 后，当前/最近/自定义排序清晰。
- 删除 builtin 前需要明确确认。

### Task 4.3: 快速切换入口

**Files:**

- Create: `openless-all/app/src/components/StylePackQuickSwitcher.tsx`
- Modify: `openless-all/app/src/components/FloatingShell.tsx`
- Modify: `openless-all/app/src/lib/ipc.ts`

- [ ] **Step 1: 入口行为**

Trigger:

- Result Card 上显示当前 pack 名，可点开。
- FloatingShell 中保留一个小按钮。

Switcher shows max 6 items:

```text
当前
最近 2 个
自定义 2 个
基础 Raw
```

Full list link:

```text
管理风格包
```

- [ ] **Step 2: 激活必须走 pack id**

Use:

```ts
await setActiveStylePack(pack.id);
```

Do not use:

```ts
setDefaultPolishMode(...)
```

- [ ] **Step 3: 测试**

Extend `stylePrefs.test.ts` or add a focused test:

```ts
it('keeps imported style pack activation by id instead of collapsing to builtin mode', () => {
  const imported = { id: 'imported.agent', baseMode: 'structured', kind: 'imported' };
  expect(imported.id).not.toBe(`builtin.${imported.baseMode}`);
});
```

This is an intent test; if there is an existing helper for style sorting/activation, test that helper instead of a dummy object.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm test -- --runInBand
npm run build
git diff --check
```

If the project does not have a working npm test command, record the exact error and run the existing focused scripts instead.

---

## Phase 5: 当时/当前风格复写

目标：解决 History 复写不可信问题，让用户能选择“按当时风格重写”或“按当前风格重写”。

### Task 5.1: 后端 repolish 增加 strategy

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/coordinator.rs`
- Modify: `openless-all/app/src-tauri/src/commands.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src/lib/ipc.ts`

- [ ] **Step 1: 定义 strategy**

Rust:

```rust
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepolishStrategy {
    CurrentStylePack,
    OriginalStylePack,
}
```

TS:

```ts
export type RepolishStrategy = 'currentStylePack' | 'originalStylePack';
```

- [ ] **Step 2: 新 command**

Command:

```text
repolish_with_style_pack(raw_text, mode, style_pack_id, strategy)
```

Behavior:

- `CurrentStylePack`：沿用当前 active pack。
- `OriginalStylePack`：使用传入 `style_pack_id` 查找 pack。
- 如果 original pack 不存在或 disabled，返回结构化错误 `stylePackUnavailable`。
- 保留旧 `repolish(raw_text, mode)` 做兼容，不给新 UI 用。

- [ ] **Step 3: 测试**

Rust tests:

```text
original style pack found -> uses original pack base_mode
original style pack missing -> stylePackUnavailable
current style pack -> ignores passed original id
```

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml style_pack
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml polish
npm run build
git diff --check
```

### Task 5.2: History UI 增加两个复写动作

**Files:**

- Modify: `openless-all/app/src/pages/History.tsx`
- Modify: `openless-all/app/src/i18n/zh-CN.ts`
- Modify: `openless-all/app/src/i18n/en.ts`
- Modify: `openless-all/app/src/i18n/ja.ts`
- Modify: `openless-all/app/src/i18n/ko.ts`
- Modify: `openless-all/app/src/i18n/zh-TW.ts`

- [ ] **Step 1: UI 文案**

Actions:

```text
用当时风格重写
用当前风格重写
还原原文
```

Disabled rule:

- 旧历史没有 `stylePack.id` 时，`用当时风格重写` disabled，并提示 `这条历史没有风格包记录`。

- [ ] **Step 2: 错误提示**

If backend returns `stylePackUnavailable`:

```text
当时使用的风格包已不可用，可以改用当前风格重写。
```

- [ ] **Step 3: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:i18n-visible-copy
git diff --check
```

Manual:

- 一条 custom pack 历史可以按原 pack 重写。
- 删除该 pack 后，错误提示明确。

---

## Phase 6: Context Consent Chips

目标：让高级上下文能力看得见边界，但不把隐私说明做成大段文字。

### Task 6.1: 上下文使用快照

**Files:**

- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- Modify: `openless-all/app/src/lib/types.ts`
- Modify: `openless-all/app/src/components/ResultCard.tsx`
- Modify: `openless-all/app/src/pages/History.tsx`

- [ ] **Step 1: 定义 ContextUsageSnapshot**

Rust:

```rust
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUsageSnapshot {
    pub used_app_context: bool,
    pub used_selection: bool,
    pub used_clipboard: bool,
    pub used_history_context: bool,
    pub used_personal_terms: bool,
    pub used_style_pack: bool,
}
```

Add to `DictationSession`:

```rust
#[serde(default)]
pub context_usage: ContextUsageSnapshot,
```

TS mirror:

```ts
export interface ContextUsageSnapshot {
  usedAppContext: boolean;
  usedSelection: boolean;
  usedClipboard: boolean;
  usedHistoryContext: boolean;
  usedPersonalTerms: boolean;
  usedStylePack: boolean;
}
```

- [ ] **Step 2: 填充当前可确定字段**

For normal dictation:

```text
usedAppContext = app name or bundle id exists
usedSelection = false
usedClipboard = false
usedHistoryContext = prior_turns not empty
usedPersonalTerms = personal correction count > 0 or total_hits > 0
usedStylePack = style pack exists and not default builtin raw passthrough
```

Do not guess unavailable data.

- [ ] **Step 3: Result Card chips**

Display max 3 chips:

```text
当前 App
个人词库
风格包
```

Expanded view can show all true fields. False fields are hidden by default.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
npm run build
git diff --check
```

---

## Phase 7: Voice Cursor 最小闭环

目标：让用户能自然说“上一句短一点 / 变成工程 brief / 用当前风格重写”，但不默认进入 Agent 模式。

### Task 7.1: 先复用现有 selection rewrite preview

**Files:**

- Read: `openless-all/app/src-tauri/src/coordinator.rs`
- Read: `openless-all/app/src-tauri/src/coordinator/qa.rs`
- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/commands.rs`
- Modify: `openless-all/app/src/pages/QaPanel.tsx`
- Modify: `openless-all/app/src/lib/ipc.ts`

- [ ] **Step 1: 定义 VoiceCursorIntent**

```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VoiceCursorIntent {
    Dictation,
    RewriteSelection,
    RepolishHistory,
    AgentBrief,
}
```

- [ ] **Step 2: v0.5 不上 LLM 分类器**

Initial classifier:

- If there is selected text and user triggers selection rewrite hotkey -> `RewriteSelection`。
- If action comes from History item -> `RepolishHistory`。
- If active style pack id contains expert agent/coding/brief tag -> can offer `AgentBrief` button。
- Otherwise -> `Dictation`。

Rule:

- 不让 LLM 决定路由。
- LLM 只负责已确定任务的文本生成。

- [ ] **Step 3: UI 入口**

Only expose from:

- History action row。
- Result Card expanded actions。
- Existing QA/selection panel。

No new global command palette in v0.5.

- [ ] **Step 4: 验证**

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite
npm run build
git diff --check
```

Manual:

- 选中文本后可以改写。
- 未选中文本时不误触改写。
- 普通听写不出现复杂 Agent UI。

---

## Phase 8: 打包与真实验证

目标：计划完成后必须回到真实 `/Applications/Stype.app` 验证，不只看 dev server。

### Task 8.1: 自动测试门禁

**Files:** 不新增功能文件。

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo fmt --check --manifest-path src-tauri/Cargo.toml
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml style_pack
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml polish
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite
npm run check:latency-baseline
npm run check:style-pack-session-snapshot
npm run check:i18n-visible-copy
npm run build
git diff --check
```

Expected:

- 全部通过，或明确记录环境问题。
- 如果 `npm run check:style-pack-session-snapshot` 尚未创建，本阶段必须先完成对应脚本。

### Task 8.2: 本机打包和覆盖安装

**Files:**

- Use existing: `openless-all/app/scripts/package-macos-local-app.mjs`
- Report: `docs/superpowers/reports/2026-05-18-stype-v05-acceptance.zh-CN.md`

Run:

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
cargo build --release --manifest-path src-tauri/Cargo.toml
npm run package:macos-local
```

Then install using existing local app packaging flow. Do not change bundle id unless a separate migration plan exists.

Manual checks:

- `/Applications/Stype.app` exists。
- bundle id remains `com.openless.app`。
- `codesign` valid on disk。
- Accessibility permission still maps to the running app。
- Doctor READY does not hide pending sub-items。

### Task 8.3: 真实输入 smoke

Smoke matrix:

| 场景 | 预期 |
|---|---|
| Raw 输入到 Notes | 快速上屏，Result Card 显示 Raw 或 pack fallback |
| 编程 Agent Brief 输入 | History 显示真实 style pack name |
| 自定义风格包输入 | History snapshot 保存 custom/imported id |
| 当前风格重写 | 使用当前 active pack |
| 当时风格重写 | 使用 session snapshot pack |
| 删除当时 pack 后重写 | 显示 stylePackUnavailable |
| 只读延迟报告 | 不输出用户文本 |

Report format:

```markdown
# Stype AGI Input Layer v0.5 验收报告

## 版本

- 分支:
- HEAD:
- 打包路径:
- Backup:

## 自动验证

| 命令 | 状态 | 备注 |
|---|---|---|

## 真实 smoke

| 场景 | 状态 | 证据 |
|---|---|---|

## 延迟

| 指标 | v0.4 baseline | v0.5 | 判断 |
|---|---:|---:|---|

## 风险

- 未通过项:
- 环境问题:
- 后续建议:
```

---

## 6. 分支与提交策略

当前工作树已有大量未提交改动。实施时推荐：

1. 不先提交现有全部 dirty files。
2. 每个 Phase 完成后只 stage 本 Phase 明确修改的文件。
3. commit message 使用：

```text
feat(stype): add style pack session snapshot
feat(stype): add dictation result card
perf(stype): add latency baseline gates
feat(stype): add style pack quick switcher
feat(stype): support original style repolish
```

4. 如果发现已有 dirty files 与本计划冲突，停下来记录冲突，不覆盖。

---

## 7. 风险与回滚

### 7.1 速度风险

风险：Result Card、事件、上下文快照增加 UI 和序列化开销。  
控制：payload 只发短 preview 和元数据；不发 raw/final 全文；不阻塞插入。

### 7.2 风格包风险

风险：新 quick switcher 误用 mode API，覆盖自定义包。  
控制：所有新入口调用 `setActiveStylePack(pack.id)`；补测试防退化。

### 7.3 隐私风险

风险：History 或 Result Card 泄漏完整 prompt。  
控制：只保存 `StylePackSessionSnapshot`；检查脚本扫描 `prompt/toneInstruction/formatInstruction` 不应出现在 History snapshot。

### 7.4 兼容风险

风险：旧 History 没有 snapshot/context fields。  
控制：Rust `#[serde(default)]` + TS optional；UI fallback 到 `MODE_LABEL[item.mode]`。

### 7.5 回滚方案

- 代码回滚：只 revert 本计划相关 commits。
- 数据回滚：新字段都是 optional，旧版本可忽略。
- 备份恢复：使用本计划第 0 节的 bundle + patch + untracked archive。

---

## 8. 验收定义

v0.5 只能在以下条件都满足后标记完成：

- `DictationSession` 保存风格包快照，旧历史兼容。
- History 和导出显示真实风格包身份。
- Result Card 默认干净，展开可解释，不抢焦点。
- 普通 Raw 输入路径没有因 Smart Layer 变慢。
- Quick Switcher 不覆盖自定义风格包。
- Repolish 能区分当时风格和当前风格。
- Context chips 能解释使用了哪些上下文。
- 自动测试和真实 `/Applications/Stype.app` smoke 都有报告。

---

## 9. 建议执行顺序

推荐先做：

1. Phase 0：延迟基线。
2. Phase 1：风格包身份快照。
3. Phase 2：Result Card。

这三步完成后，Stype 的“高级感”和“可信感”会先起来，而且不会碰最危险的 ASR 底层。

再做：

4. Phase 3：速度字段和安全 prewarm。
5. Phase 4：Quick Switcher。
6. Phase 5：当时/当前风格复写。

最后做：

7. Phase 6：Context Consent Chips。
8. Phase 7：Voice Cursor。
9. Phase 8：打包与真实验收。

---

## 10. 暂不实施但保留的 v0.6 方向

- 真正常驻低功耗音频 ring buffer。
- Provider race：本地/云端/最快 Lite 并行抢跑。
- 个人表达模型：仅从用户确认过的历史学习写作偏好。
- App-specific style recommendation：按当前 App 自动推荐风格包。
- More advanced diff replace：后台高质量版本完成后局部替换，而不是整段替换。

这些都需要更多真实延迟和隐私边界验证，不进入 v0.5 默认范围。
