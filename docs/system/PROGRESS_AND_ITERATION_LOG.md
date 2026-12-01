# Stype 项目演进进度与里程碑台账（Progress & Iteration Ledger）

- **当前最新里程碑**：`v2.0.0-liquid-mind-rc1`（2026-12-01 封板 · Phase S0–S5 全量竣工 · 10/10 门禁全绿）
- **上一代回滚基线**：`v1.4.0-phase4-milestone`（2026-11-30 封板 · 外部独立保险箱随时可一键无损回退）
- **关联文档**：[Stype 2.0 总控中心](../v2/README.md) · [文档总导航](../README.md) · [PRD](PRD.md) · [HLD](HLD.md) · [可回滚保存手册](ROLLBACK_AND_RELEASE_RUNBOOK.md)

---

## 1. 全周期阶段演进全景图

```mermaid
flowchart LR
  M0["第一代：上游分叉与能力成型<br/>OpenLess MIT -> Stype 1.3.2~1.3.22<br/>专家包 / 场景路由 / 助手 / 朗读 / 截图"]
  M1["第二代：工程硬化与接手治理<br/>Phase 0~3 & v1.3.23<br/>ActiveAsr统一 / 剪贴板多UTI / 单Condvar热键 / 67%减包"]
  M2["第三代：旗舰体验跨越与上线<br/>v1.4.0 正式公证发布<br/>速度代理体检仪 / StyleMemory 2.0 / 连说FIFO / 剪贴板锚定"]
  M3["第四代：深度自学习与零损闭环<br/>Phase 4 完整收口 (当前基线)<br/>8s焦点学习 / AppCatalog / IP_BOUND_IF / 截图保护 & AX直写"]
  M4["第五代：Stype 2.0 Liquid Mind 超级重构 (当前基线)<br/>六包微内核 / SQLite WAL+FTS5 / 零吞字环缓冲+24h录音舱<br/>口语微指令+真值锁 / 搜狗Rime+符号雷达 / 双轨胶囊+Air-Gap+MCP"]

  M0 --> M1 --> M2 --> M3 --> M4
```

---

## 2. 核心工程质量与性能指标跨越对比

| 关键工程维度 | `v1.3.22` 接手基线 (`efa294a`) | `v1.4.0` Phase 4 里程碑基线 (`HEAD`) | 演进收益说明 |
|---|---|---|---|
| **Rust 后端编译警告** | `45` 个编译器 Warning | **`0` Warning**（`-D warnings` 门禁强制） | 彻底清理死代码、未处理返回与可变借用隐患 |
| **自动化后端测试规模** | `503` 个单测 | **`540` 单元 + `67` 独立集成 = `607` 用例** | 全覆盖状态机、差分学习、代理探针、应用目录与插入保护 |
| **全局动作热键后台线程** | `~20` 个独立轮询休眠线程 | **`1` 个 `Condvar` 事件驱动守护线程** | 消除后台空转唤醒开销，热更新原子生效 |
| **前端主入口 JS 体积** | `667 kB` 单体加载 | **`156 kB` 入口 + 6 窗口按需懒加载** | 浮窗首屏解析提速 `67%+`，子窗口权限最小化拆分 |
| **热路径磁盘与钥匙串阻塞** | 每次听写同步读盘解析多个 JSON | **写透内存缓存 + 启动预热钥匙串封套** | 按键开录与收尾纠错实现内存零磁盘等待 |
| **LLM 系统提示词缓存命中** | 顶层拼动态 App 名导致前缀失效 | **Byte-0 静态前缀锁死 + 命中率折算账本** | 跨窗口切换稳定复用服务端 Prefix KV-Cache |
| **剪贴板与目标写入安全性** | 纯文本恢复易丢富文本/冲掉新截图 | **`AXSelectedText` 校验直写 + 多 UTI 恢复 + 新截图保护** | 原生控件零剪贴板触碰；截图与富文本 100% 无损 |
| **跨会话表达自学习能力** | 仅支持用户手工编写长指令 | **上屏 8s 无感焦点观测 + 原位 LCS 差分归因** | 零额外云端耗时自动沉淀词条、禁用词与应用语气 |
| **代理翻墙变慢诊断能力** | 黑盒等待，无法区分代理或思考卡顿 | **`IP_BOUND_IF` 物理网卡对比 + TTFT/思考探针** | 精准识破 Clash/Surge TUN 透明劫持与隐式推理并提供一键自愈 |

