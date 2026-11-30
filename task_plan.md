# Stype Mainline Task Plan

**日期:** 2026-05-16  
**最近同步:** 2026-07-04
**状态:** v0.4 基础闭环已完成；v0.5/v0.6+ 智能输入层、专家角色卡、场景识别、输出长度滑杆、Snippets、表达习惯、本机与远端真实部署均已进入可试用状态；`1.3.2-1` 已固定为当前 macOS Apple Silicon 最新公证版，并登记到 `~/Desktop/app/stype最新版`。剩余重点是真人 smoke 扩样、工作树分组整理和 Rust warning baseline。
**原则:** 本计划来自 `findings.md` 联合审计报告和后续真实验证；不做大规模重构，不改变 bundle id / Keychain 服务名，不把 Expert 慢路径包装成默认速度提升。

## Phase 0: 确认范围

- [x] 用户确认按 P0/P1 顺序执行。
- [x] 确认本阶段仍不做公开 Marketplace、云同步、bundle id 迁移。
- [x] 新增 `architecture.md`，并更新 `AGENTS.md` 中失效文档引用。

## Phase 1: P0 隐私日志收敛

目标：默认日志不写用户语音正文、ASR 完整 JSON、LLM 响应正文。

任务：

- [x] 修改 `openless-all/app/src-tauri/src/asr/volcengine.rs`：`server JSON` 默认改为记录 `duration`、`definite`、`text_chars`，不记录正文。
- [x] 修改 `openless-all/app/src-tauri/src/polish.rs`：成功响应不记录 body；失败响应只保留错误码、错误类型和安全摘要。
- [x] 增加测试，确认日志摘要不包含用户原文样例。
- [x] 更新 `docs/superpowers/reports/2026-05-16-stype-v0.4-acceptance.zh-CN.md` 的隐私风险状态。

验收：

- [x] `cargo test --manifest-path src-tauri/Cargo.toml personal_terms` 仍通过。
- [x] `cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite` 仍通过。
- [x] `npm run build` 仍通过。
- [ ] 手动 smoke 日志不出现完整口述文本。本轮暂先用单测锁边界；真人麦克风 smoke 需另开一次。

## Phase 2: P1 Doctor 可信度与架构文档

目标：Stype Doctor 不把“最近一次 Raw 输入成功”误判为“LLM 默认模型可调用”。

任务：

- [x] 为 LLM callable 引入独立状态来源：最近主动验证时间、模型名、结果、错误类型。
- [x] `get_stype_doctor_status` 只在主动验证成功时标记 LLM callable 为 OK；否则显示 Unknown/Warning。
- [x] Settings 与 Overview 的 Doctor 文案保持一致：Raw 成功不等于 LLM verified。
- [x] 新增 `architecture.md`：模块边界、数据流、Doctor 状态来源、个人词条 pipeline、QA 替换边界。
- [x] 更新 `AGENTS.md` 中失效的 `docs/openless-development.md` / `docs/openless-overall-logic.md` 引用。

验收：

- [x] Raw mode 成功听写后，未主动验证的 LLM callable 不显示为 verified。
- [x] 主动验证 LLM 成功后，Doctor 显示 verified。
- [x] 主动验证失败时，Doctor 显示具体错误分类。
- [x] `architecture.md` 可独立解释 v0.4 主链路。

## Phase 3: P1/P2 小白体验修复

目标：用户不用 hover tooltip 也能知道问题和下一步。

任务：

- [x] Overview Stype Doctor 展示全部检查项，默认突出一个最高优先级 next action。
- [x] Vocab 冲突词条显示可见原因和建议操作。
- [x] History/Vocab/Doctor 中新增文案逐步迁移到 i18n。
- [x] 增加 `npm run check:i18n-visible-copy`，防止 Overview/Vocab/History 再出现硬编码 CJK UI 文案。

验收：

- [x] 无 hover 的情况下也能看到冲突原因。
- [x] Doctor 有明确主行动，不只是状态卡片。
- [x] `npm run build` 通过。
- [x] `npm run check:i18n-visible-copy` 通过。

## Phase 4: P2 工程硬化

目标：减少后续回归噪音。

任务：

- [x] 建立 Rust warning baseline，优先处理新增 v0.4 相关 warning。
- [x] 评估并拆分 Settings/History/Style 前端 chunk。
- [x] 建立本地 accuracy eval set：专有词、快捷键名称、用户常错词。

验收：

- [x] 新增 Phase 4 代码不触碰 Rust；warning baseline 已记录，`cargo check` 复跑受本机 OpenSSL 动态库权限阻塞，详见 Phase 4 记录。
- [x] 主 chunk 下降到 500 kB 以下，当前 `dist/assets/index-D5-PTNm3.js` 为 `486.01 kB`。
- [x] 至少 10 条 accuracy eval 样例可重复运行，当前 `12 cases / 11 corrections`。

## Phase 5: UI Phase 1 品牌与首屏状态收口

目标：让小白打开 Stype 后第一眼先知道“现在能不能说话”，而不是先读 Provider、指标和诊断细节。

任务：

- [x] 外壳窗口标题、侧栏品牌和基础 `app.name` 统一为 `Stype`。
- [x] Overview 首屏顺序调整为：首次测试状态 → Stype Doctor → Provider → 指标。
- [x] 强化首次测试状态卡：更大的状态图标、标题、快捷键 keycap 和主操作按钮。

验收：

- [x] 打开 Overview 时，首个业务卡片是“首次测试/当前状态”，Provider 与指标降为下方信息。
- [x] 没有新增硬编码中文 UI 文案，新增可见文案复用现有 i18n key。
- [x] `npm run build` 通过，主 chunk `486.48 kB`，仍低于 500 kB warning 线。
- [x] `npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 通过。

## Phase 6: UI Phase 2 History → Vocab 纠错确认流

目标：把“我的常用说法”从表单配置，推进成小白能理解的一步纠错确认。

任务：

- [x] History 传入的学习候选在 Vocab 顶部显示为“确认这次听错”面板。
- [x] 面板直接展示正确写法、常被听成、适用范围，并保留下面表单作为可编辑细节。
- [x] 提供三个轻量动作：只在当前应用生效、明确全局、提高优先级。
- [x] 提供一键保存这条纠错，复用现有 `addVocab` 数据结构。
- [x] 新增五套 i18n 文案，不引入硬编码中文 UI。

验收：

- [x] 从 History 进入 Vocab 时，用户先看到“确认这次听错”，不是先面对多字段表单。
- [x] 仍可手动编辑正确写法、误听写法、读法、应用范围和优先级。
- [x] 不改后端数据结构，不影响现有个人词条冲突检测。

## Phase 7: Provider 模型列表只展示已验证可用模型

目标：普通用户不再看到“候选模型 / 拉取到但未验证模型”，Settings 里只展示真实调用验证通过的模型。

任务：

- [x] Provider Tools 按钮从“拉取候选模型”改为“刷新可用模型”。
- [x] 内部仍可使用供应商返回列表作为候选池，但逐个临时写入并调用 `validateProviderCredentials` 验证。
- [x] 验证结束后恢复原模型；只有验证通过的模型进入下拉列表。
- [x] 选择已验证模型后再次验证，通过才保留为默认；失败则恢复之前模型。
- [x] 更新五套 i18n 文案，不再向普通用户解释“候选模型”。

验收：

- [x] Settings UI 不展示候选模型、不展示“未验证”模型标签。
- [x] 没有验证通过时，只显示“没有验证通过的可用模型”及人话原因。
- [x] `npm run build` 通过，主 chunk `488.19 kB`，仍低于 500 kB warning 线。

## Phase 8: UI Phase 3 真实输入测试向导

目标：让小白不用看日志、不用理解 ASR/LLM，也能在 Overview 按三步完成一次真实输入验证。

任务：

- [x] 在 Overview 首测状态下方新增“真实输入测试”向导。
- [x] 向导拆成三步：准备好、录一句、看结果。
- [x] 三步状态复用现有 `firstTestKind`，显示已完成 / 进行中 / 需处理 / 待开始 / 可继续。
- [x] 阻塞时复用已有权限/Provider/History 行动按钮，不引入新后端命令。
- [x] 新增五套 i18n 文案，不引入硬编码中文 UI。

验收：

- [x] 用户打开 Overview 时，能看到完整的真实输入测试步骤。
- [x] `npm run build` 通过，主 chunk `494.06 kB`，仍低于 500 kB warning 线。
- [x] `npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 通过。
- [x] 浏览器预览截图 `stype-ui-phase8-trial-guide-zh-CN.png` 已确认向导在 Stype Doctor 之前显示。

