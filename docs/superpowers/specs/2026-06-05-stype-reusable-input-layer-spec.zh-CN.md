# Stype 可复用输入层 SPEC 执行目标文档

**日期:** 2026-06-05
**状态:** SPEC 草案，可用于内部评审；经用户确认后可编译为 `/goal` 执行文档
**来源文档:** `task_plan.md` Phase 23、`architecture.md`、既有 v0.5/v0.6 输入层计划与场景识别计划
**目标版本:** Stype 下一阶段可复用输入层
**执行原则:** 文档结构化优先；不改变原始业务逻辑；实现时必须支持深度推荐与安全回滚

**2026-06-06 实施状态补记:** 本文档原本用于整理 SPEC；当前已按 `/goal` 主线完成 Phase B/P0 的工程落地，包括可复用插入命令、History 重新插入、重写并插入、“粘贴上次结果”快捷键设置与全局热键监听；并完成 Phase C/P1 的后端最小闭环，自定义翻译快捷键可独立启动/结束听写并复用现有翻译链路；Phase D/P2 已完成 Snippets 最小可用闭环，包括独立 `snippets.json` persistence、Tauri IPC、Snippets 页面、搜索、创建/编辑/启用/禁用/删除、触发词测试、手动插入与确定性匹配测试；P2.1 已完成默认关闭的听写后 Snippets 检测总开关、非翻译路径检测、确认浮层和安全短片段直接插入；Phase E/P2.5 已完成前端推荐闭环，包括 `RecommendationCandidate` 类型、本地安全摘要生成器、History/Translation/StyleMemory 推荐展示、忽略/不再推荐 localStorage 偏好，以及“创建片段”推荐到 Snippets 草稿预填的确认式流程；Phase F/P3 已完成可控风格记忆最小闭环，包括独立 `style-memory.json` persistence、`StyleMemoryProfile`、Tauri IPC、“我的表达习惯”页面、用户确认保存/清空/关闭流程，以及普通非 Raw 润色路径的短摘要注入。浏览器 smoke、安装版一致性和主 chunk warning 已收口；剩余重点是真人 smoke 与后续发布签名边界。

**2026-07-04 Snippets 需求变更补记:** 为满足“编程小白通过语音关键词触发更好的 agent 指令”的实际用法，Snippets 听写后检测在用户显式开启总开关后允许 Raw/原文模式参与本地确定性匹配；翻译模式仍跳过 Snippets，避免和翻译目标语言链路冲突。首次没有 `snippets.json` 时会生成 8 个可编辑的编程 starter snippets，用户编辑或删除后不会被再次覆盖。

**2026-07-04 Snippets 交互补记:** 编程 agent 指令类 starter snippets 默认需要确认。命中后先进入待确认状态，胶囊和主窗口只做轻量提醒；用户可按 `→` / `Enter` 或点击确认图标插入，按 `←` / `Esc` 或点击退出图标放弃本次片段。确认插入由后端 pending snippet 命令恢复原始目标窗口后执行，避免前端按钮抢焦点导致插入目标错误。

## 1. 背景

当前 Stype 已具备本地优先听写、History/Vocab 学习流、专家角色卡、场景识别、输出长度滑杆与真实部署验证。下一阶段计划聚焦五个能力：

1. 粘贴上次结果。
2. History 重新插入 / 重写并插入。
3. 独立翻译听写。
4. Snippets 片段。
5. 跨会话风格记忆。

原始优化调整内容已经说明了页面入口、组件分工和用户流程，但还缺少一个可执行 SPEC 结构，尤其是：

- 哪些能力属于默认极速路径，哪些属于用户主动触发。
- 深度推荐如何产生、展示、确认和撤回。
- 数据、偏好、快捷键和 UI 状态如何分层。
- 出现误触发、输出异常或体验不满意时如何安全回滚。

## 2. 目标

把 Phase 23 的前端/交互补充计划整理成可执行目标文档，使后续工程实现可以按模块推进、按门禁验收，并保证：