---

## 3. 分阶段 Commit 级演进台账（`efa294a` → `v1.4.0-phase4-milestone`）

### 阶段 A：历史能力积淀期（`v0.1` → `v1.3.22`）
- **基线标签**：`v1.3.22-handoff-baseline`（Commit `efa294a`）
- **已沉淀底座**：基于 OpenLess MIT 分叉，完成 Stype 品牌化、8 个内置行业专家包、本地确定性场景路由（Off/Suggest/Auto）、常用片段、个人词库与纠错、独立翻译、划词语音问答、多轮工具调用语音助手、内置中英 MeloTTS 朗读、冻屏截图标注及 `morewater` ASR 接入。

### 阶段 B：Phase 0–3 底层架构硬化与 `v1.3.23` 发布（`95a2d7d` → `eb45e05`）

| Commit | 阶段模块 | 核心工程交付 |
|---|---|---|
| `95a2d7d` | Phase 0 跨机接手 | 清理历史硬编码机器路径、修复字体打包格式、打通 `stype.sopc.club` 自动化构建与核验链路 |
| `b454926` | Phase 1 核心收口 | 统一听写/QA/助手三端 `ActiveAsr` 抽象、实现 macOS `NSPasteboard` 多 UTI 无损快照恢复、HTTP 客户端连接池化、`QwenAsrEngine` 并发锁保护 |
| `af7e8cf` | Phase 2 体验与安全 | 45ms 缓冲流式润色预览、助手与朗读日志隐私脱敏、前端窗口级代码分割（减包 67%）、拆分 `default.json` 与 `floating.json` 最小权限 |
| `47f9a32` | Phase 3 线程与解耦 | 将 20 个动作热键轮询线程收敛为单 `Condvar` `HotkeyRegistryControl`，并将巨型 `coordinator` 与 `commands` 按职责拆分子模块 |
| `d0c5056`–`eb45e05` | `v1.3.23` 公证闭环 | 修复内置 TTS 资源打包映射、纯 `hdiutil` 无弹窗 DMG 生成及 Apple `notarytool --no-s3-acceleration` 稳定公证脚本 |

### 阶段 C：`v1.4.0` 旗舰体验升级与正式上线（`46cf36a` → `fcd2db9`）

| Commit | 阶段模块 | 核心工程交付 |
|---|---|---|
| `46cf36a` | 速度与代理体检仪 | 新增 `network_doctor.rs` 与 `SpeedDoctorPanel.tsx`：TUN/Fake-IP 检测、直连 vs 代理双路竞速、LLM TTFT/思考探针与四段式 P50/P90 瀑布 |
| `af0cf48` | StyleMemory 2.0 | 重排 `polish.rs` 实现 Byte-0 Prefix KV-Cache 对齐，新增 `style_diff_learner.rs` 零云端耗时本地 LCS 编辑差分归因学习 |
| `ad71238` | 极速心流与多屏 | 新增 `≤6` 字干净短句免云端直通旁路、极速连续口述后台摘离与 `FinalizeOrderGuard` FIFO 保序队列、多显示器跟随鼠标胶囊定位 |
| `56ce575` | 动态语境与热缓存 | 新增 `live_clipboard.rs` 录音期新复制文本密钥脱敏锚定；四大本地 Store 升级写透内存缓存；启动预热系统钥匙串缓存 |
| `fcd2db9` | `v1.4.0` 公证上线 | 完成五处版本号升级至 `1.4.0`、Apple Developer ID 签名公证、本机无损保留配置热升级及 `https://stype.sopc.club` 正式上线 |

### 阶段 D：Phase 4 深度自学习与系统级闭环收口（`68930d8` → 当前里程碑）

