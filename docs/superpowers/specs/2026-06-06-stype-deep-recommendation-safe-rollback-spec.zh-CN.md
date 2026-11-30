# Stype 深度推荐与安全回滚 SPEC 执行目标

**日期:** 2026-06-06
**最近整理:** 2026-06-07
**状态:** 可执行 SPEC v1.1，文档级已收口，可进入 `/goal` 分模式执行
**来源:** 基于备份中的 v0.5 AGI Input Layer 计划、目标文档、`architecture.md`、`task_plan.md`、`findings.md` 重新整理
**目标版本:** Stype 后续 Smart Input Layer 增强
**执行模式:** 可编译为 Codex `/goal` 长任务

## 0. 文档边界

本文件的任务是把原始“优化调整文档”整理成工程可执行的 SPEC，不直接修改运行时代码，也不替原始计划新增业务方向。

本文件允许做的事：

- 重排原始意图，让目标、范围、非目标、分期、验收和回滚关系更清楚。
- 把“深度推荐”定义成可验证、可关闭、可回滚的本地增强能力。
- 把“安全回滚”拆成 UI、行为、数据、代码、安装五层。
- 输出可交给 `/goal` 执行的目标结构和验证链路。

本文件不允许做的事：

- 不改变 Stype 默认听写、ASR、LLM polish、插入、History、StylePack 的核心业务逻辑。
- 不把建议性能力改成默认自动执行。
- 不把文档评审结果伪装成真实代码已实现。
- 不跳过真实源码仓库中的构建、测试、浏览器 smoke 和真人验证。

### 0.1 本轮整理任务的完成定义

本轮用户请求的修改范围是“只对优化调整文档的逻辑架构进行整理”，因此本轮 SPEC 整理完成不等同于运行时代码全部完成。

本轮文档任务完成，需要同时满足：

- 原始业务逻辑没有被改写，只被重排为目标、非目标、系统分层、验收和回滚。
- 深度推荐被定义为可解释、可关闭、可忽略、可回滚的本地增强能力。
- 安全回滚覆盖 UI、行为、数据、代码、安装五个层级。
- 对应 `/goal` 文档能区分“文档整理模式”和“工程实现模式”，避免在备份目录或文档目录误报运行时代码完成。
- `task_plan.md` 与 `findings.md` 记录本轮文档收口状态和剩余真人验证风险。

### 0.2 两种执行模式

| 模式 | 触发条件 | 允许动作 | 禁止动作 | 完成信号 |
|---|---|---|---|---|
| 文档整理模式 | 用户限定只整理 SPEC、计划或目标文档 | 读取原计划、重排结构、补验收、补回滚、补评审 | 修改运行时代码、声称安装版已验证 | SPEC、`/goal`、评审、`task_plan`、`findings` 同步完成并通过文档级验证 |
| 工程实现模式 | 用户明确要求进入代码实现，且已定位真实源码仓库 | 备份、实现、测试、覆盖安装、浏览器 smoke、真人 smoke 准备 | 跳过备份、跳过门禁、让推荐进入听写热路径 | 自动门禁通过；真人 smoke 结果按 runbook 填写；必要时安装版 hash 对齐 |

### 0.3 来源一致性核对

本 SPEC 已和真实源码仓库中的原始 v0.5 AGI Input Layer 计划做只读交叉核对。原计划的核心边界被保留为本 SPEC 的不可变约束：

- 默认路径极速：推荐和智能增强不得阻塞热键、录音、ASR、LLM polish 或插入。
- 智能后台跟随：推荐只能在结果后、页面打开后或空闲时构建。
- 风格包一等公民：新能力继续以 `StylePack.id` 为主轴，兼容自定义和导入风格包。
- 原文可追溯：`rawTranscript` 保留 ASR 原始结果，不被推荐、纠错、风格包或 LLM 覆盖。
- 可解释与可撤回：Result Card、History 和推荐理由只展示安全摘要，不展示完整 prompt、key 或私密正文。
- 隐私显性：上下文、历史、片段、表达习惯和专家包建议都必须能说明使用了什么证据，以及如何关闭或撤回。

当前文档目录与真实源码仓库的同名 SPEC / `/goal` 文档 SHA256 已核对一致；专家评审报告因目录边界描述不同而保留各自版本。

## 1. 目标

把现有“优化调整计划”整理成一份可直接工程落地的 SPEC：在不改变原始业务逻辑的前提下，补齐 **深度推荐** 和 **安全回滚** 两个执行层目标。

