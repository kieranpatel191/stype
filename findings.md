# Stype v0.4 Joint Audit Report

**日期:** 2026-05-16  
**范围:** 当前 `openless-all/app` 代码、`docs/superpowers` 规划/验收文档、构建与本机 smoke 证据  
**结论:** v0.4 已达到友好用户试用门槛，但不应直接升级为公开发布。主要风险从“链路是否能跑通”转为“隐私日志、诊断可信度、架构文档缺口、专有词准确性和小白可理解性”。

## 1. 审计证据

- `npm run build` 通过；Phase 4 code split 后主 chunk 从约 `639-643 kB` 降到当前 `486.01 kB`，已低于 500 kB warning 线。
- `cargo check --manifest-path src-tauri/Cargo.toml` 通过；当前有 `85 warnings`，包括 `src/coordinator.rs:2030` unreachable statement。
- 项目根目录不存在 `architecture.md`；`AGENTS.md` 引用的 `docs/openless-development.md` 和 `docs/openless-overall-logic.md` 也不存在。
- v0.4 验收报告显示 TextEdit、USB 麦克风、火山 ASR、右 Option 热键、插入链路已完成 smoke。

## 2. 问题清单

| ID | 优先级 | 角色 | 问题 | 证据 | 建议 |
|---|---|---|---|---|---|
| F-001 | P0 | Senior Full-Stack Engineer | ASR/LLM 日志会写入用户语音文本或模型响应正文，公开试用前有隐私风险。 | `openless-all/app/src-tauri/src/asr/volcengine.rs:473-477` 记录 ASR server JSON；`openless-all/app/src-tauri/src/polish.rs:546-548` 记录 LLM response body。 | 默认只记录状态、长度、log id、错误码；正文日志必须 behind debug flag 且脱敏。 |
| F-002 | P1 | Senior Full-Stack Engineer | Stype Doctor 可能把 LLM 可调用性误判为 OK。最近一次原文输入成功并不等于 LLM 默认模型可调用。 | `openless-all/app/src-tauri/src/commands.rs:572-588` 通过 latest session 无 error 推断 LLM ok。v0.4 smoke 为 Raw 模式，未证明 LLM 调用。 | 把 “LLM configured” 与 “default model callable” 拆开；仅由真实 `validateProviderCredentials('llm')` 或短期缓存标记 verified。 |
| F-003 | P1 | System Architect | 架构文档缺失/过期：没有 `architecture.md`，且 `AGENTS.md` 指向不存在的产品/逻辑文档。 | `architecture.md`、`docs/openless-development.md`、`docs/openless-overall-logic.md` 均缺失。 | 新增 `architecture.md`，同步 AGENTS 引用，明确 Coordinator、Provider、History、Style、Doctor、QA 数据流边界。 |
| F-004 | P1 | Senior UI/UX Designer | Doctor 只展示前 5 个检查项，详情靠 tooltip；小白用户很难知道“下一步做什么”。 | `openless-all/app/src/pages/Overview.tsx:529-587` 使用 `slice(0, 5)`、单行省略和 `title`。 | 展开完整检查列表；把最高优先级 next action 做成主按钮。 |
| F-005 | P2 | Senior UI/UX Designer | 个人词条冲突只以“冲突”标签和 hover title 呈现，触屏或小白用户不可操作。 | `openless-all/app/src/pages/Vocab.tsx:647-655` 与 `683-685`。 | 给冲突词条增加可见原因、受影响词、建议操作：禁用其中一个 / 限定应用 / 改成普通优先级。 |
| F-006 | P2 | Senior Full-Stack Engineer | Rust warnings 过多，容易掩盖真正回归。 | `cargo check` 通过但输出 `85 warnings`。 | 不要求一次清零；先建立 warning baseline，P1 代码新增不得增加 warning。 |
| F-007 | P2 | Senior Full-Stack Engineer | 前端主 chunk 超 500 kB，Settings/Style/History 继续增长会影响冷启动。 | `npm run build` 输出 `index-D79Lsp8f.js 639.42 kB`。 | 用 `React.lazy` 或路由级 dynamic import 拆 Settings/History/Style。 |
| F-008 | P2 | AGI System Expert | v0.4 smoke 暴露专有词误识别，准确性系统还缺“真人样本 -> 词条建议 -> 验证集”的闭环。 | v0.4 报告记录 `Stype -> star`、`右 Option -> you`。 | v0.5 建立本地 accuracy eval set，把真实错词进入“候选词条/热词建议/回放验证”。 |
| F-009 | P3 | Senior UI/UX Designer | 新增 Doctor / Vocab / History 文案存在硬编码中文，国际化不完整。 | `Overview.tsx:532-558`、`Vocab.tsx:441-469`、`History.tsx:255-300` 有中文常量。 | 先不阻塞中文试用；公开多语言前迁移到 `src/i18n/zh-CN.ts` 等资源文件。 |

## 3. 专家分角色意见

### Senior Full-Stack Engineer

整体判断：主链路已经能跑通，但 F-001/F-002 是需要优先修的工程风险。隐私日志不是“优化项”，语音输入工具默认会处理用户高敏内容，日志里出现 ASR/LLM 正文会让后续 bug report、截图、分享日志都变危险。Doctor 的 LLM 判断也应更严格，否则用户会被“可以试用”误导。

建议顺序：

1. 先修日志脱敏。
2. 再修 LLM callable 的真实验证状态。
3. 然后处理 warning baseline 和 chunk split。

### System Architect

整体判断：实际代码里 Coordinator 仍是核心中枢，Provider、History、Style、QA 都已经接入，但架构说明没有跟上。`AGENTS.md` 提到的两份核心逻辑文档不存在，`architecture.md` 也缺失，这会让下一阶段任何人扩展 ASR、Style Pack、Doctor 或 QA 时只能读大文件猜边界。

建议：

1. 新增 `architecture.md`，把“真实数据流”和“不可跨越边界”写清楚。
2. 把 Stype Doctor 的状态来源写成 contract：哪些来自权限实时 probe，哪些来自历史，哪些来自主动验证。
3. 把 `rawTranscript`、personal term、correction rule、LLM polish 的顺序画成明确 pipeline。

### Senior UI/UX Designer

整体判断：v0.4 的方向对了，小白用户能看到 Doctor、History 和 Vocab 学习入口，但目前很多信息仍是“工程师知道在哪里看”。Tooltip、截断文本、只展示前 5 项，对普通用户不够友好。

建议：

1. Doctor 首页只说一句最重要的阻塞，并给一个主按钮。
2. 完整检查项放在可展开列表，不依赖 hover。
3. 个人词条冲突必须可见、可解释、可一键处理。

### AGI System Expert

整体判断：当前完成度是“工程 v0.4 可试用”，不是“产品成熟版”。系统已经有局部智能：App Profile、个人词条、History learning、Style Pack；但还缺一个持续学习评估闭环，也缺真人样本集来衡量“越用越懂我”是否真的发生。

反对意见/风险预警：

> 不建议现在把 v0.4 叙述为公开发布。真实 smoke 已经证明链路可用，但专有词误识别、隐私日志、Doctor 可信度和架构文档缺口都说明它更适合进入小范围友好用户试用。若直接公开，会把“技术可用”误包装成“产品稳定”，这会损害第一批用户信任。

## 4. 修复优先级

| 优先级 | 必须先做 | 原因 |
|---|---|---|
| P0 | F-001 日志脱敏 | 涉及用户语音/LLM 内容隐私，公开试用前必须处理。 |
| P1 | F-002 Doctor LLM 可信度、F-003 architecture.md、F-004 Doctor 小白路径 | 影响用户判断、团队扩展和首次使用成功率。 |
| P2 | F-005 词条冲突操作、F-006 warning baseline、F-007 code split、F-008 accuracy eval | 影响长期质量和产品打磨。 |
| P3 | F-009 i18n 文案迁移 | 中文优先阶段不阻塞，公开多语言前处理。 |