## Phase 9: Overview Doctor 懒加载拆分

目标：真实输入测试向导上线后，Overview 主 chunk 已接近 500 kB 警戒线；把低频诊断详情拆出去，保护首屏冷启动空间。

任务：

- [x] 新增 `OverviewDoctor.tsx`，承接 Stype Doctor 详情 UI 与行动逻辑。
- [x] Overview 通过 `React.lazy` / `Suspense` 加载 Doctor 详情，保留轻量 loading 卡片。
- [x] 不改变 Doctor 文案、检查项、主行动和设置/历史跳转行为。
- [x] 记录构建 chunk 结果，作为后续 UI 增长的基线。

验收：

- [x] `npm run build` 通过，主 chunk 从 Phase 8 的 `494.06 kB` 降至 `490.37 kB`。
- [x] 构建产物出现独立 `OverviewDoctor-BEnJ_m4H.js 4.69 kB` chunk。
- [x] 后续 `npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 和 `git diff --check` 需保持通过。

## Phase 10: Provider 可用模型验证体验收口

目标：Settings 里的“刷新可用模型”仍保留真实调用验证，但让普通用户能看懂过程、边界和结果；不重新暴露候选模型。

任务：

- [x] ProviderTools 在刷新可用模型时显示真实验证进度。
- [x] 进度只展示数量与通过数，不展示候选模型名称。
- [x] 完成后展示“已验证可用模型数 / 已隐藏未通过模型数”的结果摘要。
- [x] 未通过模型仍不进入下拉列表；选择模型后仍需再次验证通过才保留为默认。
- [x] 新增五套 i18n 文案，不引入硬编码中文 UI。

验收：

- [x] `npm run build` 通过，主 chunk `491.93 kB`，仍低于 500 kB warning 线。
- [x] `npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 和 `git diff --check` 通过。
- [x] 浏览器预览确认 Settings Provider 页面布局不挤压、不露出候选模型；截图已保存。

## Phase 11: Settings 可见文案门禁补强

目标：上一阶段 Provider 设置页新增五语言文案后，把 Settings 纳入自动门禁，防止后续再出现硬编码中文 UI 文案。

任务：

- [x] `check:i18n-visible-copy` 扫描范围新增 `src/pages/Settings.tsx`。
- [x] 对 Settings 中 provider 错误分类用的内部中文 token 做窄豁免，只允许出现在 `message.includes(...)` 判断里。
- [x] 保持 Overview / Vocab / History 既有门禁不变。

验收：

- [x] `npm run check:i18n-visible-copy` 通过，扫描文件数从 3 个变为 4 个。
- [x] `npm run build`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 和 `git diff --check` 通过。

## Phase 12: UI Phase 4 首次配置闭环

目标：让第一次配置 Provider 的小白用户，不需要理解 ASR/LLM 细节，也能按“语音识别 → 系统权限 → 真实输入”完成一次可验证闭环。

任务：

- [x] Settings → Provider Doctor 下新增首次配置路径卡片，直接展示三步状态。
- [x] ASR 未就绪时不伪造行动按钮；权限或热键未就绪时跳到对应 Settings section。
- [x] ASR、权限、热键都就绪后，主行动固定为“回概览测试”，并关闭 Settings 回到 Overview。
- [x] Provider Doctor 的“验证默认 LLM”继续保留在上方，不抢占首次真实输入主路径。
- [x] 新增五套 i18n 文案，不引入硬编码中文 UI。

验收：

- [x] `npm run build` 通过，主 chunk `495.38 kB`，仍低于 500 kB warning 线。
- [x] `npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval` 通过。
- [x] 浏览器预览确认 Provider 首次配置路径显示正常，且点击“回概览测试”会关闭 Settings 回到 Overview。
- [x] 截图证据：`docs/superpowers/reports/stype-ui-phase4-first-setup-loop-zh-CN.png`。

## Phase 13: v0.4 RC 发布候选收口

目标：不再扩展新功能，改为把“友好用户试用 / 公开发布”的边界显性化，并补上日志隐私门禁，避免旧 smoke 日志里的正文泄漏模式回归。

任务：

- [x] 新增 `npm run check:privacy-logs`，扫描 ASR/LLM 源码日志路径，防止继续打印原始 ASR JSON、LLM response body 或 SSE payload preview。
- [x] 支持可选 runtime log 扫描：真人复测后可用 `--runtime-log` 和 `--since` 只检查新产生的日志片段。
- [x] 新增 v0.4 RC readiness 报告，明确当前可以进入友好用户试用，但公开发布前仍需真人口述复测与发布包收口。
- [x] 复跑 RC 轻量门禁：build、i18n、词条预填、准确性评测、隐私日志源码扫描、runtime 日志指定时间段扫描、空白检查。
- [ ] 真人口述 smoke 后，使用新 runtime log 门禁扫描新增日志片段，确认没有完整口述文本。

验收：

- [x] `npm run check:privacy-logs` 通过。
- [x] `npm run check:privacy-logs -- --runtime-log ~/Library/Logs/OpenLess/openless.log --since 2026-05-16T12:13:13Z` 通过；此项只代表该时间点之后的现有日志片段，不替代真人口述复测。
- [x] `npm run build`、`npm run check:i18n-visible-copy`、`npm run check:vocab-prefill`、`npm run check:accuracy-eval`、`git diff --check` 通过。
- [ ] 真人口述复测后补充 runtime log 扫描结果。

## Phase 14: 专家风格包与 Agent Brief 输入层

目标：把风格包从普通“润色”推进到“专家输入层”，让用户的短口述、脏语料和模糊需求能被整理成可直接给 Agent 使用的专业 Brief / Prompt。

任务：

- [x] 新增三个内置专家包：`编程 Agent Brief`、`网页设计 Brief`、`视效 Prompt 专家`。
- [x] 专家包固定进入现有 StylePack 运行链路，不新建并行 prompt 系统。
- [x] 专家包支持“短口述 → 专业化扩写”，但明确禁止编造事实、路径、技术选型、品牌故事、人物身份或已完成结论。
- [x] 修复专家包与 `structured` 基础模式共存时的偏好同步风险，避免专家包 prompt 污染 legacy structured prompt。
- [x] Style 页面标记专家包，并显示“短口述 → 专业 Agent 语料”。
- [x] 浏览器 mock 数据补齐专家包，确保视觉预览与真实 Tauri 数据一致。

验收：

- [x] `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml expert_brief_pack_runtime -- --nocapture` 通过，证明专家包 runtime prompt 包含领域合同与短口述扩写规则。
- [x] `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml style_pack -- --nocapture` 通过，证明风格包迁移与偏好同步仍稳定。
- [x] `npm run build` 通过；当前主 chunk `501.79 kB`，存在 Vite 500 kB warning，需后续单独收口。
- [x] `npm run check:i18n-visible-copy`、`git diff --check`、`cargo fmt --check` 通过。
- [x] 视觉预览确认专家包可见；截图：`/tmp/stype-expert-style-packs.png`。