完成后，工程执行者必须能清楚知道：

- 哪些推荐可以做，哪些不能做。
- 推荐什么时候出现，什么时候必须安静。
- 推荐依赖哪些本地证据，不能依赖哪些隐私或猜测。
- 任一阶段出问题时，如何关闭、降级或回滚。
- 哪些命令、文档和真人验证能证明目标达成。

## 2. 原始业务逻辑不可变

本 SPEC 只整理和补强执行结构，不改变原始 Stype 方向：

- 默认输入路径必须保持极速，热键、录音、ASR、插入不能因为推荐系统变慢。
- 智能增强只能后台跟随、结果后提示，或由用户主动开启。
- `StylePack.id` 是风格包和专家包主轴，不能退回只认 `raw/light/structured/formal`。
- `rawTranscript` 永远保留 ASR 原始结果，不被纠错、风格包、推荐或 LLM 覆盖。
- Result Card、History、推荐理由不得展示完整 prompt、API key、Keychain 值或用户隐私正文。
- 用户确认前，不把推荐写成长期规则；自动学习不能黑箱发生。
- 不做账号、云同步、公开 Marketplace、bundle id 迁移、Keychain service 迁移。

## 3. 问题定义

原计划已经有 Result Card、History、风格包身份、Context chips、复写、片段、翻译、表达习惯等方向，但存在三个执行风险：

1. **推荐散落:** History、片段、翻译、表达习惯各自有入口，但缺少统一推荐合同，容易变成 UI 上的功能堆叠。
2. **热路径风险:** 如果推荐逻辑进入听写主链路，会损害用户最在意的识别和插入速度。
3. **回滚不足:** 新增 schema、偏好开关、推荐缓存和专家包规则后，如果用户觉得效果不好，需要可关闭、可降级、可恢复。

## 4. 需求追踪矩阵

| 原始需求 | SPEC 固化方式 | 对应验收 | 回滚/风险控制 |
|---|---|---|---|
| 深度推荐要更聪明，但不能影响速度 | 推荐只在结果后、页面打开后或空闲时构建 | 普通听写关闭推荐后不出现额外 UI；构建测试通过 | 推荐总开关默认可关闭；不得进入热路径 |
| 用户要能选择，不要被自动学习绑架 | 所有推荐必须可 dismiss，推荐类型可 ignore | ignore 后同类推荐不再频繁出现 | 不经确认不写长期规则 |
| 推荐要基于真实使用证据 | 明确本地证据范围：History snapshot、偏好、片段、专家包规则、安全计数 | 推荐 reason 可解释，且不展示隐私正文 | 不读取完整历史正文做隐式画像 |
| 支持片段、翻译、表达习惯、专家包建议 | 推荐类型覆盖六类：复用上次结果、历史重新插入、片段、翻译目标、表达习惯、专家包建议 | 各页面或入口能看到对应建议 | 每类推荐均有默认行为和关闭规则 |
| 出问题时必须能安全回滚 | 五层回滚：UI、行为、数据、代码、安装 | 文档列出恢复步骤，旧数据可读 | 新字段 optional，旧 ZIP/JSON 不丢字段 |
| 目标模式可执行 | 输出对应 `/goal` 文档 | `/goal` 文档包含 goal/context/constraints/done_when/workflow/verification/output_contract | 执行前必须确认真实源码仓库和备份 |

### 4.1 SPEC 执行目标树

本 SPEC 的逻辑从“用户价值”向下拆到“工程验收”，后续 `/goal` 执行不能跳层。

```mermaid
flowchart TD
  A["用户价值: 更聪明但不打扰的输入助手"] --> B["不可变边界: 极速默认路径 + 用户确认 + 隐私安全"]
  B --> C["能力合同: 推荐候选字段 + 六类推荐 + dismiss/ignore"]
  C --> D["落地点: History / Snippets / Translation / StyleMemory / Expert Pack"]
  D --> E["回滚合同: UI关闭 / 行为降级 / 数据兼容 / 代码回滚 / 安装回滚"]
  E --> F["验收合同: 文档级验证 / 自动门禁 / 浏览器smoke / 真人smoke"]
```

执行顺序：