## 5. 保留项

- 不建议回滚 v0.4 的 Style Pack / Doctor / History / Vocab 方向。
- 不建议在 v0.4 主路径引入公开 Marketplace。
- 不建议为了消除专有词误识别而直接黑箱自动学习；仍应保持用户确认。
- 不建议把所有 warnings 一次性清空；先建立 baseline，避免大规模无关改动。

## 6. 执行更新

**更新时间:** 2026-05-16

已处理：

- F-001：ASR/LLM 默认日志已改为安全摘要，不再记录 ASR 完整 JSON、LLM response body 或 SSE payload preview；新增单测防止用户原文进入摘要。
- F-002：Stype Doctor 已拆分 `LLM configured` 与 `LLM callable`。`LLM callable` 只信主动 Provider Check 的本进程缓存，不再把 Raw 输入成功当作模型可调用。
- F-003：已新增 `architecture.md`，并更新 `AGENTS.md` 中失效的 `docs/openless-development.md` / `docs/openless-overall-logic.md` 引用。
- F-004：Overview Stype Doctor 已改为展示全部检查项，并突出最高优先级 next action。
- F-005：Vocab 冲突词条已显示冲突读法、冲突对象、适用范围和建议操作，不再依赖 hover tooltip。

仍待后续：

- F-006：已建立 Rust warning baseline；最近成功基线为 `85 warnings`，本轮复跑因本机 Homebrew OpenSSL 动态库权限阻塞，公开发布前需在正常 toolchain 环境复跑。
- F-007：已将 Settings/History/Vocab/Style/Translation/SelectionAsk 拆成懒加载 chunk；主 chunk 降至当前 `486.01 kB`。
- F-008：已新增 `personal-accuracy-v0` 本地评测集，`12 cases / 11 corrections` 可重复运行。
- F-009：Overview Doctor、Vocab 常用说法/冲突解释、History 修正来源/学习入口新增文案已迁移到 `zh-CN / zh-TW / en / ja / ko`，并新增 `npm run check:i18n-visible-copy` 自动门禁。

追加 UI Phase 1：

- 已将外壳窗口标题、侧栏品牌和基础 `app.name` 统一为 `Stype`，但系统级 bundle id / Keychain service 暂不迁移。
- Overview 首屏信息层级已调整为“首次测试状态 → Stype Doctor → Provider → 指标”，让普通用户先判断能否开始说话，再看工程细节。
- 首次测试状态卡已强化为主状态面板，显示更清晰的状态图标、标题、快捷键 keycap 和对应行动。

追加 Provider 模型 UI：

- Settings 中不再向普通用户展示“候选模型 / 未验证模型”；按钮改为“刷新可用模型”。
- 供应商返回列表仅作为内部候选池，逐个真实验证后只把通过的模型放入下拉。
- 验证过程会恢复原默认模型；用户选择模型后再次验证，通过才保留为默认。

追加真实输入测试向导：

- Overview 首测状态下方新增“三步真实输入测试”：准备好、录一句、看结果。
- 向导复用现有权限、Provider、capsule 和最近历史状态，不新增后端命令。
- 风险提示：主 chunk 已到 `494.06 kB`，后续 Overview 首屏继续加功能前应考虑拆分低频诊断 UI。

追加 Overview Doctor 懒加载：

- 已将低频 Stype Doctor 详情从 `Overview.tsx` 拆到 `OverviewDoctor.tsx`。
- Overview 首屏只保留轻量 loading 卡片，并用 `React.lazy` / `Suspense` 加载诊断详情。
- `npm run build` 已确认主 chunk 降至 `490.37 kB`，并生成独立 `OverviewDoctor-BEnJ_m4H.js 4.69 kB`。

追加 Provider 可用模型验证体验：

- Settings 的“刷新可用模型”仍只展示真实验证通过的模型，但验证过程新增进度条与通过数量。
- 进度信息只展示数量，不展示候选模型名称，避免把“候选模型”重新暴露给普通用户。
- 验证完成后会显示可用模型数量，并说明未通过模型已隐藏；用户选择模型后仍需再次验证通过才保留为默认。

追加 Settings 可见文案门禁：

- `npm run check:i18n-visible-copy` 已纳入 `src/pages/Settings.tsx`，防止 Provider 设置页后续再新增硬编码中文 UI 文案。
- Settings 中仅保留两个 provider 错误分类 token 的窄豁免：`凭据被拒` 与 `超时`，且必须出现在 `message.includes(...)` 判断中。
- 当前门禁输出已更新为 `i18n visible-copy guard ok: 5 files`，并覆盖 Style 页。

追加 UI Phase 4 首次配置闭环：

- Settings → Provider Doctor 下新增“三步首次配置路径”：语音识别、系统权限、真实输入。
- 当 ASR、麦克风/辅助功能、热键都就绪时，主行动统一为“回概览测试”；点击后关闭 Settings 并回到 Overview。
- Provider Doctor 上方仍保留“验证默认 LLM”，但不再抢占首次真实输入主路径，避免小白把“AI 润色验证”误解为“能不能先说一句”的前置条件。
- 已补齐 `zh-CN / zh-TW / en / ja / ko` 文案，并通过 Settings 可见文案门禁。

追加专家风格包 / Agent Brief 输入层：

- 已新增 `编程 Agent Brief`、`网页设计 Brief`、`视效 Prompt 专家` 三个内置专家包，目标是把短口述、脏语料和模糊需求整理成可直接交给 Agent 的专业 Brief / Prompt。
- 专家包继续复用本地 StylePack 运行链路，通过 `style_pack_runtime_prompt` 注入 LLM polish，不引入独立 prompt 系统或公开 Marketplace。
- 新增规则明确允许“短口述 → 专业化扩写”，但只能补结构、专业字段、验收点、视觉控制项等表达层内容，禁止编造事实、路径、技术选型、品牌故事、人物身份或已完成结论。
- 已修复 `structured` 基础模式下多个内置包共存时的同步风险：legacy `styleSystemPrompts.structured` 只从 `builtin.structured` 同步，不会被专家包覆盖。
- Style 页面已标记专家包，并显示“短口述 → 专业 Agent 语料”；浏览器 mock 已补齐专家包，视觉预览截图为 `/tmp/stype-expert-style-packs.png`。

---

# Stype v0.5 Standard Expert Panel Review Joint Audit Report

**日期:** 2026-05-18  
**范围:** v0.5 AGI Input Layer 计划、目标、验收报告、`architecture.md`、核心 Rust/TS 代码、Style/History/Result Card/Doctor/Settings/Vocab 交互  
**执行边界:** 本轮只读审查 + 更新 `findings.md` / `task_plan.md`；未经用户确认，不执行代码修复。  
**联合结论:** v0.5 已经形成“可解释智能输入层”的工程雏形，但不能称为端到端完成的 AGI 级语音输入法。当前最主要问题不是“功能不存在”，而是：状态表达过满、速度字段缺真实 producer、默认链路仍同步等待智能层、新 bundle 未真人 smoke、部分 UI 会把复制/尝试粘贴包装成已上屏。

## 1. 审计证据

