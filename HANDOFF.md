# Stype 工程交接与里程碑总入口

当前工程已完成 **[Stype 2.0「Liquid Mind」超级结构性升级（`docs/v2/README.md`）](docs/v2/README.md)** 全阶段落地与 10/10 门禁封板（里程碑标签 **`v2.0.0-liquid-mind-rc1`**，全切片台账见 **[`docs/v2/EXECUTION_PROGRESS.md`](docs/v2/EXECUTION_PROGRESS.md)**），同时完整保留上一代稳定回滚基线 **`v1.4.0-phase4-milestone`**。

## 渐进式披露阅读路径

1. **[项目文档总导航（`docs/README.md`）](docs/README.md)** —— 30 秒按角色（产品 / 架构 / 研发 / 运维）定位唯一权威文档。
2. **[产品需求文档 PRD v1.4（`docs/system/PRD.md`）](docs/system/PRD.md)** —— 八大核心业务域、产品不变量、隐私红线与验收指标。
3. **[高层系统架构设计 HLD v1.4（`docs/system/HLD.md`）](docs/system/HLD.md)** —— 六窗口拓扑、双状态机 + 极速连说 FIFO 队列、模块分层及**下一代重大结构性升级解耦路标**（速览版见 [`architecture.md`](architecture.md)）。
4. **[研发与门禁实战手册（`docs/system/DEVELOPER_GUIDE.md`）](docs/system/DEVELOPER_GUIDE.md)** —— 新机环境准备、Rust/TS 模块地图、IPC/CLI 接口与 10 项必过回归门禁。
5. **[演进进度台账（`docs/system/PROGRESS_AND_ITERATION_LOG.md`）](docs/system/PROGRESS_AND_ITERATION_LOG.md)** —— 从 `v1.3.22` 接手基线到 `Phase 0–4` 全量演进记录与量化指标对比。
6. **[阶段性可回滚保存与发布手册（`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`）](docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md)** —— 源码 Git Tag / 离线 Bundle、本机公证版 `Stype.app`、用户配置无损备份与一键回滚指令。

## 仓库核心目录

- `openless-all/app/`：Tauri 2 + Rust 后端 + React/TS 前端主工程（当前活跃代码库）。
- `website/`：`https://stype.sopc.club` 正式官网静态源码。
- `build-deps/`：Apple Silicon 离线构建所需的 `sherpa-onnx` 静态库归档缓存。
- `docs/system/`：v1.4 Phase 4 最新系统化权威文档集（PRD / HLD / 开发手册 / 进度台账 / 回滚手册 / 归档索引）。