## Phase 15: v0.5 Standard Expert Panel Review

目标：只做专家组审计和计划同步，不在用户确认前执行代码修复。

任务：

- [x] 启动 Senior Full-Stack Engineer / System Architect / Senior UI/UX Designer / AGI System Expert 四角色只读审查。
- [x] 合并四方意见，形成 `findings.md` 中的 v0.5 Joint Audit Report。
- [x] 将 P0/P1/P2/P3 修复顺序同步到本计划。
- [x] 保留至少一个反对意见：当前不应对外称 “AGI Input Layer 已完成”，应称为 `Smart Input Layer RC / 可验证候选版`。
- [x] 用户已确认直接执行高优先级工程修复。

验收：

- [x] `findings.md` 已新增 `Stype v0.5 Standard Expert Panel Review Joint Audit Report`。
- [x] `task_plan.md` 已新增 Phase 15-18 待执行计划。
- [x] 用户确认执行优先级。

## Phase 16: v0.5 P0 真实闭环与状态可信度

目标：先消除会误导用户和 smoke 判断的 P0 风险。

任务：

- [x] 修复 Result Card 状态语义：`inserted` / `pasteSent` / `copiedFallback` / `failed` 分别展示，不再把 fallback 包装成“已上屏”。
- [x] 给 fallback / failed 状态补轻行动：复制兜底提示、查看原因或手动粘贴提示。
- [x] 更新 v0.5 验收措辞：当前是 `Smart Input Layer RC`，不是端到端 AGI 完成版。
- [ ] 安装新 bundle 前先备份当前 `/Applications/Stype.app`，再覆盖安装并做真人 smoke。（本轮已重新 package；未覆盖运行中的真实安装版）
- [ ] 真人 smoke 至少覆盖 3 次 Raw、3 次专家风格包输入；验证 Result Card、History `stylePack` snapshot、`contextUsage`、新增 latency 字段。（待 package/安装后执行）

验收：

- [x] 新 Result Card 对 `copiedFallback` 不显示“已上屏”。
- [x] `docs/superpowers/reports/2026-05-18-stype-v05-acceptance.zh-CN.md` 结论降级为代码接入 + 真实 smoke 待/已验证的分层状态。
- [ ] 覆盖安装后的 `/Applications/Stype.app` binary hash 与本轮新 bundle 一致。
- [ ] 新 History 样本里至少出现 1 条 `stylePack` snapshot 与 `contextUsage`。

## Phase 17: v0.5 P0/P1 速度与架构边界

目标：让速度字段从“字段存在”变成“真实可测”，并避免默认上屏被智能层继续拖慢。

任务：

- [x] 为 `micReadyMs`、`asrFirstPartialMs`、`firstInsertMs` 建立真实 producer；不能用 `insertDoneMs` 长期回填首版上屏。
- [x] 为 latency baseline 增加 release gate 模式：最小样本数、必填字段、p50/p95 阈值。
- [x] 设计 Fast Core / Smart Layer 明确 contract：哪些路径允许同步等待 LLM，哪些必须先上屏再后台增强。（以 RC 风险边界记录在验收报告，不做大拆）
- [x] 抽最小 seam：`ResultCardPayloadBuilder/Emitter` 方向先集中为 `emit_result_card` / `emit_failed_result_card`；`SessionContextBuilder`、`StylePackExecutionPlan` 留到下一轮不做大规模重构。
- [ ] 重新跑 Raw / Light / Expert Pack 分组测速，形成新报告。

验收：

- [ ] 20 条新会话样本包含 `micReadyMs/asrFirstPartialMs/firstInsertMs/insertDoneMs`。
- [ ] Raw 或默认轻量路径达到计划中定义的 p50 门槛，若未达标则报告明确阻塞。
- [x] `npm run check:latency-baseline -- --require-samples` 或等效门禁能在字段全缺时失败。
- [x] `npm run build` 通过，且主 chunk 回到 500 kB warning 线以下或明确记录豁免原因。

## Phase 18: v0.5 P1/P2 上下文、风格包和学习闭环硬化

目标：把“可解释”从 chips 提升为可审计证据，并修正风格包/学习流的语义风险。

任务：

- [x] `OriginalStylePack` 语义修正：改文案为“同一风格包当前版本”，或新增 revision/hash 校验，不把完整 prompt 写入 History。
- [x] `contextUsage` 拆出 `contextEvidence`：记录 turnCount、windowMinutes、matchedTermCount、appliedCorrectionCount、截断状态等安全摘要。
- [x] 修正 `usedPersonalTerms`：区分“实际应用纠错”和“最终文本命中已知词”。
- [x] Style 页面消费 `recentStylePackIds`，展示“最近使用”或作为排序因子。
- [x] 内置 Raw / 基础风格包不再默认暴露删除入口。
- [x] History repolish 按钮改成“重写并复制”，并说明不覆盖历史、不自动上屏。
- [x] History → Vocab 避免把专家风格包扩写当成听错词学习候选。
- [x] Style 页核心文案迁入 i18n，减少 `isEnglish` 手写分支。

验收：

- [x] 修改同一 style pack 后，“当时风格”语义不会误导用户。
- [x] Result Card 展开后能解释这次实际用了哪些上下文证据，而不是只有布尔 chips。
- [x] 最近使用的风格包在 Style 页可见或排序靠前。
- [x] 专家风格包长文扩写不会触发整段词库学习误导。
- [x] `npm run check:i18n-visible-copy` 覆盖 Style 页新增可见文案。

## Phase 19: v0.6 真实验证与双路径优化方案

目标：接入专家组意见，把“V0.6 改了什么、是否真的更快、专家包是否真的有效”变成可执行、可验证、UI 可感知的系统级方案。

方案文档：

- `docs/superpowers/plans/2026-05-18-stype-v06-verification-and-two-lane-optimization.md`

任务：