- `npm run build` 本轮复跑通过，但主 chunk 为 `519.88 kB`，触发 Vite `Some chunks are larger than 500 kB` warning。
- `docs/superpowers/reports/2026-05-18-stype-v05-acceptance.zh-CN.md` 明确记录：新 bundle 已打包签名，但未覆盖 `/Applications/Stype.app`，未完成新 bundle 真人听写 smoke。
- `docs/superpowers/reports/2026-05-18-stype-v05-latency-baseline.zh-CN.md` 显示：`insertDoneMs p50=880ms / p95=5560ms`，`micReadyMs/asrFirstPartialMs/firstInsertMs` 在旧历史样本中全部缺失。
- `openless-all/app/src/components/ResultCard.tsx:17` 当前只把 `failed` 视为失败，其余状态统一显示插入成功语义。
- `openless-all/app/src-tauri/src/coordinator/dictation.rs:1604` 在缺失时把 `first_insert_ms` 回填为 `insert_done_ms`，而 `mic_ready_ms/asr_first_partial_ms` 没有真实采集点。
- `openless-all/app/src-tauri/src/coordinator.rs:880` 的 `OriginalStylePack` 通过当前 store 的同 ID pack 重新查找，不是严格复现历史时刻 prompt。
- `openless-all/app/src/pages/Style.tsx:342` 的排序没有消费 `recentStylePackIds`。

## 2. 问题清单

| ID | 优先级 | 角色 | 问题 | 证据 | 建议 |
|---|---|---|---|---|---|
| V5-F001 | P0 | Senior UI/UX Designer | Result Card 把 `pasteSent` / `copiedFallback` 包装成“已上屏”，会误导小白和 smoke 判断。 | `ResultCard.tsx:17` 只区分 `failed` 和非 `failed`。 | 状态拆成“已写入 / 已尝试粘贴 / 已复制需手动粘贴 / 未写入”，fallback 时给轻 CTA。 |
| V5-F002 | P0 | AGI System Expert | v0.5 验收结论过强，新 bundle 没有完成真实安装版听写闭环。 | acceptance 报告同时写“代码级完成”和“未覆盖 `/Applications` / 未真人 smoke”。 | 将公开表述改为 `Smart Input Layer RC`；补 3 次 Raw + 3 次专家风格包真实 smoke。 |
| V5-F003 | P0 | AGI System Expert | 速度核心未达到 v0.5 自己的门槛，新增速度字段缺真实样本。 | latency report：`insertDoneMs p50=880ms`，新增字段全 missing；`dictation.rs:1604` 回填 `firstInsertMs`。 | 建立真实 producer；用 20 条新会话按 Raw/Light/Expert 分组测 p50/p95。 |
| V5-F004 | P1 | System Architect | Fast Core 与 Smart Layer 仍未真正解耦，默认上屏仍会等待 LLM/风格包路径。 | `dictation.rs` 先 await translation/streaming/polish，再进入插入。 | 抽出 Fast Core contract，LLM polish 变后台增强或明确哪些 pack 会阻塞。 |
| V5-F005 | P1 | Senior Full-Stack Engineer | `OriginalStylePack` 不是严格“当时风格”，只是同 ID 当前版本。 | `types.rs:134` snapshot 不含 prompt/hash；`coordinator.rs:880` 当前 store 查 pack。 | 改文案为“同一风格包当前版本”，或保存 revision/hash 并做 best-effort 校验。 |
| V5-F006 | P1 | AGI System Expert | Doctor `ready_for_trial` 语义偏宽，`Unknown/Warning` 也会被算作 ready。 | `commands.rs:719-721` 只排除 `Blocked`。 | 拆成 `Raw Ready / Smart Ready / Release Ready`，不要把 unknown 当成已验证。 |
| V5-F007 | P1 | System Architect | `contextUsage` 只有布尔值，且 `usedPersonalTerms` 混合“实际纠错”和“最终文本命中”。 | `types.rs:143`；`dictation.rs:1613`。 | 增加 `contextEvidence`：turnCount、windowMinutes、matchedTermCount、appliedCorrectionCount、截断状态。 |
| V5-F008 | P1 | AGI System Expert | 后端保存 `recentStylePackIds`，Style UI 没有用于排序/分组。 | `commands.rs:258` 写 recent；`Style.tsx:342` 排序未引用。 | Style 页面显式展示“最近使用”或把 recent 作为 active 后第二排序因子。 |
| V5-F009 | P1 | Senior Full-Stack Engineer | Result Card 失败链路不可观测，empty transcript / ASR 失败不 emit result-card 事件。 | `dictation.rs:1253` empty transcript 写 History 后 return；只成功路径 emit。 | 给失败 history 也 emit failed payload，或统一 ResultCardPayloadBuilder。 |
| V5-F010 | P2 | Senior UI/UX Designer | 内置 Raw 等风格包露出删除入口，削弱安全逃生路径。 | `Style.tsx:705` raw pack 可删除。 | 内置包只允许设为当前/重置/查看；删除仅给 imported/custom。 |
| V5-F011 | P2 | Senior UI/UX Designer | History “用当时/当前风格重写”实际只复制，不覆盖历史也不上屏。 | `History.tsx:248-255` repolish 后 `copyTextToClipboard`。 | 文案改成“重写并复制”，toast 明确“不覆盖历史、不自动上屏”。 |
| V5-F012 | P2 | AGI System Expert | History → Vocab 可能把专家风格包扩写误判为“听错词”。 | `vocabPrefill.ts:22-37` 只比较 raw/final，抽不出就全文。 | 只对 ASR 原文与确定性纠错差异建议学习；专家扩写默认不触发词库建议。 |
| V5-F013 | P2 | Senior Full-Stack Engineer | snapshot / latency 脚本更像报告，不是 gate；空样本也 exit 0。 | `check-style-pack-session-snapshot.mjs:37`；`check-latency-baseline.mjs:45`。 | 增加可选 `--require-samples` / `--require-fields` 模式用于 release gate。 |
| V5-F014 | P2 | Senior Full-Stack Engineer | 前端主 chunk 回升到 519.88 kB，冷启动风险再次出现。 | `npm run build` 输出 `index-_hCvvFj6.js 519.88 kB`。 | 拆 `ResultCard`/低频设置逻辑或进一步 manualChunks，恢复 500 kB 以下。 |
| V5-F015 | P3 | Senior Full-Stack Engineer | History 按整段 `Vec<DictationSession>` 反序列化，单条 v0.5 snapshot 损坏可能拖垮整个列表。 | `persistence.rs` `read_locked` 整体读写模式。 | 增加 malformed v0.5 snapshot fixture，必要时隔离坏记录。 |
| V5-F016 | P3 | Senior UI/UX Designer | Style 页大量文案用 `isEnglish` 手写分支，不受 i18n 门禁充分覆盖。 | `Style.tsx:117-130`。 | 将 Style 核心文案迁入 `i18n`，至少覆盖 v0.5 新入口。 |

## 3. 专家分角色意见

### Senior Full-Stack Engineer

没有发现 P0 崩溃级工程问题，但 v0.5 的多个“检查”只是证明字段存在，不证明真实闭环成立。最应先修的是：失败 Result Card 事件、速度字段 producer、`OriginalStylePack` 语义、脚本 gate 强度。否则后续会出现“报告全绿、真实产品没证据”的假闭环。

### System Architect

v0.5 文档里有 Fast Core / Smart Layer 的正确方向，但代码仍主要是 Coordinator 深处的同步深调用。短期不建议大拆架构，但要抽三个 interface seam：`SessionContextBuilder`、`StylePackExecutionPlan`、`ResultCardPayloadBuilder/Emitter`。这样可以把复杂度集中起来，提高 locality，而不是让 `dictation.rs` 持续膨胀。

### Senior UI/UX Designer

最大体验风险是“状态说得太满”。复制兜底、尝试粘贴、旧记录成功，都不能展示成“已上屏”。另外，AGI 上下文能力不应默默混进默认路径；它需要高级/隐私语义和展开解释，否则小白会以为自己只是在普通听写。

