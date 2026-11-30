# Stype Phase 23 工作树分组库存

**日期:** 2026-06-06
**分支:** `codex/stype-personal-accuracy-foundation`
**范围:** Phase 23 可复用输入层、深度推荐、安全回滚、真人 smoke gate、安装备份和圆桌资料。
**目的:** 当前工作树跨模块较多，本文件用于下次 review、拆分提交或继续修复时快速判断每组变更的职责和验证方式。
**最新复核:** 2026-06-07 00:48 CST 复跑 `npm run check:phase23-gate` 通过，证据包含 `stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`、Rust tests `375 passed / 0 failed`、`phase23Gate=true`。`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，因为 Case A-I 真人 Evidence 尚未填写。

## 1. 当前状态摘要

`git diff --stat` 当前 tracked 变更约 `23 files changed, 2896 insertions(+), 46 deletions(-)`。

新增未跟踪文件分为五类：

- Phase 23 新源码：`recommendations.ts`、`recommendations.test.ts`、`Snippets.tsx`、`StyleMemory.tsx`。
- 真人 smoke 与 Phase 23 gate：`check-human-smoke-readiness.mjs`、`check-human-smoke-results.mjs`、`check-human-smoke-results-contracts.mjs`、`prepare-human-smoke-results.mjs`、`check-prepare-human-smoke-results.mjs`、`record-human-smoke-case.mjs`、`check-record-human-smoke-case.mjs`、`finalize-human-smoke-results.mjs`、`check-finalize-human-smoke-results.mjs`、`check-phase23-gate.mjs`、`check-phase23-static-contracts.mjs`、`check-worktree-hygiene.mjs`、`check-recommendations.mjs`、`check-style-pack-archive-compat.mjs`。
- SPEC/GOAL/报告：可复用输入层 SPEC、深度推荐与安全回滚 SPEC/GOAL/评审报告、真人 smoke runbook/results、completion audit、checkpoint、本库存。
- Review/commit 拆分：`docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md` 已把后端、前端、i18n、验证脚本和文档拆成建议提交顺序，并明确本地证据目录不要混入产品提交。
- 安装备份证据：`stype-app-backups/Stype.app-20260606-*` 与 `stype-app-backups/Stype.app-20260607-*`，当前安装回滚锚点优先使用 `stype-app-backups/Stype.app-20260607-021510/Stype.app-before.zip`。
- SOPC 圆桌资料：`work/sopc-roundtable/runs/20260605T232114-roundtable/*`。

## 2. 建议拆分顺序

| 顺序 | 分组 | 文件 | 说明 | 建议验证 |
|---|---|---|---|---|
| 1 | 后端数据与命令 | `src-tauri/src/types.rs`、`persistence.rs`、`commands.rs`、`lib.rs` | Snippets、StyleMemory、偏好字段、IPC 命令注册。 | Rust focused tests；`cargo fmt` |
| 2 | 听写协调链路 | `src-tauri/src/coordinator.rs`、`coordinator/dictation.rs` | 粘贴上次结果、翻译听写、听写后 Snippets 检测、风格记忆注入边界。 | Snippets/StyleMemory focused tests；真人 smoke Case A/E/G/H/I |
| 3 | 前端状态、IPC 与推荐合同 | `src/lib/types.ts`、`src/lib/ipc.ts`、`src/lib/recommendations.ts`、`src/lib/recommendations.test.ts`、`src/state/useAppState.ts` | TS 类型、Tauri 调用、全局状态入口、`RecommendationCandidate` 字段合同、dismiss/ignore 行为。 | `npm run build`；`npm run check:recommendations` |
| 4 | 前端页面与交互 | `History.tsx`、`Translation.tsx`、`Snippets.tsx`、`StyleMemory.tsx`、`FloatingShell.tsx`、`ShortcutsSection.tsx` | History 重插入/重写插入、推荐卡、片段确认卡、翻译建议、快捷键入口。 | 浏览器 smoke；真人 smoke Case B/C/D/F/H |
| 5 | i18n 与 copy | `src/i18n/en.ts`、`zh-CN.ts`、`zh-TW.ts`、`ja.ts`、`ko.ts` | 新页面、按钮、反馈、推荐和快捷键文案。 | `npm run check:i18n-visible-copy` |
| 6 | 验证脚本与构建 | `package.json`、`vite.config.ts`、`scripts/check-human-smoke-*.mjs`、`scripts/prepare-human-smoke-results.mjs`、`scripts/check-prepare-human-smoke-results.mjs`、`scripts/record-human-smoke-case.mjs`、`scripts/check-record-human-smoke-case.mjs`、`scripts/finalize-human-smoke-results.mjs`、`scripts/check-finalize-human-smoke-results.mjs`、`scripts/check-phase23-*.mjs`、`scripts/check-worktree-hygiene.mjs`、`scripts/check-recommendations.mjs`、`scripts/check-style-pack-archive-compat.mjs` | manualChunks、安装一致性、真人 smoke readiness/results、results 合同自测、前置检查预填及自测、逐 Case 记录及自测、安全 finalize 及自测、静态合同、工作树卫生、推荐行为、风格包 ZIP 兼容、Phase 23 汇总 gate。 | `npm run build`；`npm run check:phase23-static-contracts`；`npm run check:worktree-hygiene`；`npm run check:recommendations`；`npm run check:style-pack-archive-compat`；`npm run check:human-smoke-results-contracts`；`npm run check:prepare-human-smoke-results`；`npm run check:record-human-smoke-case`；`npm run check:finalize-human-smoke-results`；`npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted --dry-run`；`npm run check:phase23-gate` |
| 7 | 文档与验收证据 | `task_plan.md`、`findings.md`、`docs/superpowers/specs/*`、`docs/superpowers/goals/*`、`docs/superpowers/reports/*` | SPEC、GOAL、审计、runbook、results 模板、工作树库存。 | 文档扫描；`npm run check:worktree-hygiene` |
| 8 | 本地证据/备份 | `stype-app-backups/*`、`work/sopc-roundtable/*` | 本机安装回滚点和圆桌资料。 | 不建议混入产品代码提交；保留为本地证据或单独归档 |

## 3. 当前已验证 gate

| Gate | 当前结果 | 说明 |
|---|---:|---|
| `npm run build` | 通过 | 主 chunk `338.12 kB`，无 Vite 500 kB warning。 |
| `npm run check:i18n-visible-copy` | 通过 | `i18n visible-copy guard ok: 5 files`，已覆盖 Style 页。 |
| `npm run check:phase23-static-contracts` | 通过 | 推荐候选字段、六类推荐类型、页面接线、人类 smoke 文档、热路径边界，以及 SPEC/GOAL/评审/worktree/review runbook 交接文档均通过。 |
| `npm run check:recommendations` | 通过 | 推荐生成、排序、dismiss/ignore、过期过滤、隐私原文不外露和重复推荐抑制均通过。 |
| `npm run check:style-pack-archive-compat` | 通过 | 5 个 focused Rust filters 均实际命中测试并通过；覆盖旧 v1 manifest、新 v2 scene rule、导出 manifest、导入 scene rule 重映射和 legacy expert 默认角色卡。 |
| `npm run check:human-smoke-readiness` | 通过 | runbook Case A-I 齐全；local/installed/running hash 一致；回滚 zip 有效；hash 为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`。 |
| `npm run check:human-smoke-results` | 通过 | 结构检查通过，但 `humanSmokeResultsComplete=false`；preflight 已为 `PASS`，当前会打印 `nextPendingCase`、`nextRecordExample` 和 `nextExpectedObservation`。 |
| `npm run check:human-smoke-results-contracts` | 通过 | 正向完整 Evidence 夹具通过；空 Evidence 假 PASS 和 Case D ENV 缺 History 安全说明均会失败。 |
| `npm run check:prepare-human-smoke-results` | 通过 | 临时 results 预填后 Case A-I 和顶部状态仍为 `PENDING`；缺少目标 App 会失败。 |
| `npm run check:record-human-smoke-case` | 通过 | 临时 results 记录后顶部状态仍为 `PENDING`；空 Evidence、FAIL 缺 Failure Level、Case D ENV 缺 History 安全说明会失败。 |
| `npm run check:finalize-human-smoke-results` | 通过 | 完整 results 可安全改顶层 PASS；不完整 results 不写回且保持 `PENDING`。 |
| `npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted --dry-run` | 通过 | 可预填前置检查表；dry-run 不修改 results，Case A-I 仍保持 `PENDING`。 |
| `npm run check:human-smoke-results -- --require-pass` | 按预期失败 | Preflight 已填且 hash 匹配；Case A-I 仍为 `PENDING` 且 Evidence 未填，不能误标真人 smoke 完成。 |
| `npm run check:worktree-hygiene` | 通过 | 执行 `git diff --check`，并扫描 28 个未跟踪源码/文档/脚本交付物；排除 `stype-app-backups/` 与 `work/`。 |
| `npm run check:phase23-gate` | 通过 | 汇总 build、i18n、静态合同、推荐行为、readiness、results 合同测试、预填脚本合同测试、results 结构和 `worktreeHygiene=true`。 |
| `npm run check:phase23-gate -- --full` | 通过 | 2026-06-07 00:44 CST 复核通过；包含默认 gate、逐 Case 记录与安全 finalize 合同测试、Rust fmt check、Rust 全量测试和 ZIP 兼容门禁；Rust tests `375 passed / 0 failed`。 |
| `npm run check:phase23-gate -- --require-human-pass` | 按预期失败 | 2026-06-07 复核失败点仍是 `human smoke results require pass`；Case A-I 和 Evidence 仍未完成。 |

## 3.1 Review / Commit 拆分 runbook

真人 smoke 通过后，按 `docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md` 拆分 review / commit：

1. 后端可复用输入层基础。
2. 前端页面与交互。
3. i18n 与前端构建拆包。
4. Phase 23 验证脚本与 package scripts。
5. SPEC / GOAL / 验收文档。

`stype-app-backups/` 和 `work/sopc-roundtable/` 仍作为本地证据或单独归档处理，不混入产品代码提交。

## 3.2 最新合同对齐记录

- 深度推荐与安全回滚 SPEC、对应 `/goal`、评审报告、`task_plan.md` 和 `findings.md` 已对齐当前工程字段：`reasonSummary/sourceEvidence/suggestedAction/safetySummary`。
- 推荐类型合同已从五类补齐为六类：`reuseLastResult/createSnippet/translationTarget/styleMemory/historyReinsert/expertPackSuggestion`。
- `~/Documents/New project 2` 中的文档/备份镜像也已同步同一合同，避免下次从镜像目录接手读到旧字段。

## 4. 不应混淆的边界

- `check:human-smoke-readiness` 证明“可以开始测”，不证明真人输入已经通过。
- `check:human-smoke-results` 默认只证明结果表结构有效；最终关闭 Phase 23 必须跑 `-- --require-pass`，并且前置检查、测试日期、目标 App、权限、Case Evidence 都要填完。
- `stype-app-backups/*` 是安装回滚证据，不是产品源码。
- `work/sopc-roundtable/*` 是专家圆桌过程资料，不应和产品功能提交混在一起。
- 旧 tracked 文档中已有少量历史尾随空格；当前 `check:worktree-hygiene` 只对 tracked diff 跑 `git diff --check`，并额外扫描 untracked 交付物，未做无关历史清理。

## 5. 下一步接手建议

1. 先跑：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:phase23-gate
npm run check:human-smoke-readiness
```

2. 按 runbook 做真人输入测试并填写：

```text
docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md
```

3. 填完后跑：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:phase23-gate -- --require-human-pass
```

4. 如果失败：

- P0/P1：优先修代码，不继续扩功能。
- P2：记录到 `findings.md`，可放入下一轮体验优化。
- ENV：保留环境说明，不当作产品功能失败。

5. 如果通过：

- 更新 `task_plan.md` Phase 23 真人 smoke 项。
- 更新 `findings.md` 可复用输入层审计。
- 再考虑按本库存拆分 review/commit。