- 用户能复用、找回、重新插入已有结果。
- 用户能用独立快捷键完成翻译听写。
- 用户能创建和触发本地片段。
- 系统能给出可见、可确认、可忽略的深度推荐。
- 跨会话风格记忆只能作为可控个性化摘要进入润色，不得成为黑箱自动改写。
- 所有新增能力都能关闭、回退或恢复到备份版本。

## 3. 非目标

- 不在本 SPEC 中实现产品代码。
- 不改变原始 Phase 23 的核心业务逻辑。
- 不新增账号、云同步、团队管理或公开 Marketplace。
- 不改变 bundle id、Keychain service 或 TCC 身份。
- 不让 Snippets、风格记忆、深度推荐在默认关闭状态下影响普通 Raw 听写路径；用户显式开启听写后 Snippets 检测时，Raw 允许作为本地关键词触发来源。
- 不把完整 History、完整 prompt、私密正文或 provider key 写入推荐记录、报告或日志。
- 不用 LLM 做热路径自动路由；推荐可以后台生成，但不能阻塞普通听写。

## 4. 用户可见结果

完成后，用户应能理解并完成以下动作：

| 用户动作 | 前端入口 | 预期结果 | 是否走 ASR | 是否走 LLM |
|---|---|---|---|---|
| 粘贴上次结果 | 快捷键 / 设置热键 | 复用最近一次成功结果并插入当前 App | 否 | 否 |
| History 重新插入 | History 详情行动区 | 插入选中记录的 `finalText` | 否 | 否 |
| History 重写并插入 | History 详情行动区 | 先重写，再插入当前 App | 否 | 是 |
| 翻译听写 | 独立翻译听写快捷键 | 录音后插入目标语言文本 | 是 | 是 |
| Snippet 片段 | Snippets 页面 / 本地触发词 | 展开本地片段文本 | 否或复用 ASR 触发词 | 否 |
| 风格记忆建议 | 我的表达习惯 | 用户确认后保存短摘要偏好 | 否 | 后台可选 |

## 5. 系统分层

```mermaid
flowchart TD
  A["Fast Core 默认听写"] --> B["ASR / personal terms / insert"]
  C["Deterministic Reuse 确定性复用"] --> D["Paste last / History reinsert / Snippets"]
  E["Explicit LLM Modes 显式智能模式"] --> F["Translation dictation / Repolish and insert"]
  G["Recommendation Layer 深度推荐"] --> H["Snippet suggestions / style memory suggestions / reuse suggestions"]
  I["Rollback Layer 安全回滚"] --> J["feature flags / schema backups / git tag / app reinstall"]

  B --> K["History"]
  D --> K
  F --> K
  K --> G
```

分层规则：

- `Fast Core` 只负责普通听写，不等待深度推荐和风格记忆。
- `Deterministic Reuse` 只做本地确定性操作，优先保证瞬时反馈。
- `Explicit LLM Modes` 只能由用户显式动作触发。
- `Recommendation Layer` 只给建议，不自动执行。
- `Rollback Layer` 必须覆盖偏好关闭、数据恢复、安装包回退和 git 回退。

## 6. 相关模块

### 后端 Rust / Tauri