| Commit | 阶段模块 | 核心工程交付 |
|---|---|---|
| `68930d8` | 8 秒无感焦点学习 | 新增 `post_insert_learner.rs`（上屏后 8s macOS AX 焦点原位修改观测、跳过密码框、Dice 相似度防误判）与结果卡原位编辑学习抽屉 |
| `18ba670` | 应用预设与免口令路由 | 新增 `app_catalog.rs`（6 大类 46 款跨平台应用预设）、支持无触发词纯应用自动切换风格（`confidence=76`）及录音中单次按键豁免 |
| `6f26008` | 物理网卡探针与缓存账本 | 新增 macOS `IP_BOUND_IF` 物理网卡直连 RTT 探针识破 `redir-host` TUN 劫持；全链路采集并展示 LLM 前缀缓存命中率与多云 ASR 用量 |
| `d4b3087` | 截图保护与 AX 直写 | 录音期新截图自动置位保护锁跳过旧剪贴板恢复；macOS 原生控件优先 `AXSelectedText` 零剪贴板直写并立即读回 `AXValue` 校验 |
| `c00f339` | 静态契约与全量回归 | 同步 `architecture.md` 与静态契约脚本，通过 10/10 门禁与 Developer ID 完整打包启动冒烟验证 |
| `2fe3f10` | 文档体系与里程碑封板 | 建立 L0–L3 四层渐进式披露文档体系（PRD / HLD / 开发手册 / 进度台账 / 回滚手册 / 归档索引），固化 `v1.4.0-phase4-milestone` 全量可回滚基线 |

### 阶段 E：Stype 2.0「Liquid Mind」超级结构性重构（`aa44bf0` → `v2.0.0-liquid-mind-rc1`）

| Commit | 阶段模块 | 核心工程交付 |
|---|---|---|
| `aa44bf0` | Phase S0 蓝图与防断档体系 | 建立 `docs/v2/{README,PRD_V2,HLD_V2,MIGRATION_AND_SAFETY_PLAYBOOK,EXECUTION_PROGRESS}.md`，确立绞杀者无损双写与断点恢复账本 |
| `cd95a81` | Phase S1 微内核与 SQLite WAL | 搭建 Cargo Workspace，落地 `stype-domain` 与 `stype-storage`（bundled SQLite WAL + FTS5 全文检索 + JSON 首次幂等导入与实时双写同步） |
| `cb38593` | Phase S2 零吞字声学与黑匣子 | 落地 `stype-audio`（320ms `PreRollRingBuffer` + 15s 隐私合规温热流池 + 24h 本地 WAV `AudioVault` 循环黑匣子 + 一键重转写 IPC + `SessionTraceDag`） |
| `6734a06` | Phase S3–S4.1 真值锁、词库与气隙 | 落地 `stype-intent`（顺嘴拆字纠偏 + 话尾指令剥离 + Semantic Truth Lock™ 数值/否定词锁定与 LCS 词级对比）、`stype-lexicon`（音素匹配 + 搜狗 `.scel`/Rime/CSV 解析 + IDE 符号雷达）、`TapOrHold` 自适应手势、无焦点保护舱与 Privacy Air-Gap™ 断网气隙 |
| `2191fd9` | Phase S4.2 双轨胶囊与透视工作台 | 落地 `✦ AI 指令` 原位抽屉与净文填入、X-Ray 真值锁红绿对比与 7 阶流水线面板、搜狗/Rime 一键搬家向导、隐私气隙盾配置及中/繁/英/日/韩五语种完整同步 |
| `4904aae` | Phase S5.1 双向 Voice MCP | 落地 `mcp_server.rs`（`openless --mcp-server` 标准 JSON-RPC 2.0 服务，支持状态巡检、近期口述脱敏读取、FTS5 搜索与本地语音播报） |
| **本提交** | **Phase S5.2 总回归与封板** | **通过全仓 10/10 质量门禁、完成无损 TCC 本地签名打包与 MCP 实机协议冒烟，固化 `v2.0.0-liquid-mind-rc1` 里程碑** |

---

## 4. 下一阶段（重大结构性升级）启动前检查表

在推进下一轮结构性大改前，以下前置条件已 100% 满足：
- [x] **基线代码零技术债告警**：Rust 后端 `0` 警告、`540 + 67` 测试全绿、前端 `tsc && vite build` 全绿。
- [x] **架构全景与大文件热点已精确测绘**：详见 [HLD 第 7 节《面向下一阶段重大结构性升级的架构审视与解耦路标》](HLD.md)。
- [x] **双重独立回滚保险已就位**：Git 注释标签 `v1.4.0-phase4-milestone` + 仓库外独立 SHA-256 校验全量快照包（含离线 Git Bundle、公证版 `Stype.app`、原生静态库与脱敏用户配置备份）。