### AGI System Expert

反对意见：不建议继续把当前状态称为“AGI Input Layer 已完成”。更准确的定位是 **Stype v0.5 Smart Input Layer RC / 可验证候选版**。距离 AGI 级语音输入法还差三件事：真实新 bundle smoke、硬延迟门禁、可审计上下文与学习闭环。

## 4. 修复优先级

| 优先级 | 必须先做 | 原因 |
|---|---|---|
| P0 | V5-F001、V5-F002、V5-F003 | 直接影响用户是否被误导、是否完成真实闭环、是否满足速度目标。 |
| P1 | V5-F004、V5-F005、V5-F006、V5-F007、V5-F008、V5-F009 | 影响架构可信度、状态可信度、上下文透明度和风格包核心闭环。 |
| P2 | V5-F010、V5-F011、V5-F012、V5-F013、V5-F014 | 影响小白误操作、学习流质量、发布门禁和冷启动。 |
| P3 | V5-F015、V5-F016 | 不阻塞下一轮高优先级修复，但应进入硬化计划。 |

## 5. 保留项与边界

- 不建议回滚 v0.5 的风格包身份、Result Card、History 复写入口和 context chips 方向。
- 不建议为了“当时风格”直接把完整 prompt 写入 History；可以先用 hash/revision 或文案降级。
- 不建议马上做大规模 Coordinator 重构；先抽小 seam，再做真实 smoke。
- 不建议继续增加默认路径上的智能能力，直到 `firstInsertMs/insertDoneMs` 有真实样本并低于门槛。
- 在用户确认前，不执行上述 P0/P1 代码修复。

---

# Stype v0.6 Expert Optimization Review

**日期:** 2026-05-18
**范围:** 用户反馈的 V0.6 体感不足、速度提升不明显、编程类语料专家包不生效、UI 看不出版本差异。
**专家组:** Performance Expert、AGI System Expert，结合既有 v0.5 审计结论与当前安装版/History 证据。
**联合结论:** V0.6 不能继续靠“功能已接入”来证明升级。当前真正要解决的是四件事：真实安装版一致性、默认快路径保护、专家包格式合同强约束、版本差异可视化。若这四件事没有闭环，用户继续真实测试时仍会感觉“没变化”。

## 1. 新证据

- `/Applications/Stype.app` 与本地新 bundle 二进制 hash 不一致；运行中的也是 `/Applications/Stype.app`。因此当前用户真实测试不能直接证明本轮最新代码效果。
- 最新只读 History 统计显示：`micReadyMs p50=108ms / p95=113ms` 表现好；`asrFirstPartialMs p50=974ms / p95=1484ms` 未达到原计划 `p50 < 500ms`。
- `firstInsertMs` 全局 p50 约 `3302ms`、p95 约 `6443ms`；分组后 Raw p50 约 `552ms`，`编程 Agent Brief` p50 约 `3772ms`、p95 约 `6443ms`。
- 专家包真实问题不是“不存在”，而是 `StylePack` 同时承担模式和专家合同，历史上下文、App profile、项目事实最终主要靠自然语言 prompt 混合优先级。
- 当前没有独立 v0.6 release notes / readiness strip，导致用户无法从视觉和 UI 上看出版本差异。

## 2. 新问题清单

| ID | 优先级 | 角色 | 问题 | 建议 |
|---|---|---|---|---|
| V6-F001 | P0 | Performance Expert | 安装版 hash 与本地 bundle 不一致，导致真实测试可能仍在测旧包。 | 新增 installed bundle gate；hash 不一致时 smoke 直接失败。 |
| V6-F002 | P0 | Performance Expert | Raw 快、Expert 慢被全局统计混在一起，容易误判“整体速度”。 | latency baseline 必须按 `FastRaw / Light / Expert` 分 lane 输出 p50/p95。 |
| V6-F003 | P0 | AGI System Expert | 专家包格式依赖 prompt 自觉，没有代码级 FormatValidator。 | 新增专家包 required sections、污染样例、format-only repair。 |
| V6-F004 | P1 | AGI System Expert | 上下文不是强类型 capsule，历史输出容易变成格式样例。 | 建 `ProjectContextCapsule`，只传事实、术语、未知项和截断状态。 |
| V6-F005 | P1 | System Architect | `StylePack` 同时是模式选择、风格合同、上下文策略，职责过重。 | 引入轻量 `StylePackExecutionPlan`，先集中策略，不做大拆。 |
| V6-F006 | P1 | Senior UI/UX Designer | 用户看不到 v0.6 差异，版本升级缺少可视化证据。 | Settings 版本说明、Overview readiness strip、Result Card 展开解释必须展示真实验证状态。 |
| V6-F007 | P1 | Product Risk | Expert 慢路径若自动替换已上屏文本，会破坏人性化体验。 | v0.6 先做可选 two-lane：Raw 先上屏，Expert 完成后进入 Result Card，由用户主动复制/替换。 |

## 3. 专家意见

### Performance Expert

当前证据不支持直接宣称 V0.6 已带来体感速度提升。它支持的结论是：Raw/default 路径具备快的基础，Expert 路径因为等待 LLM 天然慢。V0.6 应先保护默认快路径，再把专家包标记为显式智能路径；否则会继续出现“报告看起来进步，真实使用没感觉”的问题。

### AGI System Expert

当前问题不是专家包数量，而是专家包合同没有成为代码合同。V0.6 必须明确：专家包格式合同优先，App/项目上下文只提供事实和术语，不改变输出结构。历史上下文不能作为 user/assistant 示例进入专家包路径；否则模型会模仿普通润色输出，继续忽略专家格式。

### 反对意见 / 风险预警

不建议为了追求“惊艳”直接上自动后台替换或更大的 Agent 模式。若用户正在输入，自动替换会比慢更糟：它会破坏信任和可控性。更稳的做法是默认输入保持干净快速，专家生成作为用户主动选择的高级路径，并在 Result Card 里给出可复制、可替换、可解释的结果。

## 4. 修复优先级

| 优先级 | 必须先做 | 原因 |
|---|---|---|
| P0 | V6-F001、V6-F002、V6-F003 | 没有真实安装版、分 lane 速度和专家格式门禁，V0.6 无法被验证。 |
| P1 | V6-F004、V6-F005、V6-F006、V6-F007 | 决定上下文可靠性、架构可扩展性、UI 可感知性和人性化体验。 |

## 5. 对应方案

完整执行方案见：

- `docs/superpowers/plans/2026-05-18-stype-v06-verification-and-two-lane-optimization.md`

---

# Stype 2026-05-21 Mainline Sync Audit

**日期:** 2026-05-21  
**范围:** 当前 Stype 主线代码、`task_plan.md`、`findings.md`、`architecture.md`、`docs/superpowers/reports`、本机安装版、关键 gate、`test-mac-a` 局域网部署证据。  
**审查角色:** Senior Full-Stack Engineer、System Architect、Product/UX Reviewer、Release Engineer。  
**联合结论:** 主线已经从 v0.4 的“本地语音输入可用”推进到 v0.6+ 的“专家角色卡 v2 + 场景识别 + 输出长度滑杆 + 本机/远端真实部署”。代码能力已经明显领先旧文档，最大风险不是某个单点功能缺失，而是文档、计划和工作树没有及时收口，容易让下次接手者不知道哪些待办已经完成、哪些仍需要真人样本证明。

## 1. 当前已确认事实

