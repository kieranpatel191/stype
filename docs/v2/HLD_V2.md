# Stype 2.0「Liquid Mind」高层系统架构设计（HLD v2.0）

- **设计核心**：采用 **Cargo 微内核子工作空间（Sub-Crates Workspace）+ 门面无损委托（Strangler Fig Facade）+ SQLite WAL 双写镜像存储**，在不破坏任何现有 Tauri 窗口、权限、钥匙串与静态门禁的前提下，完成底层结构现代化与六大产品史诗落地。
- **关联文档**：[v2 总控中心](README.md) · [PRD v2 产品规格](PRD_V2.md) · [安全升级与防破坏手册](MIGRATION_AND_SAFETY_PLAYBOOK.md)

---

## 1. 总体架构演进图（新旧平滑融合拓扑）

为确保 `tauri dev`、`build-mac.sh`、Windows `release-tauri.yml` 以及独立无 DLL 测试套件 `src-tauri/backend-tests` **全程零中断工作**，`src-tauri/Cargo.toml` 保留顶层 `[package] name = "openless"`，同时开启 `[workspace]` 管理 `src-tauri/crates/*` 下的纯 Rust 高内聚核心引擎库：

```mermaid
flowchart TB
    subgraph Frontend["前端模块化工作台 (openless-all/app/src/)"]
      UI_CAP["Capsule.tsx + InlineCommandCard<br/>(🎙️表达轨 / ✦指令轨 / 呼吸滚动字幕)"]
      UI_XRAY["XRayDiffView + SessionTraceBadge<br/>(词级红绿对照 / 真值锁徽章 / 全链路流水线)"]
      UI_LEX["Vocab Import Wizard + AirGap Shield<br/>(搜狗.scel / Rime导入 / 隐私气隙配置)"]
    end

    subgraph HostShell["Tauri 2 兼容宿主与门面层 (src-tauri/src/)"]
      CMD["commands/{providers,workspace,assistant_qa,hotkeys,system}.rs"]
      COORD["coordinator/{dictation,qa,assistant_panel,hotkey_registry}.rs"]
      MCP_CLI["cli.rs + mcp_server.rs (--mcp-server stdio JSON-RPC)"]
      FACADE["兼容门面: types.rs / persistence.rs / recorder.rs / personal_terms.rs"]
    end

    subgraph MicroCrates["全新纯 Rust 微内核引擎群 (src-tauri/crates/* · 零 Tauri 依赖 · 秒级单测)"]
      C_DOM["stype-domain<br/>V2 追踪/真值锁/微指令/气隙领域契约"]
      C_STORE["stype-storage<br/>SQLite WAL + FTS5 全文检索 + JSON 无损双写同步"]
      C_LEX["stype-lexicon<br/>拼音/谐音自动机 + .scel/.dict.yaml 解析 + 代码符号雷达"]
      C_INTENT["stype-intent<br/>口语拆字纠偏 + 话尾微指令剥离 + Semantic Truth Lock"]
      C_AUDIO["stype-audio<br/>无锁预录 RingBuffer + 15s 温热控制器 + 24h 录音轮转黑匣子"]
    end

    Frontend <--> CMD
    CMD --> COORD
    MCP_CLI --> COORD
    COORD --> FACADE
    FACADE --> C_STORE
    FACADE --> C_LEX
    FACADE --> C_INTENT
    FACADE --> C_AUDIO
    C_STORE --> C_DOM
    C_LEX --> C_DOM
    C_INTENT --> C_DOM
    C_AUDIO --> C_DOM
```

---

## 2. 核心子 Crate 详细技术设计

### 2.1 `crates/stype-domain` —— 限界上下文纯契约层
承载所有无平台副作用的数据结构与领域契约，按模块拆分：
- `trace.rs`：`SessionTraceDag`、`PipelineStageSpan`（各阶段耗时与命中决策）、`SceneMatchExplanation`。
- `truth_lock.rs`：`TruthAnchor`（`Numeric`、`Negation`、`LockedTerm`）、`TruthLockAuditResult`、`DiffSegment`（`Equal` / `Inserted` / `Deleted`）。
- `inline_command.rs`：`SpokenMetaCommand`（`CharClarification` 拆字纠偏、`CaseFormat` 大小写/命名法、`TranslateTo` 顺嘴翻译、`FormatAs` 顺嘴清单/待办）。
- `air_gap.rs`：`PrivacyAirGapPolicy`、`AirGapDecision`（`CloudAllowed` vs `EnforcedLocalOnly { matched_app }`）。

