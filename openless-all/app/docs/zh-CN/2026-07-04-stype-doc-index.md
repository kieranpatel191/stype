# Stype 2026-07-04 文档索引（历史归档）

> **权威导航提示（2026-11-30）**：本文为 `1.3.16–1.3.22` 时期的阶段文档索引归档。最新 `v1.4.0`（Phase 4 基线）四层渐进式披露文档体系请直达 **[文档总导航 `docs/README.md`](../../../../docs/README.md)**。

> 本文保留 2026-07-04 的阶段记录。当前版本、架构和换机步骤见[工程交接入口](../../../../HANDOFF.md)。

日期：2026-07-04
用途：把本轮分散的功能报告、规格、证据目录和桌面同步文件串成一个清晰入口。

> 2026-07-05 更新：如果要跨电脑接手或做最终回归，优先读 `docs/zh-CN/2026-07-05-stype-cross-machine-handoff-index.md`，再读 PRD/HLD/优化总表。本文保留为 2026-07-04 阶段文档索引。
>
> 2026-07-16 更新：发布、下载、官网和私有更新源相关事项，优先读 `docs/zh-CN/2026-07-16-stype-official-website-appops-existing.zh-CN.md`、`docs/zh-CN/2026-07-16-software-distribution-hub.zh-CN.md` 和 `docs/zh-CN/2026-07-16-private-updater-source.zh-CN.md`。

## 推荐阅读顺序

1. `docs/zh-CN/2026-07-05-stype-cross-machine-handoff-index.md`
   跨电脑接手总入口、当前真相源、验证命令和代码入口。

2. `docs/zh-CN/2026-07-05-stype-final-prd.md`
   当前优化版最终 PRD、产品目标、功能需求和验收标准。

3. `docs/zh-CN/2026-07-05-stype-hld.md`
   高层架构、状态流、路由优先级和模块边界。

4. `docs/zh-CN/2026-07-05-stype-optimization-change-log.md`
   优化与修改调整总表、验证矩阵和剩余边界。

5. `docs/zh-CN/2026-07-04-stype-current-handoff.md`  
   当前权威状态、安装版本、备份、快捷键、验证和已知边界。

6. `docs/zh-CN/2026-07-16-stype-official-website-appops-existing.zh-CN.md`
   Stype 官网源码、AppOps `existing` 发布模式、线上地址、下载链接和验证命令。

7. `docs/zh-CN/2026-07-16-software-distribution-hub.zh-CN.md`
   自研软件统一分发源，说明 VPS/NAS 的长期职责分工。

8. `docs/zh-CN/2026-07-16-private-updater-source.zh-CN.md`
   Stype 私有 updater endpoint、manifest、版本号和发布规则。

9. `docs/zh-CN/2026-07-04-stype-simple-asr2-llm-lite.md`  
   ASR 新链路 + LLM 旧快模型的简化落地记录。

10. `docs/zh-CN/2026-07-04-stype-expert-pack-ab-review.md`  
   专家包慢的 A/B 证据和链路归因。

11. `docs/zh-CN/2026-07-04-stype-auto-scene-recognition-routing-optimization.md`  
   全自动场景识别智能路由的本地规则优化。

12. `docs/zh-CN/2026-07-04-stype-suggest-mode-shortcuts-and-tray.md`  
   建议模式采纳、托盘专家包、原文后悔药。

13. `docs/zh-CN/2026-07-04-stype-output-length-level-hotkeys.md`  
   输出长短 1-7 档数字快捷键，以及旧更短/更长快捷键的替换状态。

14. `docs/zh-CN/2026-07-04-stype-current-handoff.md` 的“常用片段与自动场景识别回退审查”小节
   记录片段放弃后回到自动识别、专家包不丢、个人词库 app 作用域不丢，以及 2000 轮压力验证。

## 仓库内文档