- 本机 `/Applications/Stype.app` 与本地 bundle hash 一致：`ce9af6367b0129c76ce524e24a7735e3435668b03bbcfda521c7c1bbe111fb42`。
- 当前运行进程来自 `/Applications/Stype.app/Contents/MacOS/Stype`。
- `target-mac.example` 已部署同 hash 版本，并同步 ASR/LLM Keychain credentials 与 Stype 配置。
- 远端真实日志证明：麦克风 Granted、辅助功能 Granted、热键启动、ASR connected、ASR final_frame=true、Ark LLM stream done、最终 Inserted。
- 内置专家包当前为 6 个，且内置/自定义专家都走 `expertProfile` schema。
- 自动场景识别全局默认关闭；用户可选择关闭/建议/自动，单包可跟随或覆盖全局。
- 输出长度滑杆已进入 runtime prompt，并修复了“前台 App 语境压制手动专家包和滑杆”的优先级问题。

## 2. 本轮门禁结果

| Gate | 结果 | 备注 |
|---|---:|---|
| `npm run build` | 通过 | 主 chunk `467.61 kB`，低于 500 kB warning 线。 |
| `npm run check:installed-bundle -- --require-match` | 通过 | local / installed / running hash 一致。 |
| `npm run check:expert-style-pack-output` | 通过 | 12 cases / 12 expectations。 |
| `npm run check:scene-recognition-router` | 通过 | 10 cases passed。 |
| `npm run check:style-pack-session-snapshot` | 通过 | 128 sessions，73 条 stylePack snapshot，safe。 |
| `npm run check:i18n-visible-copy` | 通过 | 当前扫描 5 files，已覆盖 Style 页。 |
| `npm run check:privacy-logs` | 通过 | privacy source guard ok。 |
| `npm run check:latency-baseline` | 通过 | 但只是历史概览，不等于 release gate。 |
| `git diff --check` | 通过 | 当前 diff 无空白错误。 |
| `cargo test style_pack_migration --lib` | 通过 | 6 tests。 |
| `cargo test scene_recognition --lib` | 通过 | 13 tests。 |
| `cargo test expert_output_length_instruction_overrides_app_context_shortness --lib` | 通过 | 锁住专家包/滑杆优先级。 |
| `cargo test human_expression_output_length_can_expand_to_long_reply --lib` | 通过 | 锁住社交类长输出合同。 |

## 3. 新问题清单