1. 先判断当前任务是**文档整理模式**还是**工程实现模式**。
2. 文档整理模式只验收结构、追踪矩阵、回滚手册、评审记录和文档级命令。
3. 工程实现模式必须先备份，再实现推荐合同，再接页面落点，最后跑自动门禁和真人 smoke。
4. 任一阶段发现推荐影响默认听写速度，优先关闭或降级推荐，不允许把推荐逻辑前移到热路径。
5. 任一阶段发现旧数据、旧 ZIP 或安装版不可恢复，本阶段不得宣布完成。

### 4.2 深度推荐的决策边界

深度推荐不是“多弹几个卡片”，而是一个可解释的本地决策层。每条推荐都必须回答四个问题：

| 问题 | 合格答案 | 不合格答案 |
|---|---|---|
| 为什么推荐 | 基于本地计数、最近使用、用户显式设置或当前页面状态 | “AI 觉得适合” |
| 接受后做什么 | 打开页面、生成草稿、重新插入、复制或保存用户确认数据 | 悄悄修改长期规则 |
| 是否影响听写速度 | 不影响；结果后或页面内构建 | 录音前先判断 |
| 如何撤销 | dismiss、ignore kind、关闭总开关或恢复旧数据 | 只能重装或清空全部配置 |

## 5. 推荐系统范围

### 5.1 本轮允许的推荐类型

| 推荐类型 | 出现场景 | 本地证据 | 用户收益 | 默认行为 |
|---|---|---|---|---|
| 复用上次结果 | History 或 Result Card 后 | 最近一次成功输出 | 快速重新插入 | 建议，不自动 |
| 历史重新插入 | History 详情页 | 用户显式选中的历史记录 | 不重新录音，复用旧结果 | 用户点击后执行 |
| 创建片段 | 重复输入相似文本后 | History 中短期重复 final text 或用户手动草稿 | 把常用话术变成 Snippet | 建议，不自动 |
| 翻译目标 | 用户多次进入翻译或含明确语言意图 | 翻译模式设置、目标语言偏好、明确触发词 | 快速进入听写翻译 | 建议，不自动 |
| 表达习惯 | History 有足够数量、用户主动打开表达习惯页 | 计数、App、风格包类别，不保存原文 | 形成可编辑风格记忆草稿 | 关闭，用户主动生成 |
| 专家包建议 | 用户开启场景识别建议模式 | App 场景规则、ASR 触发词、排除词、置信度 | 提示更适合的专家包 | 默认关闭 |

### 5.2 本轮禁止的推荐类型

- 不在普通听写前调用 LLM 判断推荐。
- 不读取完整历史正文做隐式画像。
- 不把用户没有确认过的推荐写入长期风格记忆、片段或专家包规则。
- 不在安全输入、密码框、权限异常、插入失败未解释时弹出复杂推荐。
- 不把“建议”展示成“已完成自动优化”。

## 6. 推荐架构

```mermaid
flowchart LR
  A["Dictation Fast Core"] --> B["Insert / Fallback"]
  B --> C["History Snapshot"]
  C --> D["Recommendation Builder"]
  D --> E{"Local Evidence Only"}
  E --> F["History Strip"]
  E --> G["History Reinsert"]
  E --> H["Snippets Draft"]
  E --> I["Translation Prompt"]
  E --> J["Style Memory Draft"]
  E --> L["Expert Pack Suggestion"]
  F --> K["Accept / Edit / Dismiss / Ignore Kind"]
  G --> K
  H --> K
  I --> K
  J --> K
  L --> K
```

架构规则：

- `RecommendationBuilder` 只消费已完成会话、偏好、片段、专家包规则和安全计数。
- 推荐构建发生在结果后、页面打开后或空闲时，不进入 `start_session -> asr final -> insert` 热路径。
- 推荐候选必须包含 `id/kind/title/reasonSummary/sourceEvidence/confidence/suggestedAction/safetySummary`。
- 推荐 action 只能是打开页面、生成草稿、重新插入、复制、保存用户确认后的规则。
- 所有推荐必须能被 dismiss；按类型 ignore 后，不再频繁出现同类推荐。

### 6.1 推荐候选字段合同

| 字段 | 含义 | 约束 |
|---|---|---|
| `id` | 单条推荐唯一标识 | 必须稳定，可用于 dismiss |
| `kind` | 推荐类型 | 只能来自允许列表 |
| `title` | 用户看到的短标题 | 不包含隐私正文 |
| `reasonSummary` | 推荐理由摘要 | 必须能解释触发证据，避免黑箱说法 |
| `sourceEvidence` | 本地证据摘要 | 只保存计数、时间窗口、App 和来源类型，不展示完整正文 |
| `confidence` | 置信度 | 用于排序或建议/自动边界，不单独决定长期写入 |
| `suggestedAction` | 用户接受后的动作说明 | 只能打开页面、生成草稿、复制、重新插入或保存用户确认数据 |
| `safetySummary` | 安全说明 | 标明是否读取原文、是否写入长期数据、是否可撤销 |