### 2.2 `crates/stype-storage` —— SQLite WAL + FTS5 与 JSON 双轨无损引擎
- **技术选型**：`rusqlite`（启用 `bundled` + `fts5` 特性，静态编译内置最新 SQLite 源码，macOS / Windows / Linux 零外部动态库依赖）。
- **数据库文件**：`~/Library/Application Support/OpenLess/stype_v2.db`（开启 `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;`）。
- **核心表结构**：
  1. `schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)`
  2. `history_entries (id TEXT PRIMARY KEY, created_at_ms INTEGER NOT NULL, app_name TEXT, bundle_id TEXT, raw_transcript TEXT NOT NULL, final_text TEXT NOT NULL, payload_json TEXT NOT NULL)` + 虚拟表 **`history_fts USING fts5(raw_transcript, final_text, app_name)`**（支撑十万条历史毫秒级全文搜索）。
  3. `lexicon_terms (id TEXT PRIMARY KEY, term TEXT NOT NULL, pinyin_full TEXT NOT NULL, pinyin_initials TEXT NOT NULL, normalized_ascii TEXT NOT NULL, priority INTEGER NOT NULL, scope_json TEXT NOT NULL, payload_json TEXT NOT NULL)` + 索引 `idx_lexicon_pinyin`、`idx_lexicon_ascii`。
  4. `session_traces (session_id TEXT PRIMARY KEY, created_at_ms INTEGER NOT NULL, trace_json TEXT NOT NULL)`。
  5. `audio_recordings (session_id TEXT PRIMARY KEY, created_at_ms INTEGER NOT NULL, wav_rel_path TEXT NOT NULL, duration_ms INTEGER NOT NULL, sample_count INTEGER NOT NULL)`。
- **双向零风险兼容策略（Shadow Import + Dual-Write）**：
  - 进程启动时若 `stype_v2.db` 为空或版本落后，自动幂等导入现有 `history.json`、`dictionary.json`；
  - 对 `preferences.json`、`dictionary.json`、`style-packs.json` 保持**写透镜像同步**——既享受 SQLite 的毫秒级索引与批量导入事务性能，又保证任何时候即便用户换回 `v1.4.0` 二进制包，所有 JSON 文件依然是最新的！

### 2.3 `crates/stype-intent` —— 口语微指令解析器与 Semantic Truth Lock™
1. **口语顺嘴微指令引擎（`parse_and_apply_spoken_meta_commands`）**：
   - **第一阶段：汉字拆字与英文格式回溯纠偏（零延迟确定性执行）**
     - 内置高频同音易混字拆字映射字典与模式匹配：
       - 人称与常见拆字：`女字旁的她 -> 她`、`单人旁的他 -> 他`、`宝盖头的它 -> 它`、`弓长张 -> 张`、`立早章 -> 章`、`木子李 -> 李`、`双口吕 -> 吕`、`口天吴 -> 吴`、`言午许 -> 许`、`草头黄 -> 黄`、`三点水的清 -> 清`、`日青晴 -> 晴` 等 60+ 高频中文口述拆字习惯；
       - 英文格式微指令：`全大写(的) X`、`全小写(的) X`、`驼峰(写法)(的) X`。
     - 当识别到句中或句尾出现 `……<目标读音字>[，。、—\s]*(不对，是|是)?<拆字描述>` 时，自动向前在最近 `28` 个字符窗口内定位同音候选字并原地替换，同时将拆字说明短语从文本中无痕剪除！
   - **第二阶段：话尾任务意图剥离（Trailing Action Extraction）**
     - 识别句末尾缀微指令（如 `[，。、\s]*(帮我)?(把这段话|把上面)?翻译成(英文|英语|日文|日语|韩文|韩语|繁体中文)[。！!？?]*$`，或 `[，。、\s]*(帮我)?整理成(要点|待办清单|表格|正式邮件)[。！!？?]*$`）：
     - 自动剥离尾缀指令，仅保留前半段纯净正文，并向编排管线返回强类型 `OverrideDirective::Translate { target_lang }` 或 `OverrideDirective::StructureAs { preset }`！
2. **Semantic Truth Lock™（`audit_semantic_truth_lock`）与词级 Diff（`compute_word_diff`）**：
   - **真值归一化提取**：将中文数词与阿拉伯数字双向规范化（如 `七点半 -> 7:30`、`百分之十五 -> 15%`、`三百一十 -> 310`），提取所有数值 Token、否定极性词（`不要`、`禁止`、`绝不`、`不能`、`未`、`没有`、`除了`、`never`、`not`、`without`、`don't`）以及本次已命中的词库锁定专名。
   - **防篡改校验与自动修复**：检查 `finalText` 是否保留了全部数值锚点与专名，并核验否定词未被静默抹除；生成 `TruthLockReport`（含 `locked_entities`、`missing_numbers`、`negation_preserved`）及供前端渲染的紧凑 `DiffSegment` 数组。

