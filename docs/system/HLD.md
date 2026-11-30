# Stype 高层系统架构设计（HLD · v1.4 Phase 4 基线版）

- **文档状态**：当前唯一权威系统架构设计（替代早期 `1.3.16` 阶段稿 [`2026-07-05-stype-hld.md`](../../openless-all/app/docs/zh-CN/2026-07-05-stype-hld.md)，与百行速览 [`architecture.md`](../../architecture.md) 互为详略配套）
- **适用版本**：`Stype v1.4.0`（Phase 4 完整工程里程碑 · `v1.4.0-phase4-milestone`）
- **更新日期**：2026-11-30
- **源码根路径**：`openless-all/app/`（下文相对路径均以此目录为基准）
- **关联文档**：[文档总导航](../README.md) · [PRD 产品需求文档](PRD.md) · [研发与门禁实战手册](DEVELOPER_GUIDE.md)

---

## 1. 架构设计原则与核心约束

1. **单一会话状态所有者（Single State Owner）**：`coordinator::Coordinator` 是全进程唯一拥有听写、连说队列、划词问答与语音助手运行态的编排器；纯状态流转抽离在无 Tauri/IO 依赖的 `coordinator_state.rs` 中以便确定性单元测试。
2. **严格的叶子模块单向依赖（Strict Leaf Isolation）**：`src-tauri/src/` 下所有业务与基础设施叶子模块（`asr/*`、`polish.rs`、`insertion.rs`、`network_doctor.rs`、`style_diff_learner.rs`、`post_insert_learner.rs`、`live_clipboard.rs`、`scene_recognition.rs`、`app_catalog.rs` 等）**只允许依赖 `types.rs`**，严禁叶子模块相互横向调用；一切跨模块组装必须在 `coordinator/*` 完成（由自动化静态审计强制守护）。
3. **热路径零同步阻塞与零抢焦点**：录音与上屏热路径禁止同步磁盘 JSON 反序列化（全部走写透内存缓存与钥匙串预热缓存），禁止调用 `NSApp.activate` 抢夺目标应用焦点。
4. **兼容性身份冻结**：产品展示名为 `Stype`，但底层 `bundle identifier = com.openless.app`、系统钥匙串 `service = com.openless.app`、Rust crate `openless` 与用户数据目录 `OpenLess/`（含 `dictionary.json`）保持恒定，保障老用户升级零掉权限、零丢词库。

---

## 2. 宿主进程、六窗口拓扑与最小权限隔离

Tauri 2 单原生宿主进程挂载一套 Vite + React 18 前端构建产物，通过 URL 查询参数 `?window=<label>` 按路由懒加载（`React.lazy`）六个独立职责 WebView 窗口，主入口 bundle 从 `667 kB` 压降至 `156 kB`。

```mermaid
flowchart TB
  subgraph Host["Rust 原生宿主进程 (src-tauri)"]
    CLI["cli.rs + single-instance<br/>外部命令行转发"]
    HK["hotkey.rs + combo_hotkey.rs + hotkey_registry.rs<br/>CGEventTap / WH_KEYBOARD_LL + 单线程 Condvar 调度"]
    COORD["coordinator::Coordinator<br/>全局唯一会话编排器 & FIFO 队列"]
    LEAF["20+ 纯叶子能力模块<br/>ASR / Polish / Insertion / Doctor / Learner / Store"]
    CMD["commands/* (IPC 门面)"]
  end

  subgraph WebViews["6 个按需懒加载 WebView 窗口 (src/main.tsx)"]
    W_MAIN["main (主工作台)<br/>capabilities/default.json"]
    W_CAP["capsule (底部状态胶囊)<br/>capabilities/floating.json"]
    W_PANEL["panel (托盘快捷面板)<br/>capabilities/floating.json"]
    W_QA["qa (划词语音问答)<br/>capabilities/floating.json"]
    W_AST["assistant (多轮语音助手)<br/>capabilities/default.json"]
    W_ANN["annotate (冻屏截图标注)<br/>capabilities/floating.json"]
  end

  CLI --> COORD
  HK --> COORD
  COORD <--> LEAF
  WebViews -- "invoke (src/lib/ipc.ts)" --> CMD
  CMD --> COORD
  COORD -- "emit (capsule:state / qa:state / assistant:*)" --> WebViews
```