### 6.2 证据分层

推荐系统只能使用三类证据：

- **即时安全证据:** 当前完成会话的结果摘要、模式、App、目标语言、StylePack.id。
- **本地聚合证据:** 计数、最近使用时间、重复频次、用户已确认的片段/规则，不做完整正文画像。
- **显式配置证据:** 用户配置的片段、专家包触发词、场景识别三态、忽略类型。

推荐系统禁止使用：

- API key、Keychain 值、完整 prompt、完整 LLM response。
- 未经用户确认的长期画像。
- 密码框、安全输入或权限异常时的上下文。

### 6.3 推荐决策流程

推荐构建采用确定性本地分流，不引入 LLM 路由。

```text
输入: 已完成会话摘要、当前页面、用户偏好、片段列表、翻译设置、风格记忆状态、专家包场景规则

1. 如果推荐总开关关闭，返回空列表。
2. 如果当前处于安全输入、权限异常或插入失败未解释状态，返回空列表或只显示恢复类提示。
3. 根据当前页面选择候选生成器：
   - History: 复用上次结果、历史重新插入、创建片段、翻译目标、表达习惯。
   - Snippets: 从推荐草稿进入编辑，不自动保存。
   - Translation: 只提示目标语言或翻译入口，不自动执行翻译。
   - StyleMemory: 只生成可编辑草稿，不写入 runtime。
   - Expert Pack: 仅在场景识别建议/自动模式开启后生成候选。
4. 过滤 dismissed candidate 和 ignored kind。
5. 过滤会泄露完整正文、完整 prompt、API key 或 Keychain 值的候选。
6. 按 confidence、安全性和用户最近操作排序。
7. 返回少量候选；UI 必须提供接受、编辑、忽略或关闭入口。
```

工程约束：

- 候选生成函数必须可以用纯数据 fixture 测试。
- 推荐排序不能成为功能正确性的唯一依据；被忽略的类型必须完全消失。
- 任何候选如果需要写入长期数据，必须先转成用户可编辑草稿。
- 专业类推荐可以更积极，但只在用户开启对应模式后生效。

## 7. 安全回滚架构

### 7.1 回滚层级

| 层级 | 方式 | 适用问题 | 验收 |
|---|---|---|---|
| UI 关闭 | 偏好开关关闭推荐、场景识别、表达习惯、片段后检测 | 用户觉得打扰或没效果 | 关闭后不再出现对应推荐 |
| 行为降级 | 自动改建议，建议改关闭 | 场景误判、专家包误触发 | 不影响普通听写 |
| 数据回滚 | 新字段 optional，旧版本忽略；迁移前备份 JSON | schema 或导入导出异常 | 旧数据可读，新数据不破坏旧字段 |
| 代码回滚 | 只 revert 本功能相关 commits | 构建或测试失败 | Git diff 可定位，无夹带改动 |
| 安装回滚 | 覆盖安装前备份 `/Applications/Stype.app` | 本机新版本不可用 | 恢复旧 app 后能启动 |

### 7.2 数据安全规则

- `preferences.json` 新字段必须有默认值，默认关闭或建议，不默认自动。
- `history.json` 新字段必须 optional，旧记录缺字段不能崩。
- `style-packs.json`、`snippets.json`、`style-memory.json` 写入前使用临时文件和原子替换。
- 导入旧 ZIP 时补默认空字段，不丢旧字段。
- 导出新 ZIP 时 manifest 标记 schema 版本，并保留向后兼容说明。

### 7.3 回滚操作手册

执行实现前，必须在报告中写清楚以下恢复路径：

| 场景 | 首选恢复 | 工程恢复 | 验收 |
|---|---|---|---|
| 用户觉得推荐打扰 | 关闭推荐总开关 | 设置推荐偏好为 disabled | 刷新后不再显示推荐 |
| 专家包误触发 | 场景识别从自动改建议或关闭 | 重置对应专家包触发规则 | 普通听写不再强制套专家包 |
| 新字段导致旧数据异常 | 使用备份 JSON 恢复 | 用迁移前备份覆盖对应数据文件 | App 可启动，旧数据可读 |
| 新代码构建失败 | 不覆盖安装 | revert 本功能相关 diff | 构建恢复通过 |
| 新 app 不可用 | 恢复旧 `/Applications/Stype.app` | 从 app backup 复制回 Applications | Stype 可启动，bundle 校验通过 |

