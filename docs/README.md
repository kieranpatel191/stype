# Stype 项目文档总导航（渐进式披露体系 · v2.0 Liquid Mind 里程碑）

> **当前工程最新里程碑**：`Stype v2.0.0-liquid-mind-rc1`（超级结构性重构全量收口 · 六包微内核 + 双轨胶囊 + 真值锁 + 搜狗/Rime 词库 + 隐私气隙 + Voice MCP · 10/10 门禁全绿）
> **上一代稳定回滚锚点**：`Stype v1.4.0`（Git Tag `v1.4.0-phase4-milestone` · 外部离线保险箱已就绪）
> **Stype 2.0 架构总控中心**：**[Stype 2.0「Liquid Mind」超级结构性重构总控中心 (`docs/v2/README.md`)](v2/README.md)**（含 [`PRD_V2.md`](v2/PRD_V2.md)、[`HLD_V2.md`](v2/HLD_V2.md)、[`安全升级守则`](v2/MIGRATION_AND_SAFETY_PLAYBOOK.md) 与持久化全绿账本 [`EXECUTION_PROGRESS.md`](v2/EXECUTION_PROGRESS.md)）
> **设计原则**：采用 **L0 → L1 → L2 → L3 四层渐进式披露（Progressive Disclosure）** 组织全仓 100+ 份文档。任何角色只需 30 秒即可定位当前唯一权威真相源（Single Source of Truth），按需下钻细节，不被历史阶段记录淹没。

---

## 1. 30 秒按角色速查（我该先读哪篇？）

| 你的角色 / 当前任务 | 第一站（3 分钟建立全局认知） | 第二站（深入细节与边界） |
|---|---|---|
| **产品负责人 / 交互设计**（对齐能力边界、规划下一代大改版） | [PRD：产品需求文档 v1.4](system/PRD.md) | [演进进度与里程碑台账](system/PROGRESS_AND_ITERATION_LOG.md) |
| **系统架构师**（筹备重大结构性升级、模块拆分、状态机演进） | [HLD：高层系统架构设计 v1.4](system/HLD.md)（重点看第 9 节结构性升级路标） | [根目录架构速览](../architecture.md) |
| **前后端研发 / AI Coding Agent**（改代码、加 IPC、跑门禁） | [AGENTS.md](../AGENTS.md) + [研发与门禁实战手册](system/DEVELOPER_GUIDE.md) | [HLD：模块分层与热点](system/HLD.md) |
| **发布运维 / 安全回滚**（本机重装、里程碑回退、`stype.sopc.club` 运维） | [阶段性可回滚保存与发布运维手册](system/ROLLBACK_AND_RELEASE_RUNBOOK.md) | [新机交接速查](../HANDOFF.md) |
| **追溯历史背景**（查阅 0.x–1.3.22 专项报告、A/B 实验、Phase 23 契约） | [历史文档分代归档索引](system/ARCHIVE_INDEX.md) | 对应历史原档（只读归档） |

---

## 2. 四层渐进式披露架构图

```mermaid
flowchart TD
  subgraph L0["L0 · 30 秒总入口层（定位现状与导航）"]
    README["README.zh.md / README.md<br/>产品概览与快速开始"]
    HANDOFF["HANDOFF.md<br/>里程碑快照与一键接手入口"]
    HUB["docs/README.md（本文）<br/>渐进式披露总导航"]
  end

  subgraph L1["L1 · 产品与系统蓝图层（Why & What & Architecture）"]
    PRD["docs/system/PRD.md<br/>八大能力域、核心不变量、隐私边界与 SLA"]
    ARCH["architecture.md<br/>百行级系统调用链高浓缩速览"]
    HLD["docs/system/HLD.md<br/>六窗口拓扑、状态机、模块依赖图与结构重构路标"]
  end

  subgraph L2["L2 · 研发实战与工程契约层（How to Build & Verify）"]
    AGENTS["AGENTS.md / CLAUDE.md<br/>AI Agent 编码红线、Clean-Room 边界与 CI 铁律"]
    DEV["docs/system/DEVELOPER_GUIDE.md<br/>构建环境、Rust/TS 模块字典、IPC/CLI 与 10 大门禁"]
  end

  subgraph L3["L3 · 演进台账、可回滚基线与历史归档层（Progress & Ops & History）"]
    PROG["docs/system/PROGRESS_AND_ITERATION_LOG.md<br/>v0.1 → v1.3.22 → Phase 0–4 全量演进与指标台账"]
    ROLL["docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md<br/>Git 标签 + 离线 Bundle + 本机 App/配置秒级回滚手册"]
    HIST["docs/system/ARCHIVE_INDEX.md<br/>95+ 份历史 Spec/Report 分代索引与静态门禁锁清单"]
  end

  README --> HUB
  HANDOFF --> HUB
  HUB --> PRD
  HUB --> HLD
  ARCH --> HLD
  PRD --> DEV
  HLD --> DEV
  AGENTS --> DEV
  DEV --> PROG
  DEV --> ROLL
  PROG --> HIST
```