### 2.1 六窗口职责与安全权限边界

| 窗口标签 | 前端入口模块 | 焦点属性 | Tauri Capability 集合 | 权限隔离说明 |
|---|---|---|---|---|
| `main` | `src/App.tsx` + `src/pages/*` | 常规可聚焦窗口 | `default.json` | 允许系统文件对话框、自动更新、开机自启与完整管理命令 |
| `assistant` | `src/pages/Assistant.tsx` | 常规可聚焦浮窗 | `default.json` | 允许会话附件选取与受控工具交互 |
| `capsule` | `src/components/Capsule.tsx` | 置顶无焦点悬浮层 | `floating.json` | 最小权限集：禁止访问 updater、autostart、shell open |
| `panel` | `src/pages/TrayPanel.tsx` | 托盘弹出无边框层 | `floating.json` | 最小权限集：仅允许模式切换、快捷触发与状态订阅 |
| `qa` | `src/pages/QaPanel.tsx` | 划词交互浮窗 | `floating.json` | 最小权限集：仅允许 QA 录音、追问与确认写回 |
| `annotate` | `src/pages/Annotate.tsx` | 全屏冻结标注画布 | `floating.json` | 最小权限集：仅接收快照图像并回传标注 PNG |

---

## 3. 核心运行态状态机与并发极速连说模型

### 3.1 主听写状态机与连说摘离（Rapid Back-to-Back FIFO）

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Starting: 按下听写/翻译热键
  Starting --> Idle: 权限/配置缺失 或 取消
  Starting --> Listening: 麦克风与缓冲消费器就绪
  Listening --> Processing: 再次按键 / 松开按键 / pending_stop
  Listening --> Idle: Esc 取消
  Processing --> Listening: 极速连说！新按键触发 detach_processing_for_rapid_next_session_state
  Processing --> Inserting: ASR Final + 本地纠错 + (短句直通 | LLM 润色) 完成，获取 FinalizeOrderGuard 队头锁
  Processing --> Idle: Esc 取消（仅限未进入 Inserting 前）
  Inserting --> Idle: AX直写 / 粘贴恢复 / 复制兜底 + 写入 History + 启动 8s 焦点编辑观测
```

### 3.2 一次完整听写与自学习闭环时序

```mermaid
sequenceDiagram
  autonumber
  actor User as 用户
  participant Target as 目标前台应用
  participant Coord as Coordinator (dictation.rs)
  participant LiveCB as LiveClipboard
  participant ASR as ActiveAsr (Cloud/Local)
  participant Polish as Polish (Prefix KV-Cache)
  participant Ins as Insertion + PostInsertLearner

  User->>Coord: 触发全局录音热键
  Coord->>Target: 记录前台 App 标识 + AX 焦点句柄 + 鼠标所在屏幕
  Coord->>LiveCB: 记录当前剪贴板 changeCount 基线指纹（绝不读取旧内容）
  Coord->>ASR: 启动 16kHz PCM 录音缓冲并建立流式/本地会话
  opt 录音期间用户主动复制参考内容或截图
    User->>LiveCB: Cmd+C 文本 或 Cmd+Shift+Ctrl+4 截图
    LiveCB-->>Coord: 文本本地脱敏挂载参考锚点 / 截图置位 has_captured_image 保护锁
  end
  User->>Coord: 结束录音（若上一句仍在 Processing 则后台摘离并发排队）
  Coord->>ASR: 发送尾帧并等待 rawTranscript
  Coord->>Coord: 内存缓存执行 PersonalTerms + CorrectionRules + Snippets 匹配
  alt Light 模式干净短句 (<=6字) 且无新复制文本
    Coord->>Coord: 命中 shortUtterance 极速直通旁路（0 云端耗时）
  else 需要云端润色 / 专家包 / 翻译
    Coord->>Polish: Byte-0 静态前缀 + 尾部动态上下文请求 LLM (45ms 节流预览)
    Polish-->>Coord: 返回润色文本 + cached_prompt_tokens 命中统计 + 格式确定性校验修复
  end
  Coord->>Ins: 获取 FinalizeOrderGuard 严格保序锁后执行上屏
  Ins->>Target: macOS AXSelectedText 直写读回校验 -> 失败则 NSPasteboard 快照粘贴恢复（新截图强制保留）
  Ins-->>Coord: 返回 Inserted / PasteSent / CopiedFallback，落盘 History & Usage
  Ins->>Target: 后台启动 8s PostInsertLearner 轻量轮询（跳过密码框），捕获用户原位微调生成 StyleMemory 候选
