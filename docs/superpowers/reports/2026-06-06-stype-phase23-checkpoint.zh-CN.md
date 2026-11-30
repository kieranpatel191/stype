# Stype Phase 23 当前检查点

**日期:** 2026-06-06
**一句话状态:** 工程侧已达到可测状态；真人 smoke 尚未完成，不能关闭 Phase 23。
**最新复核:** 2026-06-07 17:59 CST 已复跑 `npm run check:human-smoke-readiness`、`npm run check:human-smoke-results`、`npm run check:phase23-static-contracts`、`npm run check:worktree-hygiene`、`npm run check:phase23-gate` 与 `git diff --check`，均通过；默认 gate 继续证明 `phase23Gate=true`、`stylePackArchiveCompat=true`、`humanSmokeReadiness=true`、`worktreeHygiene=true`。local/installed/running hash 均为 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`，主 chunk `338.12 kB` 且无 Vite 500 kB warning。最近一次 full gate 为 2026-06-07 02:28 CST，`phase23GateFull=true`、Rust tests `375 passed / 0 failed`。`npm run check:phase23-gate -- --require-human-pass` 仍按预期失败，因为 Case A-I 真人 Evidence 尚未填写。

## 1. 先跑这一条

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:phase23-gate -- --full
```

当前期望：

- `phase23Gate=true`
- `phase23StaticContracts=true`
- `recommendation behavior contracts ok`
- `human smoke results contracts ok`
- `prepare human smoke results contracts ok`
- 主 chunk约 `338.12 kB`，仍低于 Vite 500 kB warning 线
- `humanSmokeReadiness=true`
- `worktreeHygieneScanned=28`
- `worktreeHygiene=true`
- `humanSmokeResultsComplete=false`
- `nextPendingCase=A`
- `--require-pass` 还会要求 Case A-I 达到通过条件，并且每个非 PENDING Case 的 Evidence 都已填写。
- Rust tests `375 passed / 0 failed`
- Browser smoke 可见“专家格式 / 已自动补齐格式：Done When。”
- 17:59 CST 目标恢复后复跑默认 gate 仍通过；强制真人 gate 的下一项仍是 `nextPendingCase=A`。

## 2. 用户测试入口

按这个文件做真人测试：

```text
docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md
```

把结果填这里：

```text
docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md
```

前置检查表已按 2026-06-07 当前机器 TCC 授权记录预填；如测试目标 App 或权限状态变化，可重新运行：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted --date=2026-06-07
```

测完每个 Case 后，用脚本记录结果：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-results
```

这条会输出下一项、中文 Evidence 模板和观察重点，例如 `nextPendingCase=A`、`nextPendingName=普通听写基线`、`nextRecordExample=...`、`nextExpectedObservation=...`。

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=A --status=PASS --evidence="TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底"
```

全部 Case 记录完成后，用脚本安全收口顶部状态：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run finalize:human-smoke-results
```

填完后跑最终门禁：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:phase23-gate -- --require-human-pass
```

只有这条通过，才可以把 Phase 23 标记为真人验收通过。

## 3. 当前关键文档

| 文件 | 用途 |
|---|---|
| `docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md` | 完成度审计，说明为什么还不能关闭。 |
| `docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md` | 工作树分组库存，后续 review/commit 按它拆。 |
| `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md` | 真人 smoke 操作步骤。 |
| `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md` | 真人 smoke 结果记录。 |
| `openless-all/app/scripts/check-phase23-static-contracts.mjs` | 静态合同门禁，锁定推荐字段、页面接线和 smoke 文档结构。 |
| `openless-all/app/src-tauri/src/types.rs` | 轻量专家执行层：`StylePackExecutionPlan / ProjectContextCapsule / FormatValidator` 与确定性 `apply_style_pack_format_only_repair`，并记录 `stylePackFormatValidation`。 |
| `openless-all/app/scripts/check-worktree-hygiene.mjs` | 工作树卫生门禁，覆盖 tracked diff whitespace 与 untracked 交付物文本卫生。 |
| `openless-all/app/scripts/check-recommendations.mjs` | 推荐行为门禁，验证生成、过滤、隐私和重复推荐抑制。 |
| `openless-all/app/scripts/check-human-smoke-results-contracts.mjs` | 真人 results gate 的正/负向夹具测试，防止空 Evidence 假 PASS。 |
| `openless-all/app/scripts/check-prepare-human-smoke-results.mjs` | 前置检查预填脚本的合同测试，防止自动改 Case A-I。 |
| `openless-all/app/scripts/record-human-smoke-case.mjs` | 逐 Case 记录真人结果，强制 Evidence/Notes，不修改顶部状态。 |
| `openless-all/app/scripts/check-record-human-smoke-case.mjs` | 逐 Case 记录脚本的合同测试，防止空 Evidence 假 PASS。 |
| `openless-all/app/scripts/finalize-human-smoke-results.mjs` | 所有真人证据满足后才允许把 results 顶部状态改为 `PASS`。 |
| `openless-all/app/scripts/check-finalize-human-smoke-results.mjs` | finalize 脚本的合同测试，防止不完整 results 被自动标 PASS。 |
| `docs/superpowers/specs/2026-06-05-stype-reusable-input-layer-spec.zh-CN.md` | 可复用输入层 SPEC。 |
| `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md` | 深度推荐与安全回滚 SPEC。 |

## 4. 当前不能做的事

- 不能因为 `npm run check:phase23-gate` 通过就标记完成；它默认不要求真人 results 全 PASS。
- 不能用 Browser smoke 代替 Notes/TextEdit 真实输入 smoke。
- 不能把 `stype-app-backups/*` 和 `work/sopc-roundtable/*` 混入产品代码提交。
- 不能顺手清理 Rust warning；它是独立硬化阶段。

## 5. 最小关闭清单

- [ ] Case A-I 已由用户真实测试。
- [x] 前置检查表已填写，`readiness gate` 为 `PASS`，Stype hash 与 runbook 一致。
- [ ] 每个非 `PENDING` Case 的 Evidence 已填写；ENV/FAIL 的 Notes 已说明原因。
- [ ] `human-smoke-results` 顶部状态改为 `PASS`。
- [ ] `npm run check:phase23-gate -- --require-human-pass` 通过。
- [ ] 若有 P0/P1 FAIL，已修复并复测。
- [ ] `task_plan.md` 和 `findings.md` 同步最终结果。