- `openless-all/app/src-tauri/src/coordinator.rs`
- `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- `openless-all/app/src-tauri/src/commands.rs`
- `openless-all/app/src-tauri/src/persistence.rs`
- `openless-all/app/src-tauri/src/types.rs`
- `openless-all/app/src-tauri/src/polish.rs`

### 前端 React / TypeScript

- `openless-all/app/src/pages/History.tsx`
- `openless-all/app/src/pages/Settings.tsx`
- `openless-all/app/src/pages/settings/ShortcutsSection.tsx`
- `openless-all/app/src/pages/Style.tsx`
- `openless-all/app/src/components/Capsule.tsx`
- `openless-all/app/src/components/ResultCard.tsx`
- `openless-all/app/src/lib/ipc.ts`
- `openless-all/app/src/lib/types.ts`
- `openless-all/app/src/i18n/*`

### 可能新增

- `openless-all/app/src/pages/Snippets.tsx`
- `openless-all/app/src-tauri/src/snippets.rs`
- `openless-all/app/src-tauri/src/recommendations.rs`
- `openless-all/app/scripts/check-reusable-input-layer.mjs`

以上新增项只是执行建议，不代表本 SPEC 强制一次性全部实现。

## 7. 数据与状态模型

### 7.1 最近结果

用途：支持“粘贴上次结果”。

建议字段：

- `lastReusableResult.finalText`
- `lastReusableResult.sourceSessionId`
- `lastReusableResult.createdAt`
- `lastReusableResult.stylePackSnapshot`
- `lastReusableResult.insertStatus`

边界：

- 不保存额外正文副本也可行；可从最新成功 History 读取。
- 空文本、失败记录、只有 raw 但无 final 的记录不可作为可复用结果。

### 7.2 Snippet

用途：本地片段展开。

建议字段：

- `id`
- `name`
- `triggerPhrases`
- `body`
- `appMatchers`
- `enabled`
- `requiresConfirmation`
- `createdAt`
- `updatedAt`

边界：

- Snippet 是确定性本地规则，不调用 LLM。
- 长片段、跨 App 高风险片段默认建议确认。

### 7.3 RecommendationCandidate

用途：深度推荐。

建议字段：

- `id`
- `kind`: `reuseLastResult` / `createSnippet` / `styleMemory` / `translationTarget` / `historyReinsert`
- `title`
- `reasonSummary`
- `sourceEvidence`: 只保存计数、时间窗口、App、类型，不保存完整私密正文
- `confidence`
- `suggestedAction`
- `status`: `new` / `accepted` / `dismissed` / `ignored` / `expired`
- `expiresAt`

边界：

- 推荐只展示，不自动执行。
- 用户接受前不写入 Snippet 或风格记忆。
- 推荐证据必须是安全摘要。

### 7.4 StyleMemoryProfile

用途：跨会话风格记忆。

建议字段：

- `enabled`
- `globalSummary`
- `appSummaries`
- `stylePackSummaries`
- `blockedExpressions`
- `updatedAt`

边界：

- 默认建议，不默认自动写入。
- Raw、翻译听写、Snippet 直接展开不使用风格记忆。
- 用户可以编辑、关闭、清空。

## 8. 深度推荐设计

深度推荐不是“系统替用户决定”，而是“系统在低风险位置提醒用户可以复用/固化/优化”。

### 8.1 推荐来源

1. History 高频复用
   - 例如用户多次复制/重新插入相似文本。
   - 推荐：创建 Snippet 或固定为常用片段。

2. 重复模板结构
   - 例如多次出现会议纪要、需求说明、客户回复等结构。
   - 推荐：保存为片段模板。

3. 表达习惯稳定
   - 例如用户经常把短口述整理成某种句长、语气或结构。
   - 推荐：加入“我的表达习惯”。

4. 跨语言使用
   - 例如用户多次手动翻译到同一语言。
   - 推荐：设置默认翻译目标语言或绑定翻译听写快捷键。

### 8.2 推荐展示位置

- History 顶部轻提示：适合复用、片段建议。
- Snippets 页面空状态和列表侧边：适合“从历史创建片段”。
- 我的表达习惯面板：适合风格记忆建议。
- Translation 页面：适合目标语言和快捷键建议。

### 8.3 推荐交互

每条推荐必须提供：

- `采用`
- `编辑后采用`
- `忽略`
- `不再推荐此类`

采用后的行为：

- `createSnippet`：进入 Snippet 编辑态，用户确认后保存。
- `styleMemory`：进入我的表达习惯编辑态，用户确认后写入。
- `translationTarget`：预填设置，但用户点击保存后才生效。
- `reuseLastResult`：执行本地插入，不改偏好。

### 8.4 推荐门禁

- 普通听写期间不弹出推荐阻断。
- 推荐不能在目标 App 光标位置直接插入解释文字。
- 推荐生成失败不影响听写和 History。
- 推荐不进入 LLM prompt，除非用户明确采用并保存为风格记忆摘要。

## 9. 安全回滚设计

### 9.1 Git 回滚点

当前已存在备份：

- commit: `6c1961c`
- tag: `stype-backup-20260605-210838`

任何实现前必须再次记录：

```bash
git status --short --branch
git tag --list 'stype-backup-*' | tail
```

恢复到备份标签的参考方式：

```bash
git switch -c rollback/stype-reusable-input-layer stype-backup-20260605-210838
```

禁止在未确认的情况下执行：

```bash
git reset --hard
git clean -fd
```

### 9.2 功能开关回滚

每个新能力必须能独立关闭：

- `pasteLastResultHotkey`: 可清空或禁用。
- `translationDictation`: 目标语言为空时阻塞，仅提示，不进入异常状态。
- `snippets.enabled`: 总开关 + 单片段开关。
- `recommendations.enabled`: 关闭后不生成新推荐，保留已有数据供用户清理。
- `styleMemory.enabled`: 关闭后 runtime 不注入摘要。

### 9.3 数据回滚

新 persistence 文件或字段必须满足：

- schema version 可选且默认安全。
- 旧文件缺字段时不崩溃。
- Snippets、Recommendations、StyleMemory 独立存储，避免污染 History 主文件。
- 写入前保留 `.bak.<timestamp>` 或使用现有 atomic write 模式。

### 9.4 安装包回滚

实现阶段覆盖安装前必须：

1. 备份 `/Applications/Stype.app`。
2. 记录当前安装版 binary hash。
3. 覆盖新版本。
4. 如果 smoke 失败，恢复旧 App 并重新打开。

参考检查：

```bash
npm run check:installed-bundle -- --require-match
```

### 9.5 交互回滚

如果用户认为新 UI 干扰：

- Settings 中关闭推荐。
- 清空粘贴上次结果快捷键。
- 关闭 Snippets 总开关。
- 关闭风格记忆。
- 翻译目标语言置空或禁用翻译听写快捷键。

所有关闭行为应立即生效，不要求重启。

## 10. 执行阶段

### Phase A: SPEC 与回滚护栏

目标：把当前 SPEC、风险和回滚点固定下来。

任务：

- [ ] 用户确认本 SPEC 的范围和 Done When。
- [ ] 生成 `/goal` 执行文档前再次检查 git 状态。
- [ ] 记录当前备份 tag 与恢复路径。

验收：

- [ ] SPEC 文档通过内部评审。
- [ ] `git diff --check` 通过。

### Phase B: P0 可复用结果

目标：先完成最直接的复用价值。

任务：

- [ ] 增加“粘贴上次结果”快捷键和设置入口。
- [ ] History 增加“重新插入”。
- [ ] History 增加“重写并插入”，保留“重写并复制”。
- [ ] 统一 `inserted / pasteSent / copiedFallback / failed` 状态反馈。

验收：

- [ ] 不启动 ASR/LLM 时，粘贴上次结果可插入。
- [ ] History 重新插入不修改原记录。
- [ ] 重写并插入失败时不覆盖 History，降级提示清晰。

### Phase C: P1 独立翻译听写

目标：把翻译从“修饰标记”升级为独立听写意图。

任务：

- [x] 翻译听写快捷键按下即启动录音，松开结束。
- [x] 胶囊显示目标语言。
- [x] 未设置目标语言时给明确提示。
- [x] 翻译模式跳过专家包、场景识别和风格记忆。

验收：

- [x] 普通听写路径不变。
- [x] 翻译听写 History 中 `rawTranscript` 为 ASR 原文，`finalText` 为目标语言文本。

### Phase D: P2 Snippets

目标：完成本地片段的最小可用闭环。

任务：

- [x] 增加 Snippet schema 和独立 `snippets.json` persistence。
- [x] 增加 Snippets 页面。
- [x] 增加本地触发器命令与页面测试入口。
- [x] 支持需要确认的片段标记；匹配结果返回 `requiresConfirmation`。
- [x] P2.1：接入听写完成后的自动检测、确认浮层、展开/取消与 Snippets 总开关。

验收：

- [x] 创建、编辑、启用/禁用、删除片段正常。
- [x] 页面测试可命中触发词，并可手动插入命中片段或当前片段内容。
- [x] 未命中时普通听写不受影响；当前 P2 未接入普通听写主链路。
- [x] P2.1 验收：听写后命中片段时，短且安全的片段可直接展开；长片段或标记确认的片段弹出确认。

### Phase E: P2.5 深度推荐

目标：把 History、Snippets、翻译和风格记忆串成可见建议，而不是黑箱自动化。

任务：

- [x] 增加 `RecommendationCandidate` 类型。
- [x] 生成 `createSnippet`、`styleMemory`、`translationTarget`、`reuseLastResult` 四类低风险建议。
- [x] 在 History 顶部展示建议，并支持 `createSnippet` 进入 Snippets 草稿预填。
- [x] 支持采用、编辑后采用、忽略、不再推荐此类。
- [x] P2.5 扩展：在 Translation 页面和“我的表达习惯”面板展示同一推荐系统；翻译建议只引导用户选择目标语言，不自动保存；表达习惯建议只生成可编辑草稿。

验收：

- [x] 推荐生成不影响听写速度：只在前端页面加载后根据已有 History/Snippets/Settings 快照生成，不进入 ASR/LLM/插入热路径。
- [x] 推荐只保存安全摘要，不保存完整私密正文：候选证据只保留计数、时间窗口、App 名和来源类型；忽略状态只写入本机 localStorage。
- [x] 用户不确认时，不写入 Snippet 或风格记忆；`createSnippet` 只预填草稿，仍需用户手动保存。
- [x] P2.5 扩展验收：Translation 页面和“我的表达习惯”面板出现相同推荐能力。

### Phase F: P3 可控风格记忆

目标：让跨会话风格记忆成为用户可见、可编辑、可关闭的个性化摘要。

任务：

- [x] 增加 StyleMemoryProfile。
- [x] 增加“我的表达习惯”面板。
- [x] 用户确认后写入风格记忆摘要。
- [x] 润色路径只注入短摘要。

验收：

- [x] Raw、翻译听写、Snippets 不使用风格记忆。
- [x] 用户关闭风格记忆后下一次润色不再注入。
- [x] 用户能清空或编辑已保存摘要。

## 11. Done When

本 SPEC 被认为完成，当且仅当：

1. 文档包含清晰的目标、非目标、系统分层、数据模型、深度推荐、安全回滚、执行阶段和验收标准。
2. 每个功能都能对应到页面入口、用户流程、反馈状态和回滚方式。
3. 深度推荐明确为“建议而非自动执行”，并包含来源、展示、采用/忽略、隐私边界。
4. 安全回滚覆盖 git、功能开关、数据、安装包和交互五个层级。
5. 文档不改变 Phase 23 的核心业务逻辑，只重排和补足可执行结构。
6. `git diff --check` 对本文档通过。
7. 内部评审确认本文档可继续编译为 `/goal` 执行文档。

## 12. 验证计划

### 文档验证

```bash
git diff --check -- docs/superpowers/specs/2026-06-05-stype-reusable-input-layer-spec.zh-CN.md
```

检查点：

- 是否只新增 SPEC 文档。
- 是否保留原始 Phase 23 的业务意图。
- 是否明确 P0/P1/P2/P3 执行顺序。
- 是否包含深度推荐和安全回滚。

### 模拟测试

| 场景 | 输入 | 预期 |
|---|---|---|
| 无历史时粘贴上次结果 | 用户按快捷键 | 提示没有可粘贴结果 |
| 有历史时粘贴上次结果 | 最近成功记录存在 | 直接插入或剪贴板兜底 |
| 重写并插入失败 | LLM 不可用 | 原 History 不变，提示失败或复制兜底 |
| 推荐创建 Snippet | 多次复用相似文本 | 展示建议，不自动保存 |
| 风格记忆建议 | 多次同类润色偏好 | 展示摘要，用户确认后写入 |
| 关闭推荐 | recommendations disabled | 不生成新推荐，普通听写不变 |
| 回滚安装包 | 新版本 smoke 失败 | 恢复旧 `/Applications/Stype.app` |

## 13. 风险边界

- 深度推荐如果过早自动执行，会破坏用户信任；必须先建议、再确认。
- 风格记忆如果保存完整原文，会带来隐私风险；只能保存短摘要和安全证据。
- Snippets 如果触发词太短，容易误展开；短触发词默认需要确认。
- 翻译听写如果和普通听写热键语义混淆，会导致误操作；UI 文案必须明确“翻译听写”。
- 所有新能力都不能让普通 Raw 听写多一步确认或等待。

## 14. 下一步

经用户确认后，将本 SPEC 编译为 `/goal` 执行文档，建议输出：

- `docs/superpowers/goals/2026-06-05-stype-reusable-input-layer.goal.md`
- 如进入实现，再按 Phase B -> Phase C -> Phase D -> Phase E -> Phase F 推进。

## 15. 内部评审与模拟测试记录

本节是文档级评审记录，不代表产品代码已经实现。

### 15.1 内部评审

| 检查项 | 结论 | 说明 |
|---|---|---|
| 原始业务逻辑保真 | 通过 | 保留 Phase 23 的五个能力、页面入口、用户流程和反馈语义，没有改变核心产品意图。 |
| SPEC 结构完整性 | 通过 | 已包含背景、目标、非目标、系统分层、模块、数据模型、执行阶段、Done When 和验证计划。 |
| 深度推荐可执行性 | 通过 | 已定义推荐来源、展示位置、交互动作、门禁和 `RecommendationCandidate` 建议模型。 |
| 安全回滚完整性 | 通过 | 已覆盖 git、功能开关、数据、安装包和交互五个层级。 |
| 默认听写速度保护 | 通过 | 明确普通 Raw 听写不等待推荐、Snippets、风格记忆或翻译配置。 |
| 隐私边界 | 通过 | 明确推荐证据只保存安全摘要，不保存完整私密正文、prompt 或 provider key。 |
| `/goal` 可编译性 | 条件通过 | 结构已满足编译条件；仍需用户确认本 SPEC 范围后再生成正式 goal 文档。 |

### 15.2 模拟测试

| 模拟场景 | 文档级结果 | 评审说明 |
|---|---|---|
| 无历史时粘贴上次结果 | 通过 | 已规定提示“还没有可粘贴的上次结果”，不启动 ASR/LLM。 |
| 有历史时粘贴上次结果 | 通过 | 已规定读取最近成功结果并复用插入/剪贴板兜底链路。 |
| History 重写并插入失败 | 通过 | 已规定不覆盖原 History，失败时提示或复制兜底。 |
| 多次复用相似文本后推荐 Snippet | 通过 | 已规定只展示建议，用户确认后才进入 Snippet 编辑与保存。 |
| 风格记忆建议 | 通过 | 已规定只展示安全摘要，用户确认后才写入 StyleMemoryProfile。 |
| 关闭推荐 | 通过 | 已规定关闭后不生成新推荐，普通听写路径不变。 |
| 新版本 smoke 失败 | 通过 | 已规定覆盖安装前备份 `/Applications/Stype.app`，失败时恢复旧 App。 |

### 15.3 当前限制

- 本轮只完成 SPEC 文档整理，没有实现代码。
- `docs/superpowers/goals/2026-06-05-stype-reusable-input-layer.goal.md` 尚未生成；建议等用户确认本 SPEC 后再编译。
- 后续实现仍需跑真实前端门禁、Rust/TS 测试和 Notes/TextEdit smoke。