- [x] 接入 Performance Expert 与 AGI System Expert 做只读诊断，明确 Raw 快、Expert 慢、安装版不一致、专家包合同不够强类型这四个核心问题。
- [x] 保留反对意见：不能把 Expert 慢路径混入整体均值后宣称默认输入变快；不能只靠 prompt 文案保证专家包格式。
- [x] 制定 `Release Truth Lane / Fast Core Lane / Expert Intelligence Lane / Human UI Proof` 四条落地路径。
- [x] 新增安装包一致性 gate，确保 `/Applications/Stype.app` 与本轮 local bundle hash 一致后才允许 smoke。
- [x] latency baseline 按 `FastRaw / Light / Expert` 分 lane 输出 p50/p95，并设置 v0.6 release gate。
- [x] 新增专家包输出 fixture gate，先用脚本证明专家包标题合同不会退化成普通润色句。
- [x] Settings → 关于 / 版本说明更新为 v0.6 验证门禁版，先让用户能看出本版新增的真实验证能力。
- [x] 为专家包补轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`，把专家格式合同提升为代码门禁和运行时诊断日志。
- [ ] Overview / Result Card 展示 v0.6 的真实差异和验证状态，避免用户看不出版本变化。
- [ ] 覆盖安装后执行 3 次 Raw、3 次 Light、3 次 `编程 Agent Brief`、2 次带历史上下文 Expert 的真人 smoke。（已覆盖安装，待真人输入样本）

验收：

- [x] 已形成可执行优化方案文档，包含文件范围、命令、验收指标和风险边界。
- [x] 安装版 hash 与本地 bundle hash 一致。
- [ ] FastRaw `firstInsertMs p50 <= 800ms`、`p95 <= 1600ms`。
- [ ] Expert 输出格式通过率 >= 80%，且 `编程 Agent Brief` 不再退化成普通润色句子。
- [ ] UI 能清晰显示 v0.6 的四类改进：安装一致性、分 lane 速度、专家包格式门禁、上下文解释。

报告：

- `docs/superpowers/reports/2026-05-18-stype-v06-smoke-report.zh-CN.md`

## 执行顺序建议

1. Phase 19 v0.6 Release Truth Gate，先确认真实安装版。
2. Phase 19 v0.6 Fast Core Latency Gate，按 lane 验证速度。
3. Phase 19 v0.6 Expert Intelligence Contract，修专家包合同和上下文隔离。
4. Phase 19 v0.6 Human UI Proof，让用户能看见版本差异。
5. Phase 16/17/18 未完成 smoke 与 i18n 收口项。

## 暂不执行

- 不做大规模重构。
- 不清理无关历史 warnings。
- 不引入公开 Marketplace。
- 不做云同步或账号系统。
- 不改变 bundle id / Keychain 服务名。
- 不把 Expert 慢路径包装成默认输入速度提升。

## Phase 20: 专家角色卡 v2、场景识别与输出长度滑杆收口

目标：把“专家包像真正专家一样工作”从 prompt 文案推进到用户可编辑、可导入导出、可自动/建议触发、可调输出长度的系统能力，同时确保自动场景识别默认关闭，不影响普通输入速度。

已完成：

- [x] `StylePack` 新增可选 `expertProfile`，旧风格包没有该字段时继续走旧 prompt 行为。
- [x] 内置专家包扩展为 6 个：`编程 Agent Brief`、`网页设计 Brief`、`视效 Prompt 专家`、`聊天/社交回复专家`、`PRD/产品需求专家`、`职业制片人`。
- [x] 内置专家和用户自定义专家都可携带角色定位、适用场景、用户常见口述、输出目标、语气人格、输出结构、禁止事项、示例和触发词建议。
- [x] Style 编辑器增加简洁角色卡层和高级 Prompt/场景规则层；用户可把自定义包标记为专家包。
- [x] 导入/导出 ZIP manifest 升级到 schema v2，`expertProfile`、示例和场景规则不丢失；旧 v1 包仍可导入并补默认角色卡。
- [x] 新增场景识别偏好：全局 `关闭 / 建议 / 自动`，单包可 `跟随全局 / 关闭 / 建议 / 自动`；默认全局关闭。
- [x] 菜单与快捷键支持场景识别切换；输出长度滑杆支持 7 档，并有加长/缩短热键。
- [x] `StylePackSessionSnapshot` 记录 `expertProfileKind` 与 `outputLengthLevel`，History/Result Card 可解释当时使用的专家包信息。
- [x] 输出长度规则进入 runtime prompt；专业任务类与真人表达类使用不同字数档位。
- [x] 修复关键优先级问题：用户手动选择的专家包和输出长度滑杆优先于前台 App 语境提示；自动场景识别关闭时，App 语境只能作为软约束。
- [x] 社交/聊天专家从“给建议”改为“直接输出可发送正文”，避免误解为咨询建议。
- [x] 新增轻量专家执行层：`StylePackExecutionPlan` 集中专家通道/上下文策略/输出长度/必需标题，`ProjectContextCapsule` 隔离历史上下文，`FormatValidator` 在运行时记录专家输出缺失标题。
- [x] 专家格式校验结果已进入 `DictationSession` / `DictationResultCardPayload`，History 与 Result Card 可显示“已通过”或“需复核：缺少标题”。

验收证据：

- [x] `npm run check:expert-style-pack-output`：12 cases / 12 expectations 通过。
- [x] `npm run check:scene-recognition-router`：10 cases passed。
- [x] `npm run check:style-pack-session-snapshot`：128 sessions，73 条 stylePack snapshot，safe。
- [x] `cargo test style_pack_migration --lib`：6 tests 通过。
- [x] `cargo test scene_recognition --lib`：13 tests 通过。
- [x] `cargo test expert_output_length_instruction_overrides_app_context_shortness --lib` 通过。
- [x] `cargo test human_expression_output_length_can_expand_to_long_reply --lib` 通过。
- [x] `cargo test expert_execution_plan -- --nocapture` 通过。
- [x] `cargo test project_context_capsule -- --nocapture` 通过。
- [x] `cargo test style_pack_format_validator -- --nocapture` 通过。
- [x] Browser smoke：History mock 记录可见“专家格式 / 已自动补齐格式：Done When”。

仍待：

- [x] Style 页大量角色卡文案已迁入完整 i18n；`check:i18n-visible-copy` 已扩大到 `Style.tsx`，当前输出 `i18n visible-copy guard ok: 5 files`。
- [x] 专家包格式已有轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`、运行时缺失标题日志和 Result Card/History 展示；已接入确定性 format-only repair，缺失标题会被追加为格式修复占位并重新校验，不触发二次 LLM。
- [ ] 输出长度滑杆已有 prompt 优先级修复，但仍需要用户继续用真实 `聊天/社交回复专家` 6/7 档验证模型是否稳定遵循。

## Phase 21: 本机与局域网远端真实部署同步

目标：确保用户真实测试的 `/Applications/Stype.app` 是当前源码构建出来的版本，并能把同一套包、偏好和 Keychain provider 配置同步到局域网测试机。

已完成：

- [x] 本机已重新 `cargo build --release`、`npm run package:macos-local` 并覆盖安装 `/Applications/Stype.app`。
- [x] 本机安装版与本地 bundle hash 一致：`ce9af6367b0129c76ce524e24a7735e3435668b03bbcfda521c7c1bbe111fb42`。
- [x] 新增/复用 `npm run check:installed-bundle -- --require-match` 作为真实安装一致性 gate。
- [x] 新增/复用 `npm run package:macos-lan`，产出局域网测试包和安装脚本。
- [x] 通过 `skyssh` 部署到 `target-mac.example`，远端 `/Applications/Stype.app` hash 与本机一致。
- [x] `test-mac-a` 远端已同步 Stype preferences、style packs、vocab presets 和 `com.openless.app` Keychain credentials。
- [x] `test-mac-a` 远端日志验证：麦克风 Granted、辅助功能 Granted、热键启动、ASR connected、ASR final_frame=true、Ark LLM stream done、最终 Inserted。

验收证据：

- [x] `npm run check:installed-bundle -- --require-match`：本机 local/installed/running 三者一致。
- [x] `test-mac-a` 远端真实链路：ASR 40 秒录音样本完成，专家包调用 Ark LLM 输出 510 chars，插入成功。
- [x] 远端 LLM smoke：HTTP 200，模型 `doubao-1-5-lite-32k-250115`。

风险与边界：

- 远端 Keychain 在 SSH 非交互会话中需要先 unlock login keychain；本轮为完成测试机同步，使用 `security -A` 写入该组 Stype credential 条目。它方便远端开箱验证，但安全边界比仅授权单 App 更宽，公开分发前应改成用户本机配置或正式签名后的 Keychain ACL 流程。
- 局域网测试包仍是 ad-hoc 签名，适合小范围内测，不适合公开分发；公开版本需要 Developer ID 签名和 notarization。

## Phase 22: 主线文档与工作树清理

目标：让下次接手时不用从聊天记录里考古，直接通过计划、审计、架构和交接报告理解当前状态。

已完成：

