# Stype 历史文档分代归档索引（Historical Archive Index）

- **归档说明**：仓库演进至今累计沉淀了 **95+ 份**阶段设计稿、排查报告、A/B 评测与旧版交接记录。为保持工程脉络完整可考且不破坏自动化静态契约测试，**所有历史文档均原路径只读保留，不再原位修改**。
- **当前唯一权威入口**：了解现状请始终从 **[文档总导航 `docs/README.md`](../README.md)**、**[PRD](PRD.md)** 与 **[HLD](HLD.md)** 开始。

---

## 1. 受自动化门禁锁定的历史文档清单（切勿删除或移动！）

`openless-all/app/scripts/check-phase23-static-contracts.mjs` 对以下 **11 份文件**的路径存在性及特定证据关键字执行强校验。**在后续重大结构性升级中，请原样保留这些文件**：

| 受保护文件路径 | 锁定原因与校验内容 |
|---|---|
| `architecture.md` | 校验轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`、`format-only repair` 等核心架构声明 |
| `docs/superpowers/specs/2026-06-05-stype-reusable-input-layer-spec.zh-CN.md` | Phase 23 可复用输入层原始规格契约存在性校验 |
| `docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md` | 深度推荐与安全回滚规格字段（`reasonSummary/sourceEvidence/...`）校验 |
| `docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md` | 目标完成准则与真人 Smoke 门禁声明校验 |
| `docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md` | 规格内部评审反对意见闭环记录校验 |
| `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md` | Case A–I 真人验收操作手册结构校验 |
| `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md` | Case A–I 真人验收结果表结构校验 |
| `docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md` | Phase 23 完成审计门禁证据链校验 |
| `docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md` | Phase 23 检查点状态流转记录校验 |
| `docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md` | 工作树拆分清单与 `worktreeHygiene=true` 校验 |
| `docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md` | 提交前硬门禁执行手册校验 |

---

## 2. 历史文档四代分期索引

### 第一期：上游 OpenLess 基础与跨平台专项调研（`2026-05`）
位于 `docs/`、`docs/github-tracking/`、`docs/windows-lifecycle-tracking/`、`docs/windows-ui-tracking/` 及根目录工作笔记：
- **架构与安全早期审计**：`docs/audit-2026-05-06.md`、`docs/audit-2026-05-10-validated.md`、`docs/logic-review-2026-05-10.md`、`docs/tauri-csp.md`。
- **平台底层疑难攻关**：
  - `docs/2026-05-02-windows-terminal-clipboard-restore-investigation.md`（Windows 终端粘贴与剪贴板恢复调研）
  - `docs/issue-420-wayland-hotkey-research.md`（Linux Wayland 全局快捷键限制与 CLI 转发方案）
  - `docs/windows-tauri-test-agent-research.md`、`docs/windows-upstream-pr-workflow.md`（Windows 构建与 TSF 输入法专项）
- **早期专题草稿**：`docs/style-pack-marketplace.md`、`docs/qa-reasoning-roadmap.md`、`docs/volcengine-setup.md`、`docs/auto-update-download-acceleration.md`。
- **根目录历史过程草稿**：`task_plan.md`、`findings.md`（早期多阶段任务草稿本，已由 [`PROGRESS_AND_ITERATION_LOG.md`](PROGRESS_AND_ITERATION_LOG.md) 正式接管）。

### 第二期：Stype 专家包、推荐层与阶段发布规格集（`2026-06`）
主要位于 `docs/superpowers/{specs,plans,goals,reports}/` 与 `docs/stype-feature-route-map.zh-CN.md`：
- **核心路线图**：`docs/stype-feature-route-map.zh-CN.md`（首次确立识别准确层 / 表达生成层 / 复用加速层 / 特殊场景层四层模型）。
- **专家角色卡 v2 与 1.3.2 阶段报告**：`docs/superpowers/reports/2026-06-24-stype-1.3.2-1-stage-release.zh-CN.md` 及配套 Spec/Plan。
- **Phase 23 可复用输入层与真人验收套件**：见上方第 1 节受门禁保护清单。

### 第三期：Stype 全家桶扩展、延迟优化与私有分发建设（`2026-07`）
集中位于 `openless-all/app/docs/zh-CN/`：
- **2026-07-04 ~ 07-05 听写提速与旧版 PRD/HLD**：
  - `2026-07-05-stype-final-prd.md`、`2026-07-05-stype-hld.md`（`1.3.16` 时期版本，现已由 [`docs/system/PRD.md`](PRD.md) 与 [`docs/system/HLD.md`](HLD.md) 全面升级接替）
  - `2026-07-04-stype-expert-pack-ab-review.md`、`2026-07-04-stype-auto-scene-recognition-routing-optimization.md`、`2026-07-04-stype-output-length-level-hotkeys.md`
- **2026-07-06 ~ 07-08 划词、朗读、截图与多轮语音助手专项交付**：
  - `2026-07-06-qa-panel-upgrade.zh-CN.md`、`2026-07-06-style-memory-redesign.zh-CN.md`
  - `2026-07-07-read-aloud-design.zh-CN.md`、`2026-07-07-handoff-screenshot-suite.zh-CN.md`、`2026-07-07-handoff-voice-suite.zh-CN.md`
  - `2026-07-07-voice-assistant-master-plan.zh-CN.md`、`2026-07-08-voice-assistant-full-handoff.zh-CN.md`、`agent-cli-interface.zh-CN.md`
- **2026-07-16 官网、AppOps 与私有自动更新源建设**：
  - `2026-07-16-stype-official-website-appops-existing.zh-CN.md`
  - `2026-07-16-software-distribution-hub.zh-CN.md`
  - `2026-07-16-private-updater-source.zh-CN.md`

### 第四期：`1.3.22` 跨机交接基线记录（`2026-09` ~ `2026-10`）
位于 `openless-all/app/docs/zh-CN/`：
- `2026-09-29-morewater-asr.zh-CN.md`（独立 morewater SAUC 二进制 WebSocket ASR 接入与 `1.3.22` 公证哈希记录）
- `2026-10-28-device-stype-upgrade.zh-CN.md`（多设备升级核验记录）
- `2026-07-05-stype-cross-machine-handoff-index.md`（2026-11-30 接手时整理的 `1.3.22` 跨机启动说明，现已整合进 [`DEVELOPER_GUIDE.md`](DEVELOPER_GUIDE.md) 与 [`HANDOFF.md`](../../HANDOFF.md)）