```

---

## 4. Rust 后端四层模块地图

```text
src-tauri/src/
├── [L0 契约底座层]（零业务状态，全仓共享数据结构与纯算法契约）
│   └── types.rs                       会话模型、StylePack/ExpertProfile、偏好结构、错误分类、格式校验纯函数
│
├── [L1 纯领域与基础设施叶子层]（严禁跨模块互调，仅依赖 types.rs）
│   ├── asr/                           统一识别抽象 ActiveAsr：volcengine.rs (含 morewater)、bailian.rs、whisper.rs、local/ (Qwen3-ASR C FFI & Foundry)
│   ├── polish.rs / llm_gemini.rs      OpenAI 兼容流式/非流式润色（双连接池、Prefix KV-Cache 对齐、缓存计量）与原生 Gemini 客户端
│   ├── personal_terms.rs / correction.rs 个人词库匹配与 {num} 参数化确定性纠错
│   ├── scene_recognition.rs / app_catalog.rs 本地确定性场景路由与 6 大类 46 款跨平台应用预设目录
│   ├── live_clipboard.rs              录音期新复制文本密钥脱敏锚定 & 新截图剪贴板保护侦测
│   ├── style_diff_learner.rs          零云端耗时 LCS 词牌差分归因器（词条替换 / 禁用套话 / 结构语气偏好）
│   ├── post_insert_learner.rs         上屏后 8 秒 macOS AX 焦点控件原位修订无感观测器（含密码框豁免与 Dice 相似度校验）
│   ├── network_doctor.rs              四轨网络/代理体检仪（IP_BOUND_IF 物理网卡探针、Fake-IP 侦测、双路竞速、TTFT/思考探针、P50/P90 瀑布）
│   ├── insertion.rs / unicode_keystroke.rs / windows_ime_*.rs 跨平台目标应用文本直写、多 UTI 剪贴板快照恢复与 Windows TSF IME 管道注入
│   ├── selection.rs                   划词捕获三级回退（macOS AX -> 剪贴板快照模拟复制 -> 悬停窗口离线 OCR）
│   ├── recorder.rs / audio_mute.rs    CPAL 16kHz 单声道采样、RMS 电平回调与录音期系统静音 RAII 守卫
│   ├── speech.rs / screenshot.rs      本机 MeloTTS (sherpa-onnx) + 火山 + 系统语音朗读；冻屏截图捕获
│   ├── assistant/                     多轮语音助手引擎（engine.rs、tools.rs、store.rs、memory.rs、skills.rs）
│   ├── hotkey.rs / combo_hotkey.rs / qa_hotkey.rs / global_hotkey_runtime.rs / shortcut_binding.rs 平台热键底层驱动
│   └── persistence.rs / permissions.rs 用户 JSON 写透缓存存储、系统钥匙串封装（含启动预热）、TCC 权限检查
│
├── [L2 协调编排层]（唯一允许组装 L1 叶子模块的编排中心）
│   ├── coordinator_state.rs           脱离 Tauri 与硬件的纯状态机转移函数（含连说摘离状态决策）
│   ├── coordinator.rs                 Coordinator 主结构、Inner 共享锁状态、胶囊/窗口事件广播与队列锁
│   └── coordinator/
│       ├── dictation.rs               主听写、翻译、短句旁路、专家格式校验、上屏与 8s 学习挂钩全链路编排
│       ├── qa.rs                      划词语音问答与改写回填状态编排
│       ├── assistant_panel.rs         多轮语音助手会话与录音输入编排
│       ├── hotkey_registry.rs         单线程 Condvar 事件驱动动作热键注册中心（管理 16 路动作快捷键）
│       ├── hotkey_actions.rs          输出长度 1–7 档、建议采纳、原文后悔药、粘贴上次结果等热键动作实现
│       ├── providers.rs               ASR / LLM 动态构建、连接性主动验证与额度/模型拉取
│       └── resources.rs               会话生命周期音频缓冲消费器与取消清理辅助
│
└── [L3 宿主启动与 IPC 门面层]
    ├── main.rs / lib.rs / cli.rs      进程入口、单实例锁、CLI 参数分发、托盘构建与窗口事件路由
    ├── commands.rs                    IPC 顶层聚合与 Doctor 状态汇总
    └── commands/                      按域拆分的 Tauri 命令集：providers.rs、workspace.rs、assistant_qa.rs、hotkeys.rs、system.rs
