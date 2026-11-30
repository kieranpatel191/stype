# Stype Phase 23 Review / Commit Runbook

**日期:** 2026-06-06
**分支:** `codex/stype-personal-accuracy-foundation`
**范围:** Phase 23 可复用输入层、深度推荐、安全回滚、真人 smoke gate 与交接文档。
**目的:** 当前工作树跨前端、后端、脚本、文档和本地证据目录。真人 smoke 通过后，按本 runbook 拆分 review/commit，避免把产品代码、验证脚本、安装备份和圆桌过程资料混成一次不可审查提交。

## 1. 提交前硬门禁

只有下面命令都通过，才进入 staging：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:worktree-hygiene
npm run check:phase23-gate -- --full
npm run check:phase23-gate -- --require-human-pass
```

其中 `check:worktree-hygiene` 会覆盖 `git diff --check` 并扫描未跟踪源码/文档/脚本交付物；`--require-human-pass` 必须在真实 Notes/TextEdit smoke 完成后通过。不能用 Browser smoke、dry-run、默认 gate 或 readiness 代替。

## 2. 建议拆分顺序

### Commit 1: 后端可复用输入层基础

职责：

- Snippets / StyleMemory 数据模型与 persistence。
- 复用插入、粘贴上次结果、History 重插入/重写插入。
- 独立翻译听写与听写后 Snippets 检测。

建议文件：

```text
openless-all/app/src-tauri/src/types.rs
openless-all/app/src-tauri/src/persistence.rs
openless-all/app/src-tauri/src/commands.rs
openless-all/app/src-tauri/src/lib.rs
openless-all/app/src-tauri/src/coordinator.rs
openless-all/app/src-tauri/src/coordinator/dictation.rs
```

建议验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml snippets_after_dictation -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml style_memory -- --nocapture
```

### Commit 2: 前端页面与交互

职责：

- History 行动区、重新插入、重写并插入、推荐卡。
- Translation 推荐入口。
- Snippets 页面与确认卡。
- StyleMemory 页面。
- 快捷键设置入口和全局状态接线。

建议文件：

```text
openless-all/app/src/lib/types.ts
openless-all/app/src/lib/ipc.ts
openless-all/app/src/lib/recommendations.ts
openless-all/app/src/lib/recommendations.test.ts
openless-all/app/src/pages/History.tsx
openless-all/app/src/pages/Translation.tsx
openless-all/app/src/pages/Snippets.tsx
openless-all/app/src/pages/StyleMemory.tsx
openless-all/app/src/components/FloatingShell.tsx
openless-all/app/src/pages/settings/ShortcutsSection.tsx
openless-all/app/src/state/useAppState.ts
openless-all/app/src/lib/stylePrefs.test.ts
```

建议验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run build
npm run check:recommendations
```

### Commit 3: i18n 与前端构建拆包

职责：

- Phase 23 新文案多语言资源。
- `vite.config.ts` manual chunks，保持主 chunk 低于 500 kB warning。

建议文件：

```text
openless-all/app/src/i18n/en.ts
openless-all/app/src/i18n/zh-CN.ts
openless-all/app/src/i18n/zh-TW.ts
openless-all/app/src/i18n/ja.ts
openless-all/app/src/i18n/ko.ts
openless-all/app/vite.config.ts
```

建议验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:i18n-visible-copy
npm run build
```

### Commit 4: Phase 23 验证脚本与 package scripts

职责：

- 推荐行为门禁。
- 真人 smoke readiness/results/contract/preflight/record/finalize。
- Phase 23 静态合同和汇总 gate。

建议文件：

```text
openless-all/app/package.json
openless-all/app/scripts/check-recommendations.mjs
openless-all/app/scripts/check-style-pack-archive-compat.mjs
openless-all/app/scripts/check-human-smoke-readiness.mjs
openless-all/app/scripts/check-human-smoke-results.mjs
openless-all/app/scripts/check-human-smoke-results-contracts.mjs
openless-all/app/scripts/prepare-human-smoke-results.mjs
openless-all/app/scripts/check-prepare-human-smoke-results.mjs
openless-all/app/scripts/record-human-smoke-case.mjs
openless-all/app/scripts/check-record-human-smoke-case.mjs
openless-all/app/scripts/finalize-human-smoke-results.mjs
openless-all/app/scripts/check-finalize-human-smoke-results.mjs
openless-all/app/scripts/check-worktree-hygiene.mjs
openless-all/app/scripts/check-phase23-static-contracts.mjs
openless-all/app/scripts/check-phase23-gate.mjs
```

建议验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:phase23-static-contracts
npm run check:recommendations
npm run check:style-pack-archive-compat
npm run check:human-smoke-results-contracts
npm run check:prepare-human-smoke-results
npm run check:record-human-smoke-case
npm run check:finalize-human-smoke-results
npm run check:worktree-hygiene
npm run check:phase23-gate
```

### Commit 5: SPEC / GOAL / 验收文档

职责：

- 可复用输入层 SPEC。
- 深度推荐与安全回滚 SPEC/GOAL/评审。
- 真人 smoke runbook/results/checkpoint/completion audit/worktree inventory/review commit runbook。
- `task_plan.md` 和 `findings.md` 进度同步。

建议文件：

```text
task_plan.md
findings.md
docs/superpowers/specs/2026-06-05-stype-reusable-input-layer-spec.zh-CN.md
docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md
docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md
docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md
docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md
```

建议验证：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:worktree-hygiene
```

## 3. 不建议进入产品提交的本地证据

这些目录用于本机证据、回滚或圆桌过程资料，不建议混入产品代码提交：

```text
stype-app-backups/
work/sopc-roundtable/
```

如果需要保留，可单独归档或单独提交为 local evidence，并在提交信息中明确“不属于产品源码”。

## 4. 最终关闭动作

真人 smoke 通过后，顺序如下：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:worktree-hygiene
npm run check:phase23-gate -- --full
npm run check:phase23-gate -- --require-human-pass
```

然后更新：

- `task_plan.md`：把真人 smoke 项和分组 review 项改为完成。
- `findings.md`：补最终验收结论和任何 P2/ENV 残留。
- `docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md`：把 `真人 smoke` 行从未完成改为通过，并写入 gate 证据。

最后再按本 runbook 分组 staging。

## 5. 风险边界

- 不要在真人 smoke 前把 Phase 23 标记完成。
- 不要用 `npm run check:phase23-gate` 代替 `--require-human-pass`。
- 不要把 Rust warning 清理夹进 Phase 23 提交；它是独立硬化阶段。
- 不要把旧历史未完成项混入本阶段提交，除非本轮确实修改了对应代码并跑了对应验证。
