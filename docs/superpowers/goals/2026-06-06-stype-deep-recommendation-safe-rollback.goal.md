<goal>
基于 `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md`，按任务模式工程级推进 Stype 深度推荐与安全回滚能力。若用户限定为文档整理，只收口 SPEC、`/goal`、评审、`task_plan.md` 和 `findings.md`；若用户明确进入工程实现，则在不影响默认听写速度、不改变原始业务逻辑、不破坏用户自定义风格包/片段/历史数据的前提下，完成统一推荐合同、推荐 UI 落点、安全关闭/降级/回滚、导入导出兼容和上线前验证。
</goal>

<context>
工作目录优先使用真实 Stype 源码仓库；若当前目录只是备份目录，先定位源码：

```bash
pwd
rg --files | sed -n '1,160p'
find "~/Documents" -maxdepth 4 -type d -name openless -print
```

如果当前目录只有 `docs/`、`git-backups/`、`app-backups/`、`stype-app-backups/`，且没有 `openless-all/app/package.json` 或 `openless-all/app/src-tauri/Cargo.toml`，本次只能做 SPEC/GOAL 文档收口，不能声称运行时代码已实现。

已知真实源码仓库候选：

```text
~/Documents/New project/openless
```

本目标支持两个执行姿态：
- 文档整理模式：当用户明确限定“只整理优化调整文档 / SPEC / 目标文档”时，只允许更新 SPEC、goal、评审、`task_plan.md`、`findings.md`，并运行文档级验证。
- 工程实现模式：当用户明确要求进入代码实现，并且已定位真实源码仓库、完成备份后，才允许修改运行时代码、构建、覆盖安装和安排真人 smoke。

两个姿态的共同边界：不得改变原始业务逻辑；不得把文档级通过说成运行时代码通过；不得把工程侧自动门禁通过说成真人 smoke 已通过。

先读：
- `AGENTS.md`
- `architecture.md`
- `task_plan.md`
- `findings.md`
- `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md`
- `docs/superpowers/plans/2026-05-18-stype-agi-input-layer-v05.md`
- `docs/superpowers/goals/2026-05-18-stype-agi-input-layer-v05.goal.md`

核心模块：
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
</context>

<constraints>
- 默认使用简体中文写计划、总结、报告和风险说明；代码标识、命令、日志原文保留英文。
- 不改变原始业务逻辑：默认听写热路径必须极速，推荐不能阻塞 ASR、LLM polish 或插入。
- 推荐构建只能发生在结果后、页面打开后或空闲时；普通听写前不得调用 LLM 做推荐判断。
- 不读取完整历史正文做隐式画像；表达习惯和推荐理由只使用安全摘要、计数、App、风格包类别和用户确认数据。
- `rawTranscript` 必须保留 ASR 原文，不被推荐、纠错或风格包覆盖。
- `StylePack.id` 是风格包主轴；用户自定义/导入专家包必须兼容推荐、场景识别和导入导出。
- 新字段必须 optional 或有安全默认值；旧 JSON / 旧 ZIP 导入不能丢字段。
- 所有推荐必须可 dismiss；推荐类型必须可 ignore；场景识别必须支持关闭/建议/自动。
- 不打印、不保存 API key、Keychain 值、完整 prompt、完整 LLM response 或用户隐私正文。
- 保护 dirty working tree，不回滚、不覆盖用户或既有改动；不得使用 `git reset --hard`、`git checkout -- .`、`git clean`。
- 不提交，除非用户明确要求 commit。
- 不把文档整理任务误判为代码实现任务；只有定位到真实 Stype 源码并完成备份后，才能进入运行时代码修改。
- 文档整理模式不得要求浏览器 smoke、安装版 hash 或真人 smoke 作为完成条件；这些属于工程实现模式。
- 工程实现模式不得跳过 SPEC 的执行目标树、推荐决策流程和回滚门禁。
</constraints>