| ID | 优先级 | 角色 | 问题 | 证据 | 建议 |
|---|---|---|---|---|---|
| M21-F001 | P0 | Release Engineer | 工作树非常脏，包含大量代码、图标、脚本、文档和新文件；当前不适合直接交给下一轮不加说明地继续改。 | `git status --short` 显示 90+ 修改/新增项。 | 先用 handoff 报告固定范围，再按功能拆分 diff/commit：品牌图标、专家系统、场景识别、History/ResultCard、部署脚本、文档。 |
| M21-F002 | P0 | Product/UX Reviewer | 延迟样本仍混合 Raw/Light/Expert，且历史样本缺 `firstInsertMs`，不能证明“默认速度已提升”。 | `check:latency-baseline`：`firstInsertMs` samples 66 / missing 62，All p50 2170ms。 | 下一阶段必须采集新的分 lane 真人样本；默认路径、基础润色、专家路径分别报告。 |
| M21-F003 | P1 | System Architect | `architecture.md` 原本停在 v0.4，未覆盖专家角色卡、场景识别、输出长度和远端部署边界。 | 本轮已补充第 9-11 节。 | 后续如果引入 `FormatValidator`，继续同步架构文档，不要只改代码。 |
| M21-F004 | P1 | Senior Full-Stack Engineer | 专家包格式已从 prompt + fixture gate 推进到轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`，并已进入 Result Card/History 可见层；确定性 format-only repair 已补齐缺标题路径，但还不是完整二次 LLM 自修复链路。 | 运行时已记录 validator 缺失标题日志；缺标题时会调用 `apply_style_pack_format_only_repair` 追加缺失标题并重跑校验；History mock 已显示“已自动补齐格式：Done When”。 | 下一步只需审查是否需要发布级强制阻断策略，不再重复实现基础执行计划、可视化或 format-only repair。 |
| M21-F005 | 已解决 | Product/UX Reviewer | Style 页角色卡文案已迁入 `i18n`，新建专家包默认模板和场景排除词也跟随当前语言生成。 | `Style.tsx` 不再含 `isEnglish` 分支或可见 CJK 硬编码；`check:i18n-visible-copy` 当前扫描 5 files。 | 保持 `Style.tsx` 纳入 i18n guard，后续新增 Style 可见文案必须先加资源 key。 |
| M21-F006 | P2 | Release Engineer | 局域网远端 Keychain 注入为了测试效率使用了更宽的本机 ACL 策略，不适合作为公开分发配置方式。 | `test-mac-a` SSH 非交互写入遇到 `User interaction is not allowed` 后改用可读访问策略。 | 内测可以保留记录；公开试用应走用户本机 UI 配置 provider 或正式签名后的 Keychain ACL。 |
| M21-F007 | P2 | Senior Full-Stack Engineer | Rust warnings 仍很多，targeted tests 虽通过但 warning 噪音会掩盖新回归。 | targeted cargo tests 输出 42 warnings。 | 单独开硬化阶段做 warning baseline，不和产品功能收口混在一起。 |

## 4. 反对意见 / 风险预警

不建议现在把项目标记为“v0.6 完成、可公开发布”。更准确的状态是：**Stype v0.6+ 智能输入候选版已经可本机/局域网真实测试，但公开发布前仍需要分 lane 真人样本、专家格式强类型门禁、工作树整理和签名/公证收口。**

## 5. 下次接手顺序

1. 先读 `docs/superpowers/reports/2026-05-21-stype-mainline-handoff.zh-CN.md`，不要直接从旧 v0.4/v0.5 报告开始。
2. 跑 `npm run check:installed-bundle -- --require-match`，确认测试的是当前安装版。
3. 用 9-12 条新真人样本重跑分 lane 延迟：Raw / Light / Expert 分开。
4. 审查专家格式发布级阻断策略，而不是继续加新专家包数量；format-only repair 已有确定性补标题实现。
5. Style 页 i18n 已收口；下一步聚焦真人 smoke、Rust warning baseline 与工作树分组提交。

---

# Stype 2026-06-06 Reusable Input Layer Progress Audit

**日期:** 2026-06-06
**最近同步:** 2026-06-07
**范围:** P2.1 听写后 Snippets 安全检测、P2.5 多页面推荐扩展、前端/后端目标门禁。
**联合结论:** 可复用输入层的工程闭环已经从“页面能力”推进到“听写后可控触发 + 多页面推荐”。实现仍保持默认安全：Snippets 听写后检测默认关闭，Translation 和 StyleMemory 推荐都只做建议/草稿，不自动保存、不进入听写热路径。

## 已完成

- P2.1：新增 `snippetsAfterDictationEnabled` 偏好，总开关默认关闭。
- P2.1：听写结束后只在非 Raw、非翻译路径检测 Snippet 触发词；关闭总开关时普通听写不经过 Snippets。
- P2.1：需要确认的片段发出 `snippet:confirmation` 事件，前端显示确认卡；安全短片段可直接插入。
- P2.5：`RecommendationKind` 预留 `expertPackSuggestion`，为后续专家包建议统一模型留出类型位。
- P2.5：Translation 页面接入同一推荐系统，目标语言为空时提示设置目标语言；采用动作只滚动到目标语言控件，不自动保存。
- P2.5：StyleMemory 页面接入同一推荐系统，采用建议只生成可编辑草稿，用户保存前不写入 runtime。
- P2.5：推荐候选已补齐 `safetySummary`，History / Translation / StyleMemory 推荐 UI 会说明是否调用模型、是否自动执行、是否写入长期规则。
- 文档收口：深度推荐与安全回滚 SPEC、对应 `/goal` 文档和专家评审报告已同步到真实仓库，避免只留在备份目录。
- 文档边界二次加固：SPEC 与 `/goal` 已拆分“文档整理模式 / 工程实现模式”。当用户只要求整理优化调整文档时，只验收文档结构、追踪矩阵、回滚手册和评审记录；运行时代码、安装版和真人 smoke 仍按工程实现模式单独验收。
- 文档合同对齐：SPEC 与 `/goal` 已使用当前工程里的 `RecommendationCandidate` 字段：`reasonSummary/sourceEvidence/suggestedAction/safetySummary`，并把 `historyReinsert` 纳入六类推荐合同，避免后续执行偏离已落地代码。
- SPEC v1.1 复核：2026-06-07 已补充执行目标树、推荐决策流程、回滚门禁和内部评审模拟；`/goal` 新增 `Checkpoint -1` 判断任务模式，文档整理模式不要求浏览器 smoke、安装版 hash 或真人 smoke，工程实现模式才进入这些验收。
- 验收收口：新增真人 smoke runbook `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md`，把剩余手测拆成可记录的 Case A-I，并写明 P0/P1/P2 失败分级和 app 回滚步骤。
- 验收门禁：新增真人 smoke results 模板和 `npm run check:human-smoke-results`；当前结构检查通过但 `-- --require-pass` 按预期失败，因为 Case A-I 仍为 `PENDING`，真人 Evidence 尚未填写。
- 验收门禁自测：新增 `npm run check:human-smoke-results-contracts`，用正/负向夹具证明 Evidence 必填、Case D ENV 安全说明等规则会被实际执行。
- 验收辅助：新增 `npm run prepare:human-smoke-results`，只在 readiness 通过后预填前置检查表；目标 App、麦克风权限和辅助功能权限必须显式传入，Case 状态和 Evidence 仍需真人填写。
- 验收辅助自测：新增 `npm run check:prepare-human-smoke-results`，证明预填脚本不会把 Case A-I 或顶部状态改成通过，也会拒绝缺少目标 App 的调用。
- 真人记录辅助：新增 `npm run record:human-smoke-case` 和 `npm run check:record-human-smoke-case`，逐 Case 写入 Status/Evidence/Notes；空 Evidence、FAIL 缺 Failure Level、Case D ENV 缺 History 安全说明会失败，顶部状态不会被自动改成 PASS。
- 真人收口辅助：新增 `npm run finalize:human-smoke-results` 和 `npm run check:finalize-human-smoke-results`，只有完整 results 候选通过 `--require-pass` 后才会把顶部状态改成 PASS；不完整 results 会保持 PENDING。
- 静态合同门禁：新增 `npm run check:phase23-static-contracts`，锁定推荐类型、`safetySummary`、Snippets/Translation/StyleMemory 接线、人类 smoke 文档 Case A-I、Evidence 必填规则，以及推荐构建不调用热路径/副作用 API。
- 推荐行为门禁：新增 `npm run check:recommendations`，验证推荐候选生成、排序、dismiss/ignore、过期过滤、隐私原文不外露，以及已有片段/目标语言时不重复推荐。
- 工作树治理：新增 `docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md`，将当前 dirty worktree 按后端、前端、i18n、验证脚本、文档、安装备份和 SOPC 资料分组，方便后续 review/commit。
- Review/commit 收口：新增 `docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md`，把真人 smoke 通过后的提交顺序拆成后端、前端、i18n、验证脚本、文档五组，并明确本地备份/圆桌资料不混入产品代码提交。
- Review/commit 复核：2026-06-06 17:12 CST 已在新增 runbook 后复跑 `git diff --check`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate`，均通过；`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，防止 Case A-I 真人 Evidence 未填时误标完成。
- 静态合同加固：`npm run check:phase23-static-contracts` 已把深度推荐 SPEC/GOAL/评审、worktree inventory、review/commit runbook 纳入必需文件和关键文本检查，减少后续拆分提交时漏掉验收/回滚文档的风险。
- 静态合同加固复核：2026-06-06 17:15 CST 已复跑 `git diff --check`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate` 均通过；`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，失败点只剩真人 results 未完成。
- Readiness 证据洁净度：`check:human-smoke-readiness` 已过滤 `pgrep -fl Stype` 自身，避免并行 gate 输出把自检命令列入 `runningProcesses`；复跑 readiness 后只显示真实 `/Applications/Stype.app/Contents/MacOS/Stype` 进程。
- 导入导出兼容门禁：新增 `npm run check:style-pack-archive-compat`，把旧 v1 manifest、新 v2 scene rule、导出 manifest、导入场景规则重映射、legacy expert 默认角色卡补齐纳入真实 Rust focused tests；脚本会拒绝 `0 tests` 假绿。
- 导入导出兼容复核：2026-06-06 17:25 CST 已复跑 `npm run check:style-pack-archive-compat` 和 `npm run check:phase23-gate`，5 个 focused Rust 测试均实际匹配 `running 1 test` 并通过；默认 Phase 23 gate 输出 `phase23Gate=true`。
- 真人门禁负向复核：2026-06-06 17:26 CST 已复跑 `npm run check:phase23-gate -- --require-human-pass`，按预期返回失败；当时失败点为 preflight 与 Case A-I Evidence 未填写，防止未真人验证时误标完成。
- 真人结果语义加固：`record:human-smoke-case` 与 `check:human-smoke-results` 已收紧 Failure Level 规则，只有 `FAIL` 可写 `P0/P1/P2/NON_BLOCKING`；`PASS/ENV/PENDING` 必须为 `-`。新增 `PASS status with P2 failure level` 和 `PASS with failure level` 负向合同测试。
- 真人 preflight 更新：2026-06-06 17:46 CST 已读取当前机器 TCC 证据，`com.openless.app` 的 Microphone / Accessibility 记录均为 `auth_value=2`；随后运行 `npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted` 写入 results。该动作只证明前置环境，不证明 Case A-I 真人输入通过。
- 真人执行提示：2026-06-06 17:50 CST 已补强 `check:human-smoke-results`，在 results 未完成时输出 `nextPendingCase`、`nextPendingName`、`nextRecordExample`，让真人测试可以逐项推进；该输出已用合同测试锁定，不会自动把任何 Case 标为通过。
- 真人 Evidence 模板：2026-06-06 17:55 CST 已将 `nextRecordExample` 改为逐 Case 中文可观察证据模板；2026-06-07 已进一步补充 `nextExpectedObservation`，把 runbook/checkpoint/results 的下一项流程统一为“记录命令 + 观察重点”；合同测试覆盖 Case A 与 Case B，减少真人记录时写成泛化描述的风险。
- 真人 preflight 复核：2026-06-07 00:40 CST 已刷新当天 results 前置检查，`preflightDate=2026-06-07`；`npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate` 与 `git diff --check` 均通过。强制真人门禁仍按预期失败，当前 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`，不得把 Phase 23 标记为真人 smoke 通过。
- Full gate 复核：2026-06-07 00:44 CST 已复跑 `npm run check:phase23-gate -- --full`，输出 `phase23GateFull=true`、`phase23Gate=true`，并保留 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`preflightDate=2026-06-07`、Rust tests `375 passed / 0 failed`、主 chunk `320.00 kB`。`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，仅因 Case A-I 未填写真人 Evidence。
- 工作树卫生门禁：2026-06-07 00:48 CST 已新增 `npm run check:worktree-hygiene` 并接入 `npm run check:phase23-gate`。该脚本覆盖 `git diff --check`，并额外扫描未跟踪源码/文档/脚本交付物；当前输出 `worktreeHygieneScanned=28`、`worktreeHygiene=true`。它已发现并推动修复 review/commit runbook 中的尾随空格，降低未跟踪文档绕过 whitespace gate 的风险。
- 专家执行层复核：2026-06-07 01:19 CST 已接入轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`。专家 runtime prompt 会包含 `# 专家执行计划`；历史上下文通过 `ProjectContextCapsule` 注入并明确“不是输出格式示例”；最终输出会运行缺失标题诊断日志，但不改变用户文本、不触发二次 LLM。
- 专家格式可视化复核：2026-06-07 01:29 CST 已将 `stylePackFormatValidation` 写入 `DictationSession` 与 `DictationResultCardPayload`，并在 Result Card / History 显示专家格式是否通过；2026-06-07 01:51 CST 后 mock 展示已更新为“专家格式 / 已自动补齐格式：Done When”。
- Full gate 最新复核：2026-06-07 01:38 CST 已复跑 `npm run check:phase23-gate -- --full`，输出 `phase23GateFull=true`、`phase23Gate=true`，并保留 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`、`worktreeHygieneScanned=28`、Rust tests `375 passed / 0 failed`、主 chunk `321.15 kB`。`npm run check:human-smoke-results -- --require-pass` 与 `npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，失败原因仅为 Case A-I 未填写真人 Evidence。
- 最终门禁复核：2026-06-07 01:22 CST 已复跑 `npm run check:worktree-hygiene`、`npm run check:phase23-static-contracts`、`npm run check:phase23-gate`、`npm run check:phase23-gate -- --full`，均通过；`npm run check:human-smoke-results -- --require-pass` 按预期失败，失败原因仅为 Case A-I 仍是 `PENDING` 且真人 Evidence 尚未填写。
- 专家格式修复收口：2026-06-07 01:51 CST 已复核确定性 `apply_style_pack_format_only_repair` 链路。缺失标题时后端会追加对应标题占位、重跑格式校验，并把 `repairApplied/repairedHeadings` 写入 Result Card / History；`cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml style_pack_format -- --nocapture` 通过，`npm run check:phase23-static-contracts` 已锁定修复函数、dictation 调用点和前端 repaired 文案。
- 专家格式浏览器复核：2026-06-07 01:57 CST 已启动本地 dev server 并用 Browser smoke 打开 History；详情区可见“专家格式 / 已自动补齐格式：Done When。”，截图保存到 `/tmp/stype-history-format-repair.png`。随后 `npm run check:phase23-gate -- --full` 通过；强制真人门禁仍按预期失败，仅因 Case A-I 真人 Evidence 未填。
- 自动门禁最新复核：2026-06-07 02:23 CST 已复跑 `npm run check:installed-bundle -- --require-match`、`npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`npm run check:phase23-gate` 与 `git diff --check`，均通过；local/installed/running hash 均为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`，主 chunk `338.12 kB` 且无 500 kB warning。`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，当前 `pendingCases=ABCDEFGHI`、`nextPendingCase=A`。
- Full gate 最新复核：2026-06-07 02:28 CST 已复跑 `npm run check:phase23-gate -- --full`，输出 `phase23GateFull=true`、`phase23Gate=true`，并保留 `phase23StaticContracts=true`、`stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`、Rust tests `375 passed / 0 failed`、主 chunk `338.12 kB`。强制真人门禁仍因 Case A-I 未填写 Evidence 而失败。
- 目标恢复后复核：2026-06-07 17:59 CST 已复跑 `npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`npm run check:phase23-gate` 与 `git diff --check`，均通过；local/installed/running hash 仍为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`。`npm run check:human-smoke-results -- --require-pass` 和 `npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，失败原因没有新增工程回归，仍是 Case A-I 全部 `PENDING`，`nextPendingCase=A`。
- 真人下一项观察提示：2026-06-07 已给 `check:human-smoke-results` 增加只读 `nextExpectedObservation` 输出，提示下一条 Case 必须观察的目标 App / History / UI 状态；合同测试覆盖 Case A/B，静态合同覆盖脚本和 runbook/checkpoint 文档，不会自动填写 Evidence。
- 完成度审计：新增 `docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md`，逐项列明 Phase 23 已完成证据、未完成真人 smoke 和最终关闭条件。
- 快速检查点：新增 `docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md`，把一键 gate、真人测试入口、结果文件和最小关闭清单放在一页。
- 2026-06-06 17:30 CST 续跑 `npm run check:phase23-gate -- --full` 通过；证据包含 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、Rust tests `375 passed / 0 failed`、`phase23Gate=true`。工程侧全量门禁当前可证明，逐 Case 记录与安全 finalize 合同测试已纳入，真人 smoke 仍未完成。