- [x] 2026-05-21 复核主线：`task_plan.md`、`findings.md`、`architecture.md`、`docs/superpowers/reports`、关键 gate 和安装状态。
- [x] 新增主线交接报告：`docs/superpowers/reports/2026-05-21-stype-mainline-handoff.zh-CN.md`。
- [x] `architecture.md` 补充专家角色卡、场景识别、输出长度、发布/远端部署边界。

仍待：

- [ ] 当前工作树非常脏，包含代码、图标、脚本、文档和大量新文件；下一轮建议先按功能分组检查 diff，再决定是否拆 commit。
- [ ] Rust warning 仍很多，本轮 targeted tests 通过但 warnings 未清零。不要在功能收口阶段顺手大清 warning；应单独开硬化阶段。
- [ ] 历史延迟样本仍混合 Raw/Light/Expert，且 `firstInsertMs` 缺 62 条；发布前需要重新采集分 lane 真人样本。

## Phase 23: 可复用输入层前端与用户交互计划

目标：补齐下一阶段功能计划里的前端实现逻辑和用户交互逻辑，确保“粘贴上次结果、History 重新插入、独立翻译听写、Snippets、跨会话风格记忆”不是只有后端能力，而是用户能看懂、能操作、能撤回、能验证的产品体验。

2026-06-06 实现检查点：

