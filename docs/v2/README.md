# Stype 2.0「Liquid Mind」渐进式披露研发总控中心

> **版本定位**：在 `v1.4.0-phase4-milestone` 稳定基线之上，推进面向下一代「输入 × LLM 无缝融合、零吞字、零幻觉、隐私气隙与微内核化」的超级结构性升级。
> **核心铁律**：**任何时刻工作树必须可编译、测试必须全绿、打包出的 `Stype.app` 必须可正常启动听写、旧版用户数据 100% 零损兼容。**

---

## 1. 渐进式披露阅读导航（30 秒直达）

| 层级 | 文档路径 | 解决什么问题（何时阅读） |
|---|---|---|
| **L0 断点续传总控** | **[`EXECUTION_PROGRESS.md`](EXECUTION_PROGRESS.md)** | **【新会话/上下文压缩后第一必读】** 查看当前精确执行到哪一阶段、已完成 Commit、测试基线与下一棒原子任务 |
| **L1 产品规格书** | **[`PRD_V2.md`](PRD_V2.md)** | Stype 2.0 六大核心产品史诗（含 Chatterfly 双轨微指令融合、真值锁、拼音与代码符号雷达、搜狗/Rime 搬家、隐私气隙、录音黑匣子、Voice MCP）与验收标准 |
| **L1 架构设计书** | **[`HLD_V2.md`](HLD_V2.md)** | Cargo 微内核子 Crate 拓扑、SQLite WAL + FTS5 双写存储模型、口语元指令解析器、真值锁算法、前端 `features/` 模块化架构 |
| **L2 安全迁移守则** | **[`MIGRATION_AND_SAFETY_PLAYBOOK.md`](MIGRATION_AND_SAFETY_PLAYBOOK.md)** | 如何用「绞杀者模式（Strangler Fig）+ 门面双写」消解破坏性变更风险，保障升级与回退双向零故障 |
| **基线对照（v1.4）** | [`../README.md`](../README.md) · [`../system/HLD.md`](../system/HLD.md) | 查阅 `v1.4.0` 基线全貌与 `v1.4.0-phase4-milestone` 回滚手册 |

---

## 2. 防上下文丢失（Anti-Context-Loss）断点接力协议

由于 Stype 2.0 属于跨多阶段的大型系统工程，为彻底杜绝“长对话上下文写满或跨会话切换导致进度断档、重复施工或漏改”，全流程强制执行以下 **4 步持久化状态机协议**：

1. **原子切片推进（Atomic Vertical Slices）**：将庞大的重构拆解为 `S1` → `S5` 共 **12 个独立可编译、可测试、可交付的垂直切片**，严禁一次性把整个仓库拆成半成品导致数小时无法编译。
2. **代码与账本同提交（Code + Ledger Co-Commit）**：每完成一个切片并通过门禁后，**必须在同一次 Git Commit 中同步更新 [`EXECUTION_PROGRESS.md`](EXECUTION_PROGRESS.md)** 的状态、测试计数、新增文件清单与下一切片入口。
3. **30 秒冷启动恢复流程（Cold-Start Resume）**：任何新对话或 `/compact` 后恢复工作时，只需依次执行：
   ```bash
   # 1. 读取最新进度状态机与最后 5 条提交
   git log --oneline --decorate -n 5
   # 2. 阅读 docs/v2/EXECUTION_PROGRESS.md 定位第一个 [IN_PROGRESS] 或 [PENDING] 切片
   # 3. 跑一次快速健康检查确认当前基线 100% 绿灯后再动刀下一切片
   ```
4. **随时秒级安全逃生舱**：
   - 回退最近一个切片：`git reset --hard HEAD~1`
   - 完全回退至 v2 动工前黄金基线：`git reset --hard v1.4.0-phase4-milestone`（或执行 `~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/RESTORE_MILESTONE.sh`）