## 验证

| Gate | 结果 | 备注 |
|---|---:|---|
| `npm run check:i18n-visible-copy` | 通过 | `i18n visible-copy guard ok: 5 files` |
| `npm run build` | 通过 | 主 chunk `338.12 kB`，已无 Vite 500 kB warning |
| `npm run check:phase23-static-contracts` | 通过 | 推荐候选合同、页面接线、smoke 文档结构与热路径边界均通过 |
| `npm run check:recommendations` | 通过 | 推荐生成、过滤、排序、隐私边界和重复推荐抑制均通过 |
| `cargo fmt --manifest-path openless-all/app/src-tauri/Cargo.toml` | 通过 | 已格式化 |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml snippets_after_dictation -- --nocapture` | 通过 | 1 test passed |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml style_memory -- --nocapture` | 通过 | 3 tests passed |
| `cargo fmt --manifest-path openless-all/app/src-tauri/Cargo.toml -- --check` | 通过 | Rust 格式检查通过 |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml expert_execution_plan -- --nocapture` | 通过 | 1 test passed |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml project_context_capsule -- --nocapture` | 通过 | 1 test passed |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml style_pack_format_validator -- --nocapture` | 通过 | 1 test passed |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml expert_context_notes_are_background_not_format_examples -- --nocapture` | 通过 | 1 test passed |
| `cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml` | 通过 | 375 passed；0 failed；仍有既有 warning 噪音 |
| `npm run check:worktree-hygiene` | 通过 | 覆盖 `git diff --check`，并扫描 28 个未跟踪源码/文档/脚本交付物；排除本机备份和 SOPC 过程资料。 |
| Browser smoke | 通过 | Translation 推荐、StyleMemory 推荐采用生成草稿、Snippets 总开关开关反馈均可见 |
| `npm run check:installed-bundle -- --require-match` | 通过 | installed/local/running hash 均为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee` |
| `npm run check:human-smoke-readiness` | 通过 | runbook Case A-I 齐全；local/installed/running hash 一致；运行进程来自 `/Applications/Stype.app`；回滚 zip 有效 |
| `npm run check:human-smoke-results` | 通过 | 结构检查通过，当前 `humanSmokeResultsComplete=false` |
| `npm run check:human-smoke-results-contracts` | 通过 | 正向完整 Evidence 夹具通过；空 Evidence 假 PASS、Case D ENV 缺 History 安全说明、下一项中文 Evidence 模板与观察重点输出均被验证 |
| `npm run check:prepare-human-smoke-results` | 通过 | 临时 results 预填后 Case A-I 和顶部状态仍为 PENDING；缺少目标 App 会失败 |
| `npm run check:record-human-smoke-case` | 通过 | 临时 results 记录后顶部状态仍为 PENDING；空 Evidence、FAIL 缺 Failure Level、PASS 携带 Failure Level、Case D ENV 缺 History 安全说明均被拦截 |
| `npm run check:finalize-human-smoke-results` | 通过 | 完整 results 可改顶层 PASS；不完整 results 保持 PENDING |
| `npm run check:human-smoke-results -- --require-pass` | 未通过 | 按预期失败；preflight 已填，但 Case A-I 仍为 `PENDING`，不能把真人 smoke 标记完成 |
| `npm run check:phase23-gate` | 通过 | 汇总 build、i18n、readiness、results 合同测试、预填脚本合同测试、results 结构和 `worktreeHygiene=true`；当前表示工程侧可测 |
| `npm run check:phase23-gate -- --full` | 通过 | 在默认 Phase 23 gate 基础上增加 Rust fmt/test；当前工程侧全量门禁通过 |
| `npm run check:phase23-gate -- --require-human-pass` | 未通过 | 按预期失败；真人 results 未完成 |

2026-06-07 补充验证：results preflight 已刷新为 `preflightDate=2026-06-07`；02:28 CST 复跑 `npm run check:phase23-gate -- --full` 已通过并输出 `phase23GateFull=true`、`phase23Gate=true`、主 chunk `338.12 kB`；强制真人门禁仍因 Case A-I 未填写 Evidence 而失败。

## 风险与待办

- 浏览器 smoke 已完成；本机安装版已覆盖并启动，最新备份路径为 `stype-app-backups/Stype.app-20260607-021510`，但仍需用户做真实语音输入 smoke。
- 尚未完成真人 smoke：需要按 runbook 在 TextEdit 中验证普通听写基线、粘贴上次结果、History 重新插入、重写并插入、独立翻译听写、Snippets 手动插入、听写后 Snippets 检测关闭/确认路径和风格记忆边界；填完 Case 状态、Evidence/Notes 后再跑 `npm run check:phase23-gate -- --require-human-pass`。
- 主 chunk warning 已通过 `vite.config.ts` manualChunks 收口，当前主 chunk `338.12 kB`；后续继续新增 UI 时仍应关注 chunk 体积。
- 当前工作树仍跨模块较多；真人 smoke 通过后建议按工作树库存分组 review，不要直接把安装备份和 SOPC 圆桌资料混入产品代码提交。
- Rust warning 仍多，本轮未清理；建议继续按单独硬化阶段处理，不夹在功能收口里。

---

# 2026-06-24 Stype 1.3.2-1 阶段发布审计

**结论:** 当前版本可以作为 Stype Smart Input Layer 的阶段性 Developer ID 签名发布候选。它已经具备本机正式测试所需的签名包、专家包 v2、8 个内置专家、场景识别默认关闭、输出长度滑杆、Snippets、表达习惯和 History 增强主线。它还不能被描述为“已 Apple 公证的公开发布包”，因为当前机器没有可用 `notarytool` keychain profile。

## 已解决/已确认

| ID | 级别 | 角色 | 结论 | 证据 | 后续 |
|---|---:|---|---|---|---|
| R24-F001 | 已解决 | Release Engineer | 当前版本号同步。 | `package.json`、`tauri.conf.json`、`Cargo.toml` 均为 `1.3.2-1`。 | 后续正式 tag 前再同步 `Cargo.lock` 与 release manifest。 |
| R24-F002 | 已解决 | Release Engineer | Developer ID 证书可用。 | `Developer ID Application: feng yang (42M7GZT4B7)`。 | 用该身份重新签当前构建，不复用旧签名。 |
| R24-F003 | 已解决 | System Architect | 专家包数量与架构文档已同步到 8 个。 | `architecture.md` 第 9 节；`builtin-expert-style-packs.json`。 | 后续新增专家包必须同步场景规则和门禁。 |
| R24-F004 | 已解决 | QA Engineer | 新增专家和场景路由已被自动门禁覆盖。 | `check:expert-style-pack-output` 14/14；`check:scene-recognition-router` 21/21；Rust `expert` 19 passed；Rust `scene` 25 passed。 | 真人语料继续扩样。 |

## 风险预警

| ID | 级别 | 角色 | 风险 | 证据 | 建议 |
|---|---:|---|---|---|---|
| R24-F005 | P0 | Release Engineer | 没有 Apple notarization profile，不能声称已公证。 | `notarytool history --keychain-profile ...` 返回 `No Keychain password item found`。 | 补 `notarytool store-credentials` 后提交 DMG，完成 `stapler staple`。 |
| R24-F006 | P1 | QA Engineer | 仍缺完整真人 smoke 扩样。 | 自动门禁通过，但 `human-smoke-results --require-pass` 历史上仍需真人 Evidence。 | 发布给更大范围用户前，按 Case A-I 跑 TextEdit/真实 App 验证。 |
| R24-F007 | P2 | Maintainer | 当前工作树很大，不适合直接一把混合提交。 | `git status --short --untracked-files=all` 约 92 项。 | 用桌面发布物和 source snapshot 固定阶段版本，后续按模块拆提交。 |

---

# 2026-07-04 Stype 1.3.2-1 最新公证版与局域网配置复核

**结论:** 当前 latest 已从 2026-06-24 的“Developer ID 阶段发布候选”推进为 2026-06-26 的 macOS Apple Silicon 正式公证包，并在 2026-07-04 登记到 `~/Desktop/app/stype最新版`。本机、`test-mac-e`、`test-mac-b` 已统一到同一 App hash 与同一套 ASR/LLM 目标模型配置；仍缺真人语音输入 smoke，不应把本轮网络 smoke 等同于内容正确性验收。

## 已解决/已确认

| ID | 级别 | 角色 | 结论 | 证据 | 后续 |
|---|---:|---|---|---|---|
| R25-F001 | 已解决 | Release Engineer | 当前 latest source 已固定。 | `~/Desktop/发布app/stype`；`~/Desktop/app/stype最新版/LATEST.zh-CN.md`。 | 后续新版必须更新 latest 指针和 SHA。 |
| R25-F002 | 已解决 | Release Engineer | `1.3.2-1` Apple Silicon 包已完成 Apple notarization/stapling。 | `NOTARIZATION_REPORT.zh-CN.md`；`stapler validate` 通过；`spctl` source 为 `Notarized Developer ID`。 | 其他架构若补包必须单独公证。 |
| R25-F003 | 已解决 | QA Engineer | 本机、`test-mac-e`、`test-mac-b` 安装版与 latest App 二进制一致。 | 三台 App 二进制 SHA256 均为 `cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73`。 | 真人 smoke 前继续保持该 hash gate。 |
| R25-F004 | 已解决 | System Integrator | 三台 provider 配置已统一到目标模型。 | ASR `Seed-ASR2.0`；LLM `Doubao-Seed-2.0-mini`，实际可调用 Ark 模型 ID `doubao-seed-2-0-mini-260428`。 | 不在文档里记录密钥原文。 |
| R25-F005 | 已解决 | QA Engineer | 三台 provider 网络 smoke 通过。 | LLM 200；ASR WebSocket 101 Switching Protocols。 | 继续补真实热键语音输入 smoke。 |

## 风险预警

| ID | 级别 | 角色 | 风险 | 证据 | 建议 |
|---|---:|---|---|---|---|
| R25-F006 | P1 | QA Engineer | 网络连通不等于真人输入内容正确。 | 本轮没有在三台机器上逐台按热键说一句并核对最终插入文本。 | 在本机、`test-mac-e`、`test-mac-b` 各跑一次真人 smoke，核对插入文本和日志模型 ID。 |
| R25-F007 | P2 | Release Engineer | latest 目前只覆盖 Apple Silicon / `aarch64`。 | latest 目录没有 Intel x86_64 或 Universal 产物。 | 若要支持 Intel Mac，单独构建、签名、公证、staple、登记 SHA。 |