- [x] P0 已从计划进入代码实现：新增可复用插入命令、History 重新插入、重写并插入、“粘贴上次结果”快捷键设置与全局热键监听。
- [x] 新增快捷键冲突检查，覆盖听写、翻译、QA、切换风格、打开 Stype、场景识别、输出长度与粘贴上次结果。
- [x] 前端已补齐 History 行动区 busy/反馈状态和 `src/i18n/*` 多语言文案。
- [x] P1 已完成后端最小闭环：自定义翻译快捷键可独立启动/结束听写并复用现有翻译链路；目标语言为空时提示并不启动 ASR。
- [x] P2 Snippets 已完成最小可用闭环：新增独立 `snippets.json` persistence、Tauri IPC、Snippets 页面、搜索、创建/编辑/启用/禁用/删除、触发词测试与手动插入。
- [x] P2 本地触发器已完成确定性匹配：支持 App scope、启用状态、最长触发词优先、短触发词/长片段 `requiresConfirmation` 风险标记；普通听写路径暂不接入，避免误触发影响速度。
- [x] P2.1 已完成听写后 Snippets 安全接入：新增 `snippetsAfterDictationEnabled` 总开关，默认关闭；开启后仅在非 Raw、非翻译路径检查触发词；长片段/短触发词/显式确认片段先发确认浮层，安全短片段才直接插入。
- [x] P2.1 已接入前端确认卡：命中后显示片段名、触发词、口述预览和片段预览，用户可插入、取消或打开 Snippets 页面；未开启总开关时普通听写不经过片段检测。
- [x] P2.5 深度推荐已完成前端最小闭环：新增 `RecommendationCandidate` 类型、本地安全摘要生成器、忽略/不再推荐 localStorage 偏好、History 顶部推荐条，以及“创建片段”推荐到 Snippets 草稿预填的确认式流程。
- [x] P2.5 推荐展示已扩展到 Translation 与“我的表达习惯”面板：翻译页可提示设置目标语言但不自动保存；表达习惯页可用同一推荐系统生成可编辑草稿，用户保存前不写入 runtime。
- [x] P2.5 推荐候选合同已补齐安全说明：`RecommendationCandidate.safetySummary` 在 History、Translation、StyleMemory 推荐 UI 中可见，明确是否调用模型、是否自动执行、是否写入长期规则。
- [x] P2.5 推荐生成不进入听写热路径，不调用 LLM，不保存完整私密正文；候选证据只保留计数、时间窗口、App 和来源类型。
- [x] P3 可控风格记忆已完成最小闭环：新增独立 `style-memory.json` persistence、`StyleMemoryProfile`、Tauri IPC、“我的表达习惯”页面、用户确认保存/清空/关闭流程，以及普通非 Raw 润色路径的短摘要注入。
- [x] P3 边界已锁定：Raw、翻译听写、Snippets 直接展开不使用风格记忆；风格记忆默认关闭，关闭后下一次普通润色不再注入。
- [x] 已同步深度推荐与安全回滚文档到真实仓库：`docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md`、`docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md`、`docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md`。
- [x] 已按“只整理优化调整文档、不改核心业务逻辑”的范围补强 SPEC：新增文档整理模式/工程实现模式分层，明确文档级完成不等同于运行时代码或真人 smoke 完成。
- [x] 已把 SPEC 与 `/goal` 的推荐合同对齐到当前工程字段：`reasonSummary/sourceEvidence/suggestedAction/safetySummary`，并把 `historyReinsert` 纳入推荐类型，避免后续按旧抽象字段重复实现。
- [x] 2026-06-07 已把深度推荐与安全回滚 SPEC 升级为 v1.1：新增执行目标树、推荐决策流程、回滚门禁和内部评审模拟；`/goal` 新增 `Checkpoint -1` 任务模式判断，区分文档整理模式和工程实现模式，防止把文档完成误报为代码/安装/真人 smoke 完成。
- [x] 已新增真人 smoke runbook：`docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md`，覆盖粘贴上次结果、History 重新插入、重写并插入、独立翻译听写、Snippets 手动/听写后检测、风格记忆边界和回滚步骤。
- [x] 已新增真人 smoke 结果模板与检查脚本：`docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md`、`npm run check:human-smoke-results`；默认结构检查通过，`-- --require-pass` 会在 Case A-I 未完成、前置检查未填或 Evidence 缺失时失败，防止误关 Phase 23。
- [x] 已新增真人 smoke 结果合同测试：`npm run check:human-smoke-results-contracts` 用临时 results 夹具证明“完整 Evidence 可通过、空 Evidence 假 PASS 会失败、Case D ENV 未说明 History 安全会失败”。
- [x] 已新增真人 smoke 前置检查预填脚本：`npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted`；脚本只写 readiness/hash/date/目标 App/权限，不填写 Case 状态或 Evidence。
- [x] 已新增前置检查预填脚本合同测试：`npm run check:prepare-human-smoke-results` 证明预填只更新前置检查、Case A-I 和顶部状态仍保持 `PENDING`，缺少 `--target-app` 会失败。
- [x] 已新增真人 smoke 逐 Case 记录脚本：`npm run record:human-smoke-case`；强制非 `PENDING` 状态必须填写 Evidence，`ENV`/`FAIL` 必须填写 Notes，且不会修改顶部状态。
- [x] 已新增逐 Case 记录脚本合同测试：`npm run check:record-human-smoke-case` 证明空 Evidence、FAIL 缺 Failure Level、非 FAIL 携带 Failure Level、Case D ENV 缺 History 安全说明都会失败。
- [x] 已新增真人 smoke 安全收口脚本：`npm run finalize:human-smoke-results`；只有临时候选 results 通过 `--require-pass` 后才会把顶部状态改为 `PASS`。
- [x] 已新增安全收口脚本合同测试：`npm run check:finalize-human-smoke-results` 证明完整 results 可 finalize，不完整 results 保持 `PENDING`。
- [x] 已新增 Phase 23 静态合同门禁：`npm run check:phase23-static-contracts` 验证推荐候选字段、推荐类型、Snippets/Translation/StyleMemory 接线、人类 smoke 文档 Case A-I、真人结果 Evidence 必填规则，以及推荐构建不调用热路径/副作用 API。
- [x] Phase 23 静态合同门禁已加固：新增深度推荐 SPEC/GOAL/评审、worktree inventory、review/commit runbook 的必需文件与关键合同检查，避免交接文档漏提交或改坏后默认 gate 仍通过。
- [x] 已新增推荐行为门禁：`npm run check:recommendations` 用样本 History/Snippets/Prefs 验证候选生成、排序、dismiss/ignore、过期过滤、隐私原文不外露、已有片段/目标语言抑制重复推荐。
- [x] 已新增风格包 ZIP 兼容门禁：`npm run check:style-pack-archive-compat` 跑真实 Rust focused tests，证明旧 v1 manifest 缺角色卡可读、新 v2 scene rule 可 roundtrip、导出 manifest 保留 scene rule、导入场景规则可重映射、legacy expert 可补默认角色卡；脚本会在 cargo 过滤到 `0 tests` 时失败，防止假绿。
- [x] 已新增 Phase 23 汇总门禁：`npm run check:phase23-gate` 默认验证工程侧可测状态，并包含静态合同和推荐行为门禁；`npm run check:phase23-gate -- --full` 增加 Rust fmt/test；`npm run check:phase23-gate -- --require-human-pass` 在真人 results 未完成时按预期失败。
- [x] 已新增工作树分组库存：`docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md`，把后端、前端、i18n、验证脚本、文档、安装备份和 SOPC 资料拆成可 review 的模块。
- [x] 已新增 Phase 23 review/commit runbook：`docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md`，明确真人 smoke 通过后按后端、前端、i18n、验证脚本、文档五组拆分提交，并排除本地备份/圆桌过程资料。
- [x] 已新增完成度审计：`docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md`，明确当前是“工程实现可测 + 安装版一致 + 验收链路可证明”，但真人 smoke 未完成，不能关闭 Phase 23。
- [x] 已新增 Phase 23 快速检查点：`docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md`，下次接手先跑 `npm run check:phase23-gate -- --full`，再按 runbook 填 results。
- [x] 2026-06-06 17:30 CST 已复跑 `npm run check:phase23-gate -- --full`，结果 `phase23Gate=true`；证据包含 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、Rust tests `375 passed / 0 failed`。工程侧全量门禁通过，逐 Case 记录与安全 finalize 合同测试已纳入，真人 results 仍为 `humanSmokeResultsComplete=false`。
- [x] 2026-06-06 17:12 CST 新增 review/commit runbook 后已复跑 `git diff --check`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate`，均通过；`npm run check:phase23-gate -- --require-human-pass` 按预期失败，原因是前置检查和 Case A-I 真人 Evidence 尚未填写。
- [x] 2026-06-06 17:15 CST 加固静态合同后复跑 `git diff --check`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate`，均通过；强制真人门禁仍按预期拦截未填写 Evidence 的 results。
- [x] 已清理 `check:human-smoke-readiness` 证据输出：`runningProcesses` 会过滤 `pgrep -fl Stype` 自身，避免并行验证时把自检命令误列为 Stype 进程；该过滤已纳入静态合同并通过默认 gate。
- [x] 2026-06-06 17:25 CST 已复跑 `npm run check:style-pack-archive-compat`，5 个导入导出 focused Rust 测试均实际匹配 `running 1 test` 并通过；脚本会拦截 `0 tests` 假绿。
- [x] 2026-06-06 17:25 CST 已复跑 `npm run check:phase23-gate`，结果 `phase23Gate=true`；本机安装版 readiness、ZIP 兼容、推荐行为、smoke results 合同与 `git diff --check` 均在默认 gate 中通过。
- [x] 2026-06-06 17:26 CST 已复跑 `npm run check:phase23-gate -- --require-human-pass`，按预期失败；当时失败点是 preflight 与 Case A-I Evidence 未填写，不是工程门禁回归。
- [x] 2026-06-06 已加固真人结果 Failure Level 语义：只有 `FAIL` 可写 `P0/P1/P2/NON_BLOCKING`，`PASS/ENV/PENDING` 必须为 `-`；已纳入 `check:record-human-smoke-case`、`check:human-smoke-results-contracts` 和 `check:phase23-static-contracts`。
- [x] 2026-06-06 17:46 CST 已用当前机器 TCC 记录和 readiness 证据补齐真人 smoke preflight：`com.openless.app` 的 Microphone / Accessibility 均为 `auth_value=2`，`npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted` 已写入 results；顶部状态和 Case A-I 仍保持 `PENDING`。
- [x] 2026-06-06 17:50 CST 已补强 `check:human-smoke-results` 的执行提示：当 Case 仍为 `PENDING` 时输出 `nextPendingCase`、`nextPendingName` 和 `nextRecordExample`；已纳入 `check:human-smoke-results-contracts` 与 `check:phase23-static-contracts`，只读提示不自动修改 Case 结果。
- [x] 2026-06-06 17:55 CST 已把 `nextRecordExample` 升级为逐 Case 中文 Evidence 模板，并同步到 runbook/checkpoint；合同测试覆盖 Case A 与 Case B 的下一项提示，避免泛化英文示例导致真人记录不可审计。
- [x] 2026-06-07 00:40 CST 已刷新当天真人 smoke preflight：TCC 查询显示 `com.openless.app` 的 Microphone / Accessibility 均授权；`npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted --date=2026-06-07` 已写入 results。随后复跑 `npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate`、`git diff --check` 均通过；`npm run check:human-smoke-results -- --require-pass` 与 `npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，当前 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`。
- [x] 2026-06-07 00:44 CST 已复跑 `npm run check:phase23-gate -- --full`，结果 `phase23GateFull=true`、`phase23Gate=true`；证据包含 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`preflightDate=2026-06-07`、Rust tests `375 passed / 0 failed`、主 chunk `320.00 kB`。随后复跑 `npm run check:phase23-gate -- --require-human-pass`，按预期失败且只显示 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`。
- [x] 2026-06-07 00:48 CST 已新增并接入 `npm run check:worktree-hygiene`：先执行 `git diff --check`，再扫描未跟踪源码/文档/脚本交付物的行尾空白、末尾换行和 merge conflict marker；当前扫描 28 个未跟踪交付物，排除 `stype-app-backups/` 与 `work/`。该门禁曾抓到 review/commit runbook 中的尾随空格，已修复；随后 `npm run check:phase23-gate` 输出 `worktreeHygiene=true`。
- [x] 2026-06-07 01:38 CST 已复跑 `npm run check:phase23-gate -- --full`，结果 `phase23GateFull=true`、`phase23Gate=true`；证据包含 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`、`worktreeHygieneScanned=28`、Rust tests `375 passed / 0 failed`、主 chunk `321.15 kB`。随后复跑 `npm run check:human-smoke-results -- --require-pass` 与 `npm run check:phase23-gate -- --require-human-pass`，均按预期失败；当前 `topStatus=PENDING`、`pendingCases=ABCDEFGHI`、`nextPendingCase=A`、`nextRecordExample` 指向 Case A 中文证据模板。
- [x] 2026-06-07 01:51 CST 已收口专家格式确定性修复：`apply_style_pack_format_only_repair` 会在专家包缺必需标题时追加缺失标题占位并重跑校验，前端显示“已自动补齐格式：...”。已通过 `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml style_pack_format -- --nocapture` 与 `npm run check:phase23-static-contracts`；仍不把它描述为完整二次 LLM 自修复专家引擎。
- [x] 2026-06-07 01:57 CST 已复跑 `npm run check:phase23-gate -- --full`，结果 `phase23Gate=true`、`phase23GateFull=true`；主 chunk `321.58 kB`，Rust full test 通过。Browser smoke 打开 History 后可见“专家格式 / 已自动补齐格式：Done When。”；`npm run check:human-smoke-results -- --require-pass` 与 `npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，当前 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`。
- [x] 2026-06-07 02:23 CST 已复跑 `npm run check:installed-bundle -- --require-match`、`npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`npm run check:phase23-gate` 与 `git diff --check`，均通过；local/installed/running hash 均为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`，主 chunk `338.12 kB` 且无 500 kB warning。`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，当前 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`。
- [x] 2026-06-07 02:28 CST 已复跑 `npm run check:phase23-gate -- --full`，结果 `phase23GateFull=true`、`phase23Gate=true`；证据包含 `phase23StaticContracts=true`、`stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`、Rust tests `375 passed / 0 failed`、主 chunk `338.12 kB` 且无 500 kB warning。强制真人门禁仍未通过，因为 Case A-I 仍未填写 Evidence。
- [x] 2026-06-07 已补强真人 smoke runbook 的逐项记录速查：Case A-I 均提供与 `check:human-smoke-results` 一致的中文 Evidence 命令，Case D 单独保留 provider/LLM 环境受限的 `ENV` 记录模板；已复跑 `npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene` 与 `git diff --check` 通过，`npm run check:human-smoke-results -- --require-pass` 仍按预期失败以拦截未真人测试的 Case A-I。
- [x] 2026-06-07 已增强 `check:human-smoke-results` 的下一项提示：新增 `nextExpectedObservation`，逐 Case 输出必须观察到的目标 App / History / UI 状态；`check:human-smoke-results-contracts` 与 `check:phase23-static-contracts` 已锁定该只读提示。复跑 `npm run check:human-smoke-results` 可见 Case A 观察重点，`-- --require-pass` 仍按预期失败，不会把未测试 Case 误标通过。
- [x] 2026-06-07 已对齐真人 smoke results 模板与 checkpoint 示例：Case A 示例 Evidence 统一包含 `History 新增记录`，results 模板也说明 `nextRecordExample` / `nextExpectedObservation` 的用途；静态合同新增 `human smoke results documents next expected observation`，复跑 `npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`git diff --check` 通过。
- [x] 2026-06-07 已修正 Phase 23 worktree inventory / completion audit / findings 验证表中过期的真人结果描述：preflight 当前为 `PASS` 且 hash 匹配，唯一强门禁失败点是 Case A-I 仍为 `PENDING` 且 Evidence 未填；同时把下一项提示统一为 `nextRecordExample + nextExpectedObservation`。
- [x] 2026-06-07 17:59 CST 目标恢复后已重新复跑 `npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`npm run check:phase23-gate` 与 `git diff --check`，均通过；local/installed/running hash 仍一致，主 chunk `338.12 kB` 且无 500 kB warning。`npm run check:human-smoke-results -- --require-pass` 与 `npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，当前唯一未完成项仍是 Case A-I 真人 Evidence，`nextPendingCase=A`。
- [x] 已通过 `cargo fmt`、目标 Rust Snippets/StyleMemory 测试、Rust 全量 `cargo test`（375 passed / 0 failed）、`npm run check:i18n-visible-copy`、`npm run build`、`npm run check:phase23-static-contracts`、`npm run check:recommendations`、`npm run check:human-smoke-readiness`、`npm run check:worktree-hygiene`；2026-06-06 复跑 `npm run build` 后主 chunk `index-o-1Kb1Ez.js` 为 `320.00 kB`，已无 Vite 500 kB warning。
- [x] 已覆盖安装本机 `/Applications/Stype.app`；最新备份路径 `stype-app-backups/Stype.app-20260607-021510`；2026-06-07 复跑 `npm run check:installed-bundle -- --require-match` 通过，安装版、本地 bundle、运行进程 hash 一致：`51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`。
- [ ] 仍需按真人 smoke runbook 完成 TextEdit 真实验证，并把 Case A-I 的 Status、Evidence/Notes 填入真人 smoke results；全部满足后运行 `npm run check:phase23-gate -- --require-human-pass`，通过后才能把 Phase 23 标记为真人验收通过。
- [ ] 真人 smoke 通过后，按 review/commit runbook 分组 staging/review/commit；不要把产品代码、安装备份和 SOPC 圆桌过程资料混在一次提交里。
- [x] 浏览器 smoke 已完成：Translation 推荐卡可见；StyleMemory 推荐卡可生成可编辑草稿；Snippets 总开关可开启/关闭并显示反馈。

范围：

- 只补计划中的前端实现和交互逻辑；本阶段不直接修改产品代码。
- 延续现有 React/TypeScript 页面结构，不新增营销页，不改变 bundle id / Keychain 服务名。
- 关键用户下一步必须可见，不依赖 hover-only tooltip。
- 默认听写主路径保持干净：普通听写不因 Snippets、风格记忆或翻译配置而增加额外确认步骤。

### 前端页面与组件分工

1. `History.tsx`：复用工作台
   - 保持当前左侧列表 + 搜索/筛选 + 右侧详情的布局。
   - 在详情行动区补齐四类操作：`复制`、`重新插入`、`重写并复制`、`重写并插入`。
   - `重新插入` 使用当前历史项的 `finalText`，不走 ASR/LLM。
   - `重写并插入` 先调用当前 repolish 逻辑，再调用统一插入命令；失败时降级为复制并提示。
   - 操作按钮需要明确 busy 状态，避免用户连续点击造成重复插入。

2. `Settings.tsx` / `ShortcutsSection.tsx`：快捷键与开关入口
   - 新增“粘贴上次结果”快捷键设置，和听写、翻译、QA、场景识别、输出长度热键同级。
   - 翻译听写继续保留目标语言设置，但文案从“翻译快捷键”收敛为“翻译听写快捷键”，说明它是独立听写入口。
   - 快捷键冲突检测必须覆盖新快捷键：听写、翻译听写、QA、场景识别、输出长度、打开应用、切换风格之间不能重叠。

3. `Capsule.tsx` / `ResultCard.tsx`：即时反馈
   - 粘贴上次结果：胶囊显示“已粘贴上次结果”或“没有可粘贴的上次结果”。
   - History 重新插入：Result Card 或 toast 显示 `已重新插入 / 已复制，请手动粘贴 / 插入失败`，不伪装成新听写。
   - 翻译听写：录音中显示目标语言 badge，例如“翻译到 English”；未设置目标语言时显示明确阻塞提示。
   - Snippets 命中时显示片段名和触发来源；需要确认的片段先展示确认浮层，不直接插入。

4. `Snippets` 页面（P2 新增）
   - 新增轻量页面或 Settings 子页，优先使用现有 `Card / Btn / Pill / Icon / SettingRow` 组件。
   - 布局采用“片段列表 + 右侧编辑区”：名称、触发词、展开内容、适用 App、启用状态、是否需要确认。
   - 不做复杂资料库；第一版只支持本地 JSON persistence、搜索、启用/禁用、新建、删除、测试展开。

5. `Style` / 个性化入口（P3）
   - 跨会话风格记忆不放进专家包高级 Prompt 里直接黑箱运行。
   - 已新增“我的表达习惯”面板，展示用户确认保存的短摘要：全局偏好、禁用表达、按 App/风格包的偏好。
   - 当前 P3 第一版使用“生成草稿 → 用户编辑 → 保存/清空/关闭”的确认式流程；P2.5 已把推荐卡片并入该面板，采用建议只生成可编辑草稿，保存前不进入 runtime。

### 用户操作流程

1. 粘贴上次结果
   - 用户完成一次听写或重写插入。
   - 后端记录最近一次可复用结果。
   - 用户按“粘贴上次结果”快捷键。
   - 若有结果：直接插入目标 App；若 AX 插入失败，复制到剪贴板并提示手动粘贴。
   - 若无结果：胶囊提示“还没有可粘贴的上次结果”。

2. History 重新插入
   - 用户打开 History，搜索或选择一条记录。
   - 点击“重新插入”。
   - 系统将该条 `finalText` 插入当前前台 App。
   - 成功、复制兜底、失败三种状态都必须可见；不得修改原 History 记录。

3. History 重写并插入
   - 用户选择一条 History。
   - 点击“重写并插入”。
   - UI 显示 loading；后端按当前风格或同一风格包当前版本重写。
   - 重写成功后插入前台 App；失败时保留原记录并显示错误。
   - 用户仍可选择“重写并复制”，两者文案必须区分。

4. 独立翻译听写
   - 用户在 Settings 选择目标语言并设置翻译听写快捷键。
   - 按住翻译听写快捷键开始录音，松开结束。
   - 胶囊显示录音状态和目标语言。
   - ASR 原文保存到 History，`finalText` 为目标语言文本。
   - 翻译模式不走专家包、不走场景识别、不走风格记忆，避免用户误以为翻译结果被其他智能层改写。

5. Snippets
   - 用户在 Snippets 页面创建片段，例如“会议纪要模板”。
   - 用户可设置触发词，例如“插入会议纪要模板”。
   - 当前 P2 已支持在页面中用模拟口述测试本地触发器，命中后可手动插入片段内容。
   - 当前 P2 已返回 `requiresConfirmation` 风险标记：短触发词、长片段或用户标记的片段必须先确认。
   - P2.1 已把“听写完成后自动检测 → 确认浮层 → 展开/取消”接入主流程，并提供默认关闭的总开关。
   - 未命中时继续普通润色；总开关关闭、Raw 或翻译路径下完全不经过 Snippets。

6. 跨会话风格记忆
   - 当前系统可从 History 安全证据生成“表达习惯”草稿，只展示计数、App、风格包名称和摘要，不展示完整私密原文。
   - 用户确认保存后写入独立 `style-memory.json`。
   - 普通润色时只注入短摘要；Raw、翻译听写、Snippets 直接展开不使用风格记忆。
   - 用户可以随时关闭、清空、编辑，关闭后下一次请求立即不再注入。

### 反馈与状态规则

- `inserted`：真实插入成功，显示“已插入”。
- `pasteSent`：已发送粘贴动作但不能证明目标 App 接收，显示“已尝试粘贴”。
- `copiedFallback`：已复制到剪贴板，显示“已复制，请手动粘贴”。
- `failed`：显示失败原因和可操作下一步。
- 所有新增按钮都要有 disabled/busy 状态，避免重复触发。
- 所有新增中文文案必须进入 `src/i18n/*`，并纳入 `check:i18n-visible-copy`。

### 验收标准

- 计划层面：本节能独立说明每个功能的页面入口、组件互动、用户流程、反馈机制和风险边界。
- 前端实现层面：后续实现时不得把关键行动藏在 hover tooltip 中，不得让普通听写路径多出额外确认步骤。
- 交互层面：用户能区分“复制”“重新插入”“重写并复制”“重写并插入”；翻译听写能和普通听写明显区分。
- 架构层面：`History` 负责复用，`Settings/Shortcuts` 负责配置，`Capsule/ResultCard` 负责即时反馈，`Snippets` 负责本地片段管理，风格记忆负责可控个性化摘要。

### 测试方式

- 文档审核：确认本节与 `architecture.md` 的 UI 边界一致。
- 前端门禁（实现后执行）：`npm run build`、`npm run check:i18n-visible-copy`、`git diff --check`。
- 交互 smoke（实现后执行）：Notes/TextEdit 中验证“粘贴上次结果”“History 重新插入”“翻译听写”三条真实路径。
- 回归检查：普通 Raw 听写不出现 Snippets 确认、不注入风格记忆、不被翻译目标语言影响。

---

## Phase 24: Stype 1.3.2-1 阶段性正式包发布

目标：把当前版本固定为一个可继续优化的阶段性版本，同步文档、验证记录、发布边界，并生成 Developer ID 签名的 macOS 桌面发布物。

### 已完成/执行中

- [x] 确认当前版本号同步：`package.json`、`tauri.conf.json`、`Cargo.toml` 均为 `1.3.2-1`。
- [x] 确认可用签名身份：`Developer ID Application: feng yang (42M7GZT4B7)`。
- [x] 确认当前机器没有可用 `notarytool` keychain profile；本阶段不伪装为已公证版本。
- [x] 新增阶段发布记录：`docs/superpowers/reports/2026-06-24-stype-1.3.2-1-stage-release.zh-CN.md`。
- [x] `architecture.md` 同步 8 个专家包、Developer ID 阶段发布链路和公证边界。
- [x] `README.zh.md` 同步当前 Stype 阶段版能力与 macOS 签名边界。
- [x] `findings.md` 追加本阶段 release audit，记录已通过 gate 和剩余风险。
- [x] 生成桌面发布目录：`~/Desktop/Stype-1.3.2-1-stage-20260624-macOS-aarch64`。
- [x] 生成 Developer ID 签名 `Stype.app`、DMG、app.zip、SHA256SUMS、签名检查输出和 source snapshot。
- [x] 复跑签名校验、`spctl`、`git diff --check` 和核心 app gate。

### 发布边界

- 本阶段是“Developer ID 签名阶段正式包”，不是已 Apple notarized/stapled 的公开互联网分发包。
- 自动场景识别默认仍为关闭；新增专家包不改变用户普通听写速度。
- 当前 dirty worktree 很大，不直接把所有文件混成一个 git 提交；阶段版本通过桌面发布物、发布报告、source snapshot 和 patch 固定。

---

## Phase 25: Stype 1.3.2-1 最新公证版登记与局域网配置同步

目标：把 `1.3.2-1` 的 macOS Apple Silicon 公证包登记为当前最新版，并确认本机、`test-mac-e`、`test-mac-b` 使用同一套 Stype 版本和 provider 模型配置。

### 已完成

- [x] 选定 latest source：`~/Desktop/发布app/stype`，版本 `1.3.2-1`，架构 `aarch64`。
- [x] 将 latest 取用入口同步到 `~/Desktop/app/stype最新版`。
- [x] 桌面 latest 目录包含 `Stype.app`、DMG、app.zip、`SHA256SUMS.txt`、`NOTARIZATION_REPORT.zh-CN.md`、`RELEASE_NOTES.zh-CN.md`、`LATEST.zh-CN.md` 和技术校验资料。
- [x] 确认 latest 包已完成 Developer ID 签名、Apple notarization、App staple、DMG staple 和本机校验。
- [x] 确认 latest App 二进制 SHA256：`cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73`。
- [x] 本机、`test-mac-e`、`test-mac-b` 的 `/Applications/Stype.app` 均为 `1.3.2-1`，App 二进制 hash 与 latest 一致。
- [x] 本机、`test-mac-e`、`test-mac-b` 的 provider 配置已统一到 ASR `Seed-ASR2.0` 与 LLM `Doubao-Seed-2.0-mini`；实际可调用 Ark 模型 ID 为 `doubao-seed-2-0-mini-260428`。
- [x] 本机、`test-mac-e`、`test-mac-b` 均已完成 provider 网络 smoke：LLM 返回 200，ASR WebSocket 返回 101 Switching Protocols。

### 发布边界

- 当前 latest 只登记 macOS Apple Silicon / `aarch64` 产物；没有登记 Intel x86_64 或 Universal 包。
- 配置同步验证到 provider 网络连通和 App 版本一致；仍需真人语音输入 smoke 来确认最终插入文本与预期完全一致。
- 凭据只存在各机器本机 Keychain 或由 Stype 迁移进 Keychain；文档不记录 API Key、Access Token 或 Secret Key。