| 文档 | 作用 | 当前状态 |
|---|---|---|
| `docs/zh-CN/2026-07-05-stype-cross-machine-handoff-index.md` | 跨电脑接手总入口 | 当前权威 |
| `docs/zh-CN/2026-07-05-stype-final-prd.md` | 最终 PRD | 当前权威 |
| `docs/zh-CN/2026-07-05-stype-hld.md` | HLD / 高层设计 | 当前权威 |
| `docs/zh-CN/2026-07-05-stype-optimization-change-log.md` | 优化修改总表 | 当前权威 |
| `docs/zh-CN/2026-07-16-stype-official-website-appops-existing.zh-CN.md` | 官网源码、发布与线上验证 | 当前权威 |
| `docs/zh-CN/2026-07-16-software-distribution-hub.zh-CN.md` | VPS/NAS 统一分发源方案 | 当前权威 |
| `docs/zh-CN/2026-07-16-private-updater-source.zh-CN.md` | 私有 updater 源与版本规则 | 当前权威 |
| `docs/zh-CN/2026-07-16-lan-deploy-handoff.zh-CN.md` | 局域网旧机器部署交接 | 历史部署交接，按需读 |
| `docs/zh-CN/2026-07-04-stype-current-handoff.md` | 压缩后接手总入口 | 本次新增，当前权威 |
| `docs/zh-CN/2026-07-04-stype-doc-index.md` | 文档架构索引 | 本次新增，当前权威 |
| `docs/zh-CN/2026-07-04-stype-simple-asr2-llm-lite.md` | 模型与速度配置 | 已同步 |
| `docs/zh-CN/2026-07-04-stype-expert-pack-ab-review.md` | 真实语音 A/B 归因 | 已同步 |
| `docs/zh-CN/2026-07-04-stype-auto-scene-recognition-routing-optimization.md` | 自动路由优化 | 已同步 |
| `docs/zh-CN/2026-07-04-stype-suggest-mode-shortcuts-and-tray.md` | 建议模式/托盘/原文后悔药 | 已同步 |
| `docs/zh-CN/2026-07-04-stype-output-length-level-hotkeys.md` | 输出长短数字档位 | 已同步 |
| `docs/zh-CN/expert-style-packs-midterm-alignment.md` | 专家包中期对齐 | 旧背景文档，按需读 |

## 上层工程文档

这些文件在 `~/Documents/New project/openless/docs/superpowers` 下，用于记录更大范围的规格、报告和安装同步：

- `~/Documents/New project/openless/docs/superpowers/specs/2026-07-04-stype-latency-accuracy-optimization-spec.zh-CN.md`
- `~/Documents/New project/openless/docs/superpowers/reports/2026-07-04-stype-latency-accuracy-optimization-implementation.zh-CN.md`
- `~/Documents/New project/openless/docs/superpowers/reports/2026-07-04-stype-latest-app-folder-and-lan-sync.zh-CN.md`

说明：上层工程文档记录的是阶段性推进和规格；当前最终安装版、快捷键和回滚点以 `docs/zh-CN/2026-07-04-stype-current-handoff.md` 为准。

## 桌面 APP 同步文件

桌面目录：`~/Desktop/APP`

已同步的阅读文件：

- `Stype-当前最新进度与交接-HANDOFF-2026-07-04.zh-CN.md`
- `Stype-简化配置落地-2026-07-04.zh-CN.md`
- `Stype-专家包语音链路AB审查-2026-07-04.zh-CN.md`
- `Stype-全自动场景识别智能路由优化-2026-07-04.zh-CN.md`
- `Stype-建议模式快捷键与托盘专家包-2026-07-04.zh-CN.md`
- `Stype-输出长短数字档位快捷键-2026-07-04.zh-CN.md`

证据与备份目录：

- `stype-before-output-length-level-hotkeys-20260704-212315/`
- `stype-before-suggestion-shortcuts-20260704-210612/`
- `stype-before-auto-router-20260704-204139/`
- `stype-simple-asr2-llm-lite-2026-07-04T12-23-05-920Z/`
- `stype-simple-config-smoke-2026-07-04T12-24-21-453Z/`
- `stype-voice-ab-2026-07-04T12-03-30-820Z/`
- `stype-textedit-ab-2026-07-04T12-14-18-326Z/`

## 当前权威口径

- 当前安装版：`/Applications/Stype.app`
- 当前本地构建：`src-tauri/target/release/local-bundle/macos/Stype.app`
- 当前 SHA：`a261f851d06a843b8b671d383d94f7487d36be8f4f2c31b952d50bf05a9b8d32`
- 当前备份优先级：先用 `~/Documents/New project/openless/openless-all/stype-app-backups/Stype-before-snippet-scene-audit-20260704-232631.app`，再按功能阶段回滚。

如果旧文档里的 SHA、进程号或默认专家包和这里不同，按这里和 handoff 文件判断，因为它们是在输出长短数字档位安装后重新核对的。

## 后续文档规则

- 新增功能时，继续在 `docs/zh-CN/` 下新增日期化中文记录。
- 发布、下载、官网、版本和 updater 这类运维事实，优先新增或更新 `2026-07-16-*` 发布运维文档，并在本文索引挂入口。
- 如果是更大范围的规格或执行报告，同步到 `~/Documents/New project/openless/docs/superpowers/specs/` 或 `~/Documents/New project/openless/docs/superpowers/reports/`。
- 桌面 `APP` 只放面向接手/回滚/证据阅读的中文副本和测试产物，不放 API Key。
- 涉及安装包状态时，必须重新跑 `npm run check:installed-bundle -- --require-match` 后再写“当前安装版”。