---

## 3. 核心权威真相源清单（v1.4 Phase 4 Baseline）

| 层级 | 文档路径 | 核心职责 | 维护策略 |
|---|---|---|---|
| **L0** | [`HANDOFF.md`](../HANDOFF.md) | 工程当前版本号、里程碑 Tag、回滚锚点与核心文档直达链接 | 每次里程碑收口同步 |
| **L0** | [`README.zh.md`](../README.zh.md) / [`README.md`](../README.md) | 面向用户与外部协作者的产品全貌、功能亮点与安装方式 | 用户可见能力变更时同步 |
| **L0** | [`docs/README.md`](README.md) | 全仓文档渐进式披露总入口与新旧文档裁决准则 | 架构级文档增删时同步 |
| **L1** | [`docs/system/PRD.md`](system/PRD.md) | Stype v1.4 完整产品定义、八大业务域、交互契约与非目标边界 | 产品功能或交互变更时同步 |
| **L1** | [`architecture.md`](../architecture.md) | 100 行高密度架构速览（含 `check:phase23-static-contracts` 校验锚点） | 模块入口变化时同步，勿删契约词 |
| **L1** | [`docs/system/HLD.md`](system/HLD.md) | 深度系统架构设计、状态机、缓存/剪贴板/插入矩阵及**下一代结构重构路标** | 架构演进或重大重构前后同步 |
| **L2** | [`AGENTS.md`](../AGENTS.md) / [`CLAUDE.md`](../CLAUDE.md) | AI 协作与工程师必读红线（叶子模块隔离、TCC/Keychain 保护、Windows CI 四条铁律） | 工程规范变更时同步 |
| **L2** | [`docs/system/DEVELOPER_GUIDE.md`](system/DEVELOPER_GUIDE.md) | 源码目录地图、IPC 命令分域表、CLI 参数、原生依赖与 10 项必跑门禁 | 新增模块、命令或脚本时同步 |
| **L3** | [`docs/system/PROGRESS_AND_ITERATION_LOG.md`](system/PROGRESS_AND_ITERATION_LOG.md) | 从 OpenLess MIT 分叉到 Phase 4 完成的全阶段 Commit 演进与量化成果 | 每个阶段里程碑收口时追加 |
| **L3** | [`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`](system/ROLLBACK_AND_RELEASE_RUNBOOK.md) | 源码、原生构建依赖、公证包、本机配置与线上 `stype.sopc.club` 完整回滚方案 | 每次里程碑封板或发版后更新 |
| **L3** | [`docs/system/ARCHIVE_INDEX.md`](system/ARCHIVE_INDEX.md) | `docs/superpowers/*`、`openless-all/app/docs/zh-CN/*` 等历史文档归档地图 | 历史文档只读保留，不再原位散写 |

---

## 4. 新旧文档冲突裁决准则（重要）

1. **当前实现优先级**：`openless-all/app/` 实测通过的代码与测试 > `docs/system/*.md` & `architecture.md`（2026-11-30 v1.4 Phase 4 基线） > `openless-all/app/docs/zh-CN/2026-07..10-*`（1.3.16–1.3.22 阶段记录） > `docs/superpowers/*` 与 `docs/2026-05-*`（早期阶段归档）。
2. **历史标识兼容说明**：产品正式名称为 **Stype**（官网 `https://stype.sopc.club`，安装包 `Stype.app`），但内部 Rust crate 名称 `openless`、Bundle ID `com.openless.app`、系统钥匙串服务名 `com.openless.app` 及用户数据目录 `OpenLess/` 属于**受保护兼容性标识**——严禁在未做全量数据与 TCC 迁移方案前擅自改名。
3. **静态门禁保护提示**：`openless-all/app/scripts/check-phase23-static-contracts.mjs` 对 `architecture.md` 及 `docs/superpowers/` 下 10 份历史验收报告有精确字段校验。推进下一阶段重大结构调整时，请查阅 [历史归档索引中的门禁锁定清单](system/ARCHIVE_INDEX.md)，切勿误删受保护归档文件。