```

---

## 5. 关键性能与可靠性子系统设计

### 5.1 LLM Prefix KV-Cache Byte-0 对齐架构
传统实现把随每次按键变化的「当前前台 App 名称」拼在 `system_prompt` 开头，导致切换窗口时大模型服务端 Prefix KV-Cache 100% 失效。`polish.rs` 采用严格的**前静后动**内存布局：
- **Byte 0 静态前缀区**：内置模式 / 专家包角色卡（Role Card）、核心执行计划（`StylePackExecutionPlan`）、静态规则与 Few-shot 示例恒定位于最前部。
- **尾部动态上下文区**：个人热词提示、`StyleMemory` 偏好摘要、`ProjectContextCapsule`、`live_clipboard` 脱敏参考文本、当前前台 App 语境依次追加在末尾。
- **可观测收益**：流式/非流式响应实时解析 OpenAI/Ark `prompt_tokens_details.cached_tokens` 与 DeepSeek `prompt_cache_hit_tokens`，写入 `HistoryEntry` 与 `usage.json` 并在前端仪表盘透明呈现缓存命中率与节省金额。

### 5.2 零磁盘阻塞写透缓存（Write-Through RAM Stores）与双连接池
- **启动预热与写透缓存**：进程启动后台执行 `CredentialsVault::warm_cache()` 将钥匙串凭据封套载入进程内存；`DictionaryStore`、`CorrectionRuleStore`、`SnippetStore`、`StyleMemoryStore` 均采用 `Mutex<Option<CachedSnapshot>>` 读命中内存、写盘原子同步刷新缓存，消除每次按键录音时的同步文件 I/O。
- **双路由 HTTP 连接池复用**：`polish.rs` 按 `(timeout_secs, bypass_system_proxy)` 维护全局 `reqwest::Client` 连接池——国内直连端点（如火山 Ark / DeepSeek 直连白名单 / 本机回环）走 `no_proxy` 池，海外端点（OpenAI / Anthropic）走系统代理池，复用 TLS 会话消除重复握手。

### 5.3 跨平台插入与剪贴板无损恢复矩阵

| 平台与目标控件 | 首选路径 | 次选路径 | 兜底路径与数据安全保证 |
|---|---|---|---|
| **macOS 原生 Cocoa 控件**（TextEdit / 备忘录 / 原生输入框） | `AXSelectedText` 零剪贴板直写 + 立即读回 `AXValue` 长度与包含性校验 | `NSPasteboard` 全 pasteboardItems 多 UTI 快照 → `Cmd+V` → 异步恢复原快照 | 若录音期间检测到用户新截图（`has_captured_image`），强制跳过恢复以保留新截图；无焦点时置为 `CopiedFallback` |
| **macOS Electron / 浏览器 / IDE**（Cursor / VS Code / Chrome / 微信） | 自动识别或直写读回未生效后无缝切入多 UTI 快照粘贴路径 | 流式条件满足时可选用 `unicode_keystroke.rs` 逐段键入 | 插入进入物理发送瞬间锁定取消标志，杜绝“已粘贴上屏却弹出已取消”状态撕裂 |
| **Windows 10/11 任意应用**（含 x64 与 32 位应用） | 激活内置 TSF 输入法（`windows-ime/` x86+x64 双架构 DLL），经命名管道直接提交文本后恢复原输入法 | Unicode `SendInput` 键入模拟 | 剪贴板快照 + 用户配置的粘贴快捷键（如终端 `Ctrl+Shift+V`）或 `CopiedFallback` |

### 5.4 物理网卡绑定（`IP_BOUND_IF`）穿透透明 TUN 探针
当用户开启 Clash / Surge 增强模式（`redir-host` TUN）时，操作系统默认路由被指向 `utun*` 虚拟网卡，即使代码设置 `reqwest::ClientBuilder::no_proxy()` 仍会被内核路由层透明劫持。`network_doctor.rs` 在 macOS 上解析物理接口路由表（`netstat -rn -f inet` 中排除 `utun/tun/tap/ppp/ipsec/lo` 的硬件默认网关接口如 `en0`），调用 `setsockopt(IP_BOUND_IF)` 建立直绑物理网卡的 TCP 探测套接字，准确对比「真实物理直连 RTT」与「默认路由 RTT」，彻底消除透明代理假直连盲区。

---

## 6. 本地存储模型、凭据隔离与日志隐私边界

所有用户数据统一收纳在系统应用支持目录（macOS：`~/Library/Application Support/OpenLess/`；Windows：`%APPDATA%\OpenLess\`；Linux：`$XDG_DATA_HOME/OpenLess/`）：

| 存储域 | 磁盘相对路径 | 容量与安全策略 |
|---|---|---|
| **系统钥匙串凭据** | OS Keychain / Credential Manager (`service: com.openless.app`) | 存放所有 ASR / LLM API Key；旧版 `~/.openless/credentials.json` 仅作单向迁移并在成功后删除 |
| **核心偏好与历史** | `preferences.json`、`history.json`、`usage.json` | 历史按保留天数自动裁剪且硬上限 `200` 条；`usage.json` 仅计字数、秒数、Token 与缓存命中数 |
| **准确性资产** | `dictionary.json`（**严禁改名为 `vocab.json`**）、`vocab-presets.json`、`correction-rules.json`、`snippets.json` | 全部配备内存写透缓存，支持 JSON 导入导出 |
| **风格与自学习** | `style-packs.json`、`style-pack-assets/`、`style-memory.json` | ZIP 专家包解包静态资源受路径穿越校验保护；`style-memory.json` 仅保存经用户确认的偏好规则 |
| **独立语音助手** | `assistant/{sessions,skills}/`、`assistant/{persona,MEMORY,USER}.md` | 与听写历史完全隔离，支持按会话独立清理 |
| **本地模型缓存** | `models/qwen3-asr/`（macOS）、`models/foundry-local/`（Win）；内置朗读随包位于 `Resources/tts/melo-zh-en/` | 大体积二进制均排除在 Git 跟踪之外 |

---

## 7. 面向下一阶段「重大结构性升级」的架构审视与解耦路标

经过 Phase 0–4 的功能完备化与性能攻坚，Stype 已具备极高的业务厚度与稳定性（`540` 后端单测 + `67` 集成测试全绿）。在启动下一代**重大结构性升级**前，客观盘点当前代码库中因历史快速演进积累的**大文件耦合热点**与推荐解耦边界如下：

### 7.1 当前代码库体量热点分布（Top 10 文件实测行数）

| 排名 | 模块路径 | 当前行数 | 主要职责堆积现状 | 结构性升级优先级 |
|---|---|---|---|---|
| 1 | `src-tauri/src/types.rs` | `4,735` 行 | 集中了听写会话、偏好、8 类专家包格式校验、纠错、助手、QA、统计等全部结构体与纯函数 | **P0（按限界上下文拆分）** |
| 2 | `src-tauri/src/persistence.rs` | `4,497` 行 | 同时承载钥匙串、偏好迁移、历史、词库、风格包 ZIP 编解码、片段、风格记忆、用量等十余个 Store | **P0（按聚合根仓储拆分）** |
| 3 | `src-tauri/src/coordinator.rs` | `4,034` 行 | 承载 `Inner` 大锁结构、托盘同步、胶囊定位、窗口唤醒及大量协调辅助方法 | **P1（瘦身内核与事件总线化）** |
| 4 | `src-tauri/src/coordinator/dictation.rs` | `3,811` 行 | 单一主流程串联了采音、动态剪贴板、词库、片段、场景路由、短句旁路、LLM 润色、格式修复、插入与自学习 | **P0（重构为显式 Stage Pipeline）** |
| 5 | `src-tauri/src/polish.rs` | `3,584` 行 | 同时包含 Prompt 拼装、OpenAI/Ark/Codex 协议适配、SSE 解析、双连接池与错误分类 | **P1（Prompt 编译器与传输层分离）** |
| 6 | `src/pages/Settings.tsx` | `3,205` 行 | 单页承载通用、录音、ASR、LLM、代理体检、快捷键、数据备份、更新等全部设置表单 | **P1（按设置子域卡片组件化）** |
| 7 | `src-tauri/src/lib.rs` | `2,220` 行 | 承担插件挂载、`invoke_handler!` 全量注册、托盘菜单构建与窗口生命周期钩子 | **P2（抽出 `tray.rs` 与 `windows.rs`）** |
| 8 | `src/pages/AssistantHub.tsx` | `2,115` 行 | 集成多会话管理、技能编辑、记忆管理与模型用量看板 | **P2（按 Tab 子视图拆分）** |
| 9 | `src/pages/Style.tsx` | `2,054` 行 | 集成基础模式、专家角色卡编辑器、场景规则配置、`AppCatalog` 选择器与 ZIP 导入导出 | **P2（编辑器与规则面板分离）** |
| 10 | `src-tauri/src/commands.rs` | `1,883` 行 | 虽已拆出 `commands/{providers,workspace,assistant_qa,hotkeys,system}.rs`，顶层仍保留 Doctor 聚合与部分旧命令 | **P2（彻底清空顶层为纯 re-export）** |

### 7.2 推荐的四大结构性演进方向

1. **后端领域契约分层（`types.rs` → `src-tauri/src/domain/*`）**
   - 将 `types.rs` 拆解为 `domain/{session,preferences,style_pack,accuracy,scene,assistant,qa,telemetry,errors}.rs`；顶层 `types.rs` 保留 `pub use crate::domain::*;` 门面，确保 20+ 叶子模块无需一次性大爆炸改导入即可渐进迁移。
2. **听写编排管线化（`dictation.rs` → 可组合 Stage Pipeline）**
   - 定义显式的 `DictationContext` 与阶段特征（`CaptureTargetStage → AudioTranscribeStage → LocalAccuracyStage → SnippetAndSceneStage → LlmTransformStage → TargetInsertionStage → PostSessionAuditStage`），让每一阶段具备独立输入输出快照、超时预算与单测桩，彻底消除 3,800 行长函数分支嵌套。
3. **统一持久化仓储抽象（`persistence.rs` → `src-tauri/src/storage/*`）**
   - 提炼统一的泛型 `CachedJsonRepository<T>`（内置原子临时文件重命名落盘、版本迁移钩子与 `RwLock` 写透缓存），将历史、偏好、词典、专家包 ZIP、风格记忆拆分为独立高内聚文件。
4. **前端工作台与状态契约模块化（`src/features/*`）**
   - 将 `Settings.tsx`、`Style.tsx`、`AssistantHub.tsx` 拆分为按业务特性组织的子模块，并将 `src/lib/ipc.ts` 按领域拆分为与后端 `commands/*` 一一对应的强类型 Client 模块。

### 7.3 结构性大改期间严禁破坏的五条护栏（Hard Guardrails）

- **护栏 1（身份与数据兼容）**：保持 `com.openless.app` Bundle ID / Keychain Service 与 `OpenLess/{preferences,history,dictionary,style-packs,style-memory,snippets,correction-rules,usage}.json` 路径及旧字段 `#[serde(default)]` 反序列化兼容。
- **护栏 2（Windows 发布流水线四铁律）**：若触及打包配置，严禁合并 Windows NSIS/MSI 双轮构建、严禁移除 `light.exe -sice:ICE80`、严禁把 Windows 构建步从 `bash` 改为 `pwsh`（详见 [`AGENTS.md`](../../AGENTS.md)）。
- **护栏 3（macOS 系统集成铁律）**：修饰键监听必须坚持原生 `CGEventTap`（禁 `rdev`），听写链路严禁 `NSApp.activate`。
- **护栏 4（叶子隔离架构门禁）**：新增任何子模块不得破坏「叶子模块互不引用、仅依赖 `types`/`domain`」的单向无环依赖图。
- **护栏 5（静态契约脚本兼容）**：重构涉及文件路径调整时，同步核查 `openless-all/app/scripts/check-phase23-static-contracts.mjs` 中的路径与导出符号断言，保持自动化门禁 100% 绿灯。