<done_when>
SPEC 与文档完成：
- `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md` 存在。
- `docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md` 存在。
- SPEC 包含文档边界、需求追踪矩阵、推荐字段合同、证据分层、回滚操作手册和验证计划。
- SPEC 包含执行目标树、推荐决策流程、回滚门禁和内部评审模拟。
- `/goal` 文档明确：在备份目录只能收口文档，进入真实源码仓库后才允许代码实现。
- `/goal` 文档明确：文档整理模式只验收文档结构、追踪矩阵、回滚手册和评审记录；工程实现模式另行验收代码、构建、安装和真人 smoke。
- `task_plan.md` 标记本轮实现阶段和剩余风险。
- `findings.md` 记录上线前审查结果、反对意见和回滚注意事项。

备份与回滚完成：
- 执行前生成 Git bundle、tracked patch、untracked archive、SHA256 校验。
- 若覆盖安装，本机 `/Applications/Stype.app` 已先备份。
- 文档中列出关闭推荐、关闭场景识别、恢复旧 app、恢复 JSON 数据的步骤。

推荐合同完成：
- TypeScript 中存在统一 `RecommendationCandidate` 或等价类型，包含 `id/kind/title/reasonSummary/sourceEvidence/confidence/suggestedAction/safetySummary`。
- 推荐类型至少覆盖 `reuseLastResult/createSnippet/translationTarget/styleMemory/historyReinsert/expertPackSuggestion`。
- 推荐偏好支持 dismiss 单条和 ignore 类型。
- 关闭总开关或忽略类型后，相关推荐不再显示。

推荐落点完成：
- History 能展示安全推荐，并支持接受、编辑、忽略。
- Snippets 能从推荐生成草稿，保存必须用户确认。
- Translation 页面或设置区能展示翻译相关建议，不自动翻译。
- StyleMemory 页面能基于安全证据生成可编辑草稿，不保存原文。
- 专家包建议只在用户开启场景识别建议/自动后出现。

安全回滚完成：
- 新增偏好默认不破坏普通听写。
- 新 schema 兼容旧 `preferences/history/style-packs/snippets` 数据。
- 新 v2 导出后再导入不丢推荐/专家/触发规则字段。
- 旧 v1 ZIP 导入可用，自动补默认字段。

验证完成：
- `npm run check:i18n-visible-copy` 通过。
- `npm run build` 通过。
- `git diff --check` 通过。
- 推荐、片段、表达习惯、场景识别相关 focused tests 通过；若命令不存在，报告记录替代验证。
- 浏览器 smoke 证明 History/Snippets/Translation/StyleMemory 推荐入口可见、可关闭、不拥挤。
</done_when>

<workflow>
0. Checkpoint -1：判断任务模式。
   - 如果用户要求“只整理优化调整文档 / SPEC / 目标文档”，进入文档整理模式。
   - 如果用户要求“工程级落地实现 / 修改代码 / 覆盖安装 / 真实测试”，进入工程实现模式。
   - 如果上下文不清楚，先在报告中写明假设；不能同时按两个模式验收。

1. Checkpoint 0：只读盘点。
   - 运行 `git status --short --branch`。
   - 用 `rg --files` 确认真实源码和文档位置。
   - 读取 SPEC、architecture、task_plan、findings、v0.5 plan/goal。
   - 记录当前 dirty files，不清理无关改动。
   - 如果没有找到真实源码，只允许更新 SPEC/GOAL/评审报告，并把“无法执行运行时代码验证”写入报告。

2. Phase 0A：文档整理模式。
   - 更新 SPEC 的目标、非目标、需求追踪、执行目标树、推荐决策流程、回滚门禁和验证计划。
   - 更新 `/goal` 的 context、constraints、done_when、workflow、verification_loop 和 output_contract。
   - 更新评审报告、`task_plan.md`、`findings.md`。
   - 运行文档级验证和 `git diff --check`。
   - 不修改运行时代码，不覆盖安装，不声明真人 smoke 通过。

