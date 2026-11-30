# Stype 深度推荐与安全回滚 SPEC 审查记录

**日期:** 2026-06-06
**最近复核:** 2026-06-07
**范围:** `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md` 与对应 `/goal` 文档
**结论:** 通过文档级内部评审。该 SPEC 保留原始 Stype 业务逻辑，把深度推荐限定为本地证据驱动、结果后或页面内触发，并为关闭、降级、数据兼容和安装回滚建立了明确执行边界。

**本轮二次收口:** 已补强文档边界、需求追踪矩阵、推荐候选字段合同、证据分层、回滚操作手册、文档级验证命令和 `/goal` 防误执行边界。

**本轮三次收口:** 已补充“文档整理模式 / 工程实现模式”分层。用户只要求整理 SPEC 时，完成条件是文档结构、追踪矩阵、回滚手册、评审记录和文档级验证；只有用户明确进入工程实现并完成备份后，才进入运行时代码、安装版和真人 smoke 验收。

**本轮四次收口:** 已把推荐合同对齐到当前工程字段：`reasonSummary/sourceEvidence/suggestedAction/safetySummary`，并把 `historyReinsert` 纳入推荐类型，避免后续 `/goal` 按旧抽象字段重复实现。

**本轮五次收口:** 已升级为 SPEC v1.1：新增执行目标树、推荐决策流程、回滚门禁和内部评审模拟；`/goal` 文档同步加入 `Checkpoint -1` 任务模式判断，明确文档整理模式不要求浏览器 smoke、安装版 hash 或真人 smoke，工程实现模式才进入这些验收。

**真实仓库同步:** 本报告最初在备份/文档目录中生成，现已同步到真实 Stype 源码仓库。后续工程执行、`task_plan.md`、`findings.md` 和运行时代码验证均以真实源码仓库为准。

## 1. 结构检查

| 检查项 | 结果 | 说明 |
|---|---|---|
| 目标清晰 | 通过 | 明确产出是可执行 SPEC 与 `/goal` 文档。 |
| 非目标清晰 | 通过 | 不做云同步、公开 Marketplace、bundle id / Keychain 迁移。 |
| 原始逻辑保留 | 通过 | 保留默认极速、风格包优先、rawTranscript 不覆盖、隐私显性。 |
| 深度推荐可落地 | 通过 | 推荐类型、证据、默认行为、禁止项和 UI 落点已列明。 |
| 安全回滚可落地 | 通过 | 覆盖 UI 关闭、行为降级、数据回滚、代码回滚、安装回滚。 |
| `/goal` 可执行 | 通过 | 包含 goal/context/constraints/done_when/workflow/verification/output contract。 |
| 文档边界明确 | 通过 | 明确如果在备份目录运行，只能做 SPEC/GOAL 收口；进入真实源码仓库后才允许代码实现。 |
| 执行模式分层 | 通过 | 文档整理模式和工程实现模式已拆开，避免把文档通过误报为运行时代码通过。 |
| 需求可追踪 | 通过 | 原始需求已映射到 SPEC 固化方式、验收和回滚控制。 |
| 回滚可操作 | 通过 | 已列出用户关闭、专家包降级、JSON 恢复、代码回滚和 app 恢复路径。 |
| 字段合同一致 | 通过 | SPEC 与 `/goal` 已使用当前工程里的 `RecommendationCandidate` 字段和六类 `RecommendationKind`。 |
| 执行目标树 | 通过 | 已从用户价值拆到能力合同、落地点、回滚合同和验收合同，后续执行不能跳层。 |
| 推荐决策流程 | 通过 | 已明确本地确定性候选生成，不引入 LLM 路由，不进入听写热路径。 |
| 回滚门禁 | 通过 | 已把热路径、隐私、选择权、数据兼容和安装回滚设为阶段门禁。 |

## 2. 专家意见

### Senior Full-Stack Engineer

通过。推荐被定义为热路径之后的纯增强层，符合速度目标。执行时要优先写推荐纯函数测试，避免 UI 看起来有推荐但关闭后仍有副作用。新增的推荐候选字段合同能让实现者避免每个页面各自发明推荐结构。

### System Architect

通过。SPEC 没把推荐塞进 Coordinator 主链路，而是放在 History Snapshot 之后，这符合现有架构边界。建议实现时坚持小模块，避免继续扩大 `dictation.rs`。`/goal` 已增加源码定位检查，能降低在备份目录误执行的风险。

### Senior UI/UX Designer

通过但预警。推荐系统最危险的是“过度热情”。默认必须少、准、可忽略；用户关闭后不能反复提醒。推荐文案必须说清“建议原因”和“接受后会发生什么”，不能用“智能优化完成”误导用户。

### AGI System Expert

通过。该方案把“AGI 感”落在可审计的推荐、表达习惯和专家包建议上，而不是黑箱自动控制。反对意见：不要把本阶段宣传为全自动 AGI，只能称为 Smart Input Layer 增强；否则用户会期待系统能跨 App 自动理解一切场景，实际工程边界会被拉爆。

## 2.1 SPEC v1.1 专家复核

### Senior Full-Stack Engineer