### 2.4 `crates/stype-lexicon` —— 拼音音素匹配、多格式词库解析与代码符号雷达
1. **拼音与谐音归一化匹配器**：
   - 内置轻量高频汉字拼音表 + ASCII 音素骨架提取（辅音骨架与元音折叠，如 `cloud / klaud / claude -> kld`），对多音节专有名词（`>=2` 汉字或 `>=4` 字母）进行滑动窗口音素比对，仅在读音完全吻合或编辑距离极小且非普通高频词误伤时执行确定性替换。
2. **多格式词库导入器（`import_lexicon_bytes`）**：
   - **Rime `.dict.yaml`**：跳过 YAML 头部至 `...`，解析 `词条 \t 拼音 \t 权重` 行；
   - **搜狗细胞词库 `.scel`**：纯 Rust 解析 `0x40` Magic 头、`0x1540` 拼音表偏移与 `0x2628`（或动态偏移）UTF-16LE 同音词组块，无需任何外部 Python 工具直接秒解 `.scel` 二进制文件！
   - **CSV / TSV / 纯文本每行一词**：自动探测分隔符并映射为 `PersonalTerm` 结构。
3. **工作区代码符号雷达（`WorkspaceSymbolRadar`）**：
   - 在 macOS 上通过前台进程工作目录或最近打开项目根路径（带 `30s` 内存缓存与最大 `400` 个文件扫描预算，耗时 `<5ms`），提取源码文件名（`.rs/.ts/.tsx/.py/.go/.swift/.kt`）与驼峰/下划线标识符，作为当次会话动态 `contextual_hotwords` 注入 ASR 与润色提示尾部（保持 Byte-0 Prefix Cache 不失效！）。

### 2.5 `crates/stype-audio` —— 15s 连说温热缓冲与 24h 录音黑匣子
- **无锁预录环形缓冲区（`PreRollRingBuffer`）**：固定容量 `16,000 * 0.5s = 8,000` 个 `i16` 采样点，在连说温热期内持续滚动覆盖最近 `500ms` 音频；当新会话触发瞬间，立即将按键前 `350ms` 预录帧无损前置注入 `BufferingAudioConsumer`，彻底消灭首音节截断！
- **隐私合规温热控制器（`WarmStreamLease`）**：每次录音结束后，若开启温热模式（默认 `15s`），流转入静默待命计时；一旦超时且无新会话，立即释放底层 `cpal::Stream`，确保 macOS 屏幕顶部橙色麦克风隐私灯准时熄灭。
- **24h 滚动录音黑匣子（`AudioVault`）**：每次录音收尾时异步将 16kHz 单声道 PCM 编码为标准 WAV 写入 `recordings/<session_id>.wav`，并在 SQLite `audio_recordings` 登记，自动淘汰超过 24 小时或超出最近 50 条的旧音频文件；新增 IPC `retranscribe_history_entry(entry_id)` 支持从本地 WAV 重新跑当前所选 ASR + 润色全链路！

---

## 3. 协调管线 Stage 化与双轨交互集成

将原先 `dictation.rs` 的 `1,464` 行超长收尾流程，通过清晰的阶段快照收集器（`SessionTraceBuilder`）模块化编排：

1. **`Stage 1: Capture & Air-Gap Check`** —— 检查前台 App 是否命中 `PrivacyAirGapPolicy`；若命中，强制锁定 `AirGapEnforced` 离线路由并记录轨迹。
2. **`Stage 2: Audio & Vault Commit`** —— 收尾 ASR 流获取 `rawTranscript`，同时异步落盘 `recordings/<session_id>.wav` 救命黑匣子。
3. **`Stage 3: Inline Spoken Meta-Commands`** —— 执行拆字纠偏（“女字旁的她”）与话尾指令剥离（“翻译成英文” / “列成要点”）。
4. **`Stage 4: Deterministic Phonetic & Workspace Lexicon`** —— 执行个人词库（含拼音音素匹配）、工作区代码符号对齐、参数化纠错与常用片段检查。
5. **`Stage 5: Dual-Track Transform (`🎙️ Express` vs `✦ Command`)`** ——
   - 表达轨：按场景路由 / 话尾指令 / 专家包生成成稿；
   - 指令轨（`✦`）：若捕获到前台选区则执行「选区手术刀改写」，无选区则执行「光标级指令生成」，支持直接填入或弹出轻卡片预览。
6. **`Stage 6: Semantic Truth Lock & X-Ray Diff`** —— 校验数字/否定词/锁定专名完整性，计算词级 Diff 片段。
7. **`Stage 7: Focus-Safe Insertion & Trace Commit`** —— 校验目标焦点有效性（无焦点安全转入剪贴板暂存舱），执行 `AXSelectedText` 直写或多 UTI 粘贴恢复，按配置可选触发 `Auto-Enter`，最后将完整 `HistoryEntry` 与 `SessionTraceDag` 写入 `stype-storage`。