### 7.4 回滚门禁

进入工程实现模式后，每个阶段结束都要回答以下问题；任一答案为否，就不能进入下一阶段。

| 门禁 | 必须为真 | 失败处理 |
|---|---|---|
| 热路径门禁 | 普通听写不需要等待推荐系统 | 将推荐构建移回结果后或页面内 |
| 隐私门禁 | 推荐理由不展示完整正文、prompt、key 或模型响应 | 删除候选或改为安全摘要 |
| 选择权门禁 | 用户能关闭总开关、忽略类型、撤销草稿 | 补偏好开关和 ignore/dismiss |
| 数据兼容门禁 | 旧 JSON / 旧 ZIP 缺新字段仍可读 | 新字段改 optional 或加迁移默认值 |
| 安装回滚门禁 | 覆盖安装前已有可恢复 app 备份 | 暂停覆盖安装，先补备份 |

## 8. 相关模块

执行者需要先读这些文件；若目标仓库路径不同，用 `rg --files` 定位同名模块：

- `architecture.md`
- `task_plan.md`
- `findings.md`
- `docs/superpowers/plans/2026-05-18-stype-agi-input-layer-v05.md`
- `docs/superpowers/goals/2026-05-18-stype-agi-input-layer-v05.goal.md`
- `openless-all/app/src-tauri/src/types.rs`
- `openless-all/app/src-tauri/src/persistence.rs`
- `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- `openless-all/app/src-tauri/src/coordinator.rs`
- `openless-all/app/src-tauri/src/commands.rs`
- `openless-all/app/src/lib/types.ts`
- `openless-all/app/src/lib/ipc.ts`
- `openless-all/app/src/lib/recommendations.ts`
- `openless-all/app/src/pages/History.tsx`
- `openless-all/app/src/pages/Snippets.tsx`
- `openless-all/app/src/pages/Translation.tsx`
- `openless-all/app/src/pages/StyleMemory.tsx`
- `openless-all/app/src/components/FloatingShell.tsx`
- `openless-all/app/src/i18n/zh-CN.ts`

## 9. 实施分期

### Phase 0: 基线与备份

目标：确认当前工作区、数据文件、安装包和文档状态，建立可回滚点。

验收：

- `git status --short --branch` 已记录。
- 已生成 Git bundle、tracked patch、untracked archive、SHA256 校验。
- 如要覆盖安装，已备份 `/Applications/Stype.app`。
- 备份恢复命令写入报告。

### Phase 1: 推荐合同

目标：建立统一 `RecommendationCandidate` 类型、推荐偏好和过滤规则。

验收：

- 候选类型包含 `reuseLastResult/createSnippet/translationTarget/styleMemory/historyReinsert/expertPackSuggestion`。
- 每个候选都有可解释 reason、confidence、dismiss/ignore 行为。
- 默认不调用 LLM，不读取隐私正文，不阻塞听写。

### Phase 2: 深度推荐落点

目标：把推荐落到 History、Snippets、Translation、StyleMemory 和专家包建议入口。

验收：

- History 可显示复用上次结果、历史重新插入、片段、翻译、表达习惯相关建议。
- Snippets 可从建议生成草稿，但保存必须用户确认。
- Translation 可提示目标语言或翻译模式入口，但不自动翻译。
- StyleMemory 只用安全证据生成可编辑草稿，不保存原文。
- 专家包建议只在用户开启场景识别建议/自动模式后出现。

### Phase 3: 安全回滚

目标：让用户和工程师都能快速撤销推荐系统影响。

验收：

- 所有新增推荐有总开关或分项开关。
- 场景识别支持关闭、建议、自动三态。
- 新字段 optional，旧 JSON / ZIP 可导入。
- 新数据导出再导入不丢字段。
- 文档列出关闭和恢复步骤。

### Phase 4: 验证与上线前审查

目标：证明推荐有效、速度不受影响、回滚可用。

验收：

- 自动验证命令通过或显性记录阻塞。
- 浏览器 smoke 确认关键 UI 可见、文案不拥挤、不误导。
- 模拟测试覆盖“推荐出现、推荐被忽略、开关关闭、旧数据导入、回滚恢复”。
- findings/task_plan 同步更新当前状态。

## 10. 验证计划

### 10.1 文档级验证

在当前文档目录运行：

```bash
rg -n "T[B]D|TO[D]O|to[d]o|待[定]|占[位]|implement[ ]later|fill[ ]in|Similar[ ]to|适[当]|后续再[说]" docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md
git diff --check -- docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
```

验收：

- 无保留词命中。
- whitespace 检查通过。
- `/goal` 文档包含 `goal/context/constraints/done_when/workflow/verification_loop/execution_rules/output_contract` 八个核心 block。

### 10.2 自动验证

在 `openless-all/app` 运行：

```bash
npm run check:i18n-visible-copy
npm run build
git diff --check
cargo fmt --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml recommendation -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml snippet -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml style_memory -- --nocapture
```

若某条命令不存在，必须在报告中记录：

- 实际命令。
- 失败原因。
- 是否阻塞上线。
- 替代验证。

### 10.3 模拟测试

| 用例 | 输入 | 期望 |
|---|---|---|
| 普通听写 | 推荐总开关关闭 | 不出现推荐，不影响插入 |
| 重复短句 | 最近多次 final text 相似 | 建议创建片段 |
| 翻译意图 | 口述包含“翻译成英文”且翻译页可用 | 建议进入翻译设置或听写翻译 |
| 表达习惯 | 历史数量足够，用户打开表达习惯页 | 生成可编辑草稿，不包含原文 |
| 专家包 | 用户开启建议模式，App + ASR 触发词高置信 | 建议专家包，不默认强制 |
| 回滚 | 关闭推荐总开关后再次听写 | 推荐消失，普通听写可用 |
| 旧数据 | 导入旧 style/snippet ZIP | 补默认字段，不丢旧字段 |

### 10.4 内部评审模拟

文档级评审不模拟真人语音结果，只模拟“文档是否足以指导工程执行”。评审者按以下清单打勾：

| 评审项 | 通过标准 |
|---|---|
| 目标可执行 | 工程师能从 SPEC 推导出文件、模块、测试和交付物 |
| 业务逻辑未变 | 没有把默认普通听写改成推荐驱动或自动学习驱动 |
| 推荐可验证 | 每类推荐都有证据、默认行为、关闭方式和模拟用例 |
| 回滚可操作 | UI、行为、数据、代码、安装五层都有恢复路径 |
| 风险显性 | 文档明确区分“文档完成”“工程实现完成”“真人 smoke 完成” |
| 反对意见存在 | 至少一位专家提出风险预警，避免结论被写得过满 |

## 11. Done When

本 SPEC 被视为完成，需要同时满足：

- 本文件存在，并清楚说明目标、非目标、推荐范围、回滚层级、实施分期和验证计划。
- 对应 `/goal` 文档存在，可直接指导工程执行。
- 内部评审确认没有改变原始核心业务逻辑。
- 需求追踪矩阵能把原始需求映射到 SPEC 章节、验收和回滚控制。
- 模拟测试表覆盖深度推荐和安全回滚。
- 文档级验证命令通过，或在评审报告中显性记录阻塞原因。
- 后续工程执行时，能用本 SPEC 明确判断“做完”或“未做完”。
- SPEC v1.1 的执行目标树、推荐决策流程、回滚门禁和内部评审模拟均已写入。

## 12. 内部评审结论

### Senior Full-Stack Engineer

通过。SPEC 把推荐限定在本地证据和结果后处理，避免进入听写热路径。需要特别注意：推荐相关测试不能只测 UI 出现，还要测关闭后完全不影响插入。

### System Architect

通过。推荐系统被定义为 `History Snapshot` 之后的独立层，符合原架构的 Coordinator 主链路边界。建议工程实现时优先新增小型纯函数模块，不要继续膨胀 `dictation.rs`。

### Senior UI/UX Designer

通过但有风险预警。推荐必须“少而准”，不能把 Stype 变成满屏卡片。每个推荐都要能一句话解释、一个动作接受、一个动作忽略。

### AGI System Expert

通过。该 SPEC 没把“深度推荐”误解为黑箱 Agent，而是先做可审计、可关闭、可回滚的智能输入层，这是更稳的路线。反对意见：不要把这一阶段宣传成全自动 AGI，准确叫法应是 Smart Input Layer 增强。