通过。v1.1 的推荐决策流程把候选生成限制为纯数据输入，后续可以用 fixture 做回归测试。风险预警：如果工程实现时为了“更聪明”把 LLM 路由接到录音前，就会直接违背本 SPEC 的速度目标。

### System Architect

通过。执行目标树把用户价值、能力合同、页面落点、回滚和验收拆开，能避免后续把“推荐 UI 做了”误判为“系统完成”。建议在工程实现模式继续保持 `RecommendationBuilder` 独立，不要把推荐散落进页面组件。

### Senior UI/UX Designer

通过但保留反对意见。推荐默认应该是“少而准”，不是把 History 变成信息流。每条推荐必须能一眼看懂“为什么出现”和“点了会发生什么”；无法解释的推荐宁愿不展示。

### AGI System Expert

通过。v1.1 把深度推荐定义为“可审计本地智能层”，比黑箱自动 Agent 更适合当前阶段。风险预警：不要把“文档整理模式通过”说成“AGI 推荐能力上线”，这会制造用户预期债务。

## 3. 模拟测试矩阵

| 用例 | 模拟条件 | 期望结果 | 评审结果 |
|---|---|---|---|
| 推荐关闭 | 推荐总开关关闭 | 普通听写不出现推荐 | 通过，SPEC 已要求总开关和关闭后无推荐。 |
| 历史重新插入 | 用户在 History 详情页选择旧记录 | 使用该条记录重新插入，不重新录音 | 通过，SPEC 已把 `historyReinsert` 纳入推荐/复用合同。 |
| 片段推荐 | 重复短文本或用户草稿 | 生成片段草稿，保存需确认 | 通过，SPEC 已限制不自动保存。 |
| 翻译推荐 | 明确语言意图或翻译页入口 | 建议进入翻译，不自动翻译 | 通过，SPEC 已限制不自动执行。 |
| 表达习惯 | 历史数量足够，用户主动打开 | 生成可编辑草稿，不保存原文 | 通过，SPEC 已要求只用安全证据。 |
| 专家包建议 | 场景识别建议模式开启 | 建议专家包，不强制切换 | 通过，SPEC 已要求三态控制。 |
| 自动模式 | 用户主动开启自动场景识别 | 高置信时可自动，仍可关闭 | 通过，SPEC 已定义关闭/建议/自动。 |
| 旧数据导入 | 旧 JSON 或旧 ZIP | 补默认字段，不丢旧字段 | 通过，SPEC 已列为 done_when。 |
| 安装回滚 | 新 app 不可用 | 恢复旧 `/Applications/Stype.app` | 通过，SPEC 已列为回滚 smoke。 |
| 备份目录误执行 | 当前目录无真实源码 | 只做文档收口，不改运行时代码 | 通过，GOAL 已加入防误执行边界。 |
| 文档整理模式 | 用户只要求整理 SPEC | 只验收文档结构、矩阵、回滚、评审和文档级验证 | 通过，`Checkpoint -1` 已加入 `/goal`。 |
| 工程实现模式 | 用户要求改代码和测试 | 先备份，再实现，再自动门禁和真人 smoke | 通过，`/goal` 已拆分 Phase 0A/0B。 |
| 推荐误入热路径 | 推荐构建需要录音前判断 | 门禁失败，必须退回结果后或页面内 | 通过，SPEC 已列为回滚门禁。 |

## 4. 文档级验证

已运行：

```bash
rg -n "T[B]D|TO[D]O|to[d]o|待[定]|占[位]|implement[ ]later|fill[ ]in|Similar[ ]to|适[当]|后续再[说]" docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md
git diff --check -- docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
rg -n '^<(goal|context|constraints|done_when|workflow|verification_loop|execution_rules|output_contract)>|^</(goal|context|constraints|done_when|workflow|verification_loop|execution_rules|output_contract)>' docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md
rg -n "执行目标树|推荐决策流程|回滚门禁|内部评审模拟|文档整理模式|工程实现模式" docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
```

结果：

- 保留词扫描无命中。
- whitespace 检查通过。
- `/goal` 文档八个核心 XML block 均成对存在。
- SPEC 已包含文档边界、需求追踪矩阵、推荐字段合同、证据分层、回滚操作手册。
- SPEC v1.1 已包含执行目标树、推荐决策流程、回滚门禁和内部评审模拟。
- 原始评审在备份/文档目录中完成，因此当时只做文档级验证，不声明运行时代码已实现；同步到真实源码仓库后，运行时代码状态以 `task_plan.md`、`findings.md` 和实际门禁输出为准。

## 5. 剩余风险

- 本报告是 SPEC/GOAL 文档评审，不等同于声明深度推荐运行时代码已全部实现。
- 真实源码仓库已经复跑 `npm run build`、`npm run check:i18n-visible-copy`、`npm run check:installed-bundle -- --require-match` 和 `git diff --check`；真人语音 smoke 仍需用户在目标 App 中完成。
- 后续若按本 SPEC 继续做更深的专家包建议或推荐持久化，仍必须遵守“不进听写热路径、默认可关闭、用户确认后写入长期规则”的边界。