3. Phase 0B：备份与回滚准备。
   - 生成 Git bundle、tracked patch、untracked archive、SHA256 校验。
   - 如要覆盖安装，备份 `/Applications/Stype.app`。
   - 把恢复命令写入报告。

4. Phase 1：实现推荐合同。
   - 审查现有 `src/lib/recommendations.ts`；没有则新增小型纯函数模块。
   - 定义推荐候选、推荐偏好、dismiss/ignore 逻辑。
   - 写单元测试：关闭开关后无推荐；ignore 类型后同类推荐消失；不读取隐私正文。

5. Phase 2：实现推荐落点。
   - History 顶部增加推荐条或复用现有推荐条。
   - Snippets 支持从推荐生成草稿，保存仍需确认。
   - Translation 页面增加翻译建议入口。
   - StyleMemory 页面增加安全证据推荐入口。
   - 专家包建议接入场景识别三态，不默认自动。

6. Phase 3：实现安全回滚。
   - 新增或检查偏好开关默认值。
   - 确认 persistence 新字段 optional。
   - 验证旧 JSON、旧 ZIP、新 ZIP 导入导出兼容。
   - 写回滚说明到报告。

7. Phase 4：验证与审查。
   - 运行 focused tests，再运行 build/i18n/diff check。
   - 使用浏览器 smoke 查看关键页面。
   - 更新 `task_plan.md` 和 `findings.md`。
   - 若某项测试因本机依赖阻塞，记录准确命令、错误、影响范围和后续处理。
</workflow>

<verification_loop>
文档级验证：

```bash
rg -n "T[B]D|TO[D]O|to[d]o|待[定]|占[位]|implement[ ]later|fill[ ]in|Similar[ ]to|适[当]|后续再[说]" docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md
git diff --check -- docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
rg -n "执行目标树|推荐决策流程|回滚门禁|内部评审模拟|文档整理模式|工程实现模式" docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
```

若当前目录是备份目录，上述文档级验证是本目录的最高可执行验证；运行时代码验证必须切到真实源码仓库。

从 `openless-all/app` 运行：

```bash
npm run check:i18n-visible-copy
npm run build
git diff --check
cargo fmt --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml recommendation -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml snippet -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml style_memory -- --nocapture
```

浏览器 smoke：

```text
1. 打开 http://127.0.0.1:1420/
2. 进入 History，确认推荐条可见且可忽略。
3. 进入 Snippets，确认推荐草稿入口不自动保存。
4. 进入 Translation，确认翻译建议不自动执行。
5. 进入 StyleMemory，确认草稿只来自安全证据，不展示原文。
6. 关闭推荐或场景识别后刷新，确认推荐消失。
```

回滚 smoke：

```text
1. 关闭推荐总开关后普通听写仍可用。
2. 场景识别从自动改为建议后，不再强制专家包。
3. 场景识别关闭后，不再显示专家包建议。
4. 导入旧 ZIP 后专家包/片段仍可用。
5. 恢复旧 app 后能启动；若不能验证，报告说明阻塞。
```
</verification_loop>

<execution_rules>
- Check git status before edits.
- Preserve unrelated user changes.
- Prefer `rg` over `grep` when available.
- Use `apply_patch` for manual edits.
- Read context files before implementation.
- Batch independent file reads in parallel when possible.
- Run focused tests before broad tests.
- Do not paper over failures.
- Do not widen scope.
- Keep user updates short and in Chinese.
- Do not print credentials.
- Do not commit unless explicitly asked.
</execution_rules>

<output_contract>
最终回复必须使用简体中文，并包含：
- 完成到哪个 Phase。
- 改了哪些文件。
- 自动验证命令和结果。
- 浏览器 smoke 是否完成；未完成则说明阻塞。
- 回滚方式是否已验证。
- 未解决风险和下一步建议。
- 如果本次只在文档/备份目录执行，必须明确说明“运行时代码未在此目录实现或验证”。

必须存在的交付物：
- `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md`
- `docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md`
- `task_plan.md`
- `findings.md`
</output_contract>
