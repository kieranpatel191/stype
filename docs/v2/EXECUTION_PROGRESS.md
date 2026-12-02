# Stype 2.0 持久化执行状态机与断点恢复账本（Execution Progress Ledger）

> **用途说明**：本文件是防上下文溢出（Anti-Context-Loss）的**唯一持久化进度真相源**。每完成一个工程切片，必须同步更新本表并随代码一同 Commit。若发生会话切换或 `/compact`，直接从第一个 `IN_PROGRESS` 或 `PENDING` 切片继续推进。

- **当前总体阶段**：`Phase S0 ~ Phase S6 全阶段 + Apple Pure Daylight 极简去AI味全端重构封板（Git Tag v2.0.0-liquid-mind-rc4）`
- **基线回滚锚点**：Git Tag `v1.4.0-phase4-milestone`（外部全量保险箱：`~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/`）
- **最近验证指标**：全仓 10/10 质量门禁 `PASS` · 六包 Rust Workspace + `backend-tests` 编译警告 `0` · 完整 `tauri build --bundles app` Developer ID 签名与真机主窗口/侧栏置顶编辑/560×168零遮挡胶囊截图验收 `PASS`

---

## 1. 全景阶段与原子切片进度总表（S0 → S5）

| 切片 ID | 所属阶段 | 原子交付目标（均须保持全App可编译可运行） | 状态 | 提交 Hash / 验证记录 |
|---|---|---|---|---|
| **S0.1** | **Phase S0：蓝图与防断档体系** | 建立 `docs/v2/{README,PRD_V2,HLD_V2,MIGRATION_AND_SAFETY_PLAYBOOK,EXECUTION_PROGRESS}.md` 并挂入总导航与静态门禁 | `DONE` | `aa44bf0` · 门禁全绿 |
| **S1.1** | **Phase S1：微内核与 SQLite 底座** | 在 `src-tauri/` 搭建 Cargo Workspace（兼容 `backend-tests`），落地 `crates/stype-domain`（Trace / 真值锁 / 口语微指令 / 隐私气隙领域契约）并扩展 `UserPreferences` | `DONE` | `cd95a81` · 0 Warning |
| **S1.2** | **Phase S1：微内核与 SQLite 底座** | 落地 `crates/stype-storage`（`rusqlite` bundled WAL + FTS5 全文搜索 + `history/dictionary` 首次幂等导入与双写同步 + `session_traces` & `audio_vault` 表）并接入 `persistence.rs` 与查询 IPC | `DONE` | `cd95a81` · 0 Warning |
| **S2.1** | **Phase S2：零吞字声学与黑匣子** | 落地 `crates/stype-audio`（无锁 `PreRollRingBuffer` + 15s 隐私合规温热租约控制器 + 24h 本地 WAV 录音黑匣子落盘与轮转清理）并接入 `resources.rs` / `dictation.rs` | `DONE` | `cb38593` · 0 Warning |
| **S2.2** | **Phase S2：零吞字声学与黑匣子** | 打通失败会话自动保底入库、**一键重转写 IPC（`retranscribe_history_entry`）** + 全链路可解释 **`SessionTraceDag`** 采集查询 | `DONE` | `cb38593` · 0 Warning |
| **S3.1** | **Phase S3：音素词库与真值锁** | 落地 `crates/stype-intent`：**口语顺嘴微指令引擎**（60+ 汉字拆字纠偏如“女字旁的她/弓长张” + 大小写/驼峰纠偏 + 话尾“翻译成XX/列成要点”指令剥离）+ **Semantic Truth Lock™**（数值/否定词/专名审计与词级 X-Ray Diff） | `DONE` | `6734a06` · 0 Warning |
| **S3.2** | **Phase S3：音素词库与真值锁** | 落地 `crates/stype-lexicon`：**拼音音素 + 英文谐音自动机**、**搜狗 `.scel` / Rime `.dict.yaml` / CSV 批量词库解析器**与**前台 IDE/Git 工作区代码符号动态雷达**，接入主听写热路径 | `DONE` | `6734a06` · 0 Warning |
| **S4.1** | **Phase S4：双轨胶囊与隐私气隙** | 后端接入 **Privacy Air-Gap™ 应用级断网气隙熔断**、`Smart Tap-or-Hold` 单键自适应手势、按应用 `Auto-Enter` 自动发送、无焦点安全保护舱及 **`✦` AI 指令轨（选区原位改写 / 无选区光标生成）** | `DONE` | `6734a06` · 0 Warning |
| **S4.2** | **Phase S4：双轨胶囊与隐私气隙** | 前端工作台与胶囊大升级：`Capsule.tsx` 双轨视觉（`🎙️` vs `✦` + 呼吸滚动字幕 + 技能归因提示 + 指令轻卡片净文填入）、`ResultCard/History` **X-Ray Diff 透视 & SessionTrace 流水线面板 & 重转写按钮**、`Vocab` **搜狗/Rime 一键搬家向导**、`Settings` **隐私气隙盾配置**（五语种 i18n 完整同步） | `DONE` | `2191fd9` · 构建与静态门禁全绿 |
| **S5.1** | **Phase S5：Voice MCP 与终局封板** | 落地内置 **`--mcp-server` 双向 Voice MCP 桥接**（供 Claude Code / Cursor / Antigravity 调用）+ 前端一键复制 MCP 配置 | `DONE` | `4904aae` · 0 Warning & JSON-RPC 单测通过 |
| **S5.2** | **Phase S5：Voice MCP 与终局封板** | 全仓 10 大工程门禁总回归、本地签名打包冒烟验证（`INSTALL=0 ./scripts/build-mac.sh`）、同步更新架构总览文档并固化 `v2.0` 里程碑 | `DONE` | `936c5f0` · 10/10 门禁 & Release 打包冒烟全绿 |
| **S5.3** | **Phase S5+：六大矩阵前端审美与四合一全链路 HCI 升级** | `HID_EVENT_TAP` 硬件头双按独占拦截（解决 Claude Desktop 抢前台）+ 独立 `⌘2` AI 指令热键 + 左侧主菜单「四合一与热键」驾驶舱/六大矩阵实时遥测/真值锁实时 X-Ray 演练台 + 历史记录 FTS5 毫秒检索 +「设置 → 快捷键 / 四合一与气隙」全链路闭环 | `DONE` | `ae7df4d` · 实机双按拦截验收通过 |
| **S6.1** | **Phase S6：Apple Pure Daylight 极简高定与零遮挡胶囊全端重构** | ① 胶囊原生视口扩至 `560×168` 锚底，砍掉独立叠放灰签改为单层内嵌模式指示与毛玻璃双行实时字幕（根治削顶与重叠）；② 全局令牌升级为 `99%` 冰透银白/纯白 + `1%` 博朗微暖赤陶 `#C86B4B` + 纤细原生光学字重（`12.5px` Regular / `19px` Medium / `36px` Light 等宽数字），完整保留灵魂 Slogan `—— 语 言 即 世 界 ——`；③ 侧栏落地「常用 + 更多功能折叠抽屉 + 自定义置顶/上下排序」并完成全端 6 窗口统一换新 | `DONE` | `v2.0.0-liquid-mind-rc4` · 真机多窗口截图验收通过 |

---

## 2. 下一棒立即执行入口（Next Action Pointer）

- **当前目标切片**：`全部完成（ALL DONE · Tag v2.0.0-liquid-mind-rc4）`
- **关键注意事项**：
  1. 修改 `openless-all/app/src-tauri/Cargo.toml` 时，必须声明 `[workspace] members = ["crates/*"] exclude = ["backend-tests"]`，确保 `cargo test --manifest-path src-tauri/backend-tests/Cargo.toml` 不受影响。
  2. 所有新增前端文案必须同步写入 `zh-CN.ts`、`zh-TW.ts`、`en.ts`、`ja.ts`、`ko.ts` 以通过 `npm run check:i18n-visible-copy`。
