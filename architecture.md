# Stype 2.0「Liquid Mind」架构（速览入口）

> **渐进式披露提示**：本文为百行级高密度系统调用链速览。Stype 2.0 超级结构性重构完整蓝图请阅 **[Stype 2.0 总控中心 `docs/v2/README.md`](docs/v2/README.md)**（含 **[PRD v2](docs/v2/PRD_V2.md)**、**[HLD v2](docs/v2/HLD_V2.md)** 与 **[无损迁移守则](docs/v2/MIGRATION_AND_SAFETY_PLAYBOOK.md)**）；v1.4 基础系统蓝图请阅 **[HLD](docs/system/HLD.md)** 与 **[PRD](docs/system/PRD.md)**；全仓文档导航请阅 **[`docs/README.md`](docs/README.md)**。

2026-11-30 按当前工作树核对。Stype 是运行在菜单栏或系统托盘的语音输入工具。用户在目标应用保持光标，触发热键、说话并结束录音，Stype 将识别结果插回目标。划词问答、翻译、朗读、截图标注和语音助手各有独立入口。

源码根目录为 `openless-all/app/`。下文代码路径相对这个目录。产品名为 Stype，Rust crate 为 `openless`，bundle ID 和凭据服务名均为 `com.openless.app`。这些历史标识关系到已有用户的权限和数据。五处版本源为 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json`。

## 进程、窗口和接口

React 18、TypeScript 与 Vite 生成一套前端，Tauri 2 宿主加载为六个 WebView。Rust 管理热键、音频设备、系统权限、网络请求、当前会话和落盘数据。原生入口为 `src-tauri/src/main.rs` 与 `lib.rs`。后者注册命令和插件、构造 Coordinator、创建托盘并分派窗口事件。配置定义窗口和 WebView 的 CSP，命令权限声明位于 `src-tauri/capabilities/`。

| 窗口标识 | 使用场景 | 前端入口 |
|---|---|---|
| `main` | 概览、历史、词汇与纠错、风格、片段、风格记忆、翻译、朗读、截图、助手和设置 | `src/App.tsx`、`src/pages/` |
| `capsule` | 不抢焦点的录音反馈、识别预览、结果和片段操作 | `src/components/Capsule.tsx` |
| `panel` | 托盘快捷操作 | `src/pages/TrayPanel.tsx` |
| `qa` | 划词问答、改写预览和多轮回答 | `src/pages/QaPanel.tsx` |
| `assistant` | 助手语音或文字会话、工具进度、确认与输出 | `src/pages/Assistant.tsx` |
| `annotate` | 屏幕截图选区与标注 | `src/pages/Annotate.tsx` |

`src/main.tsx` 通过 URL 的 `window` 参数选择视图。页面经 `src/lib/ipc.ts` 调用 Tauri 命令，Rust 通过事件回传状态、音量与增量文本。前后端交换结构分别在 `src/lib/types.ts` 和 `src-tauri/src/types.rs`。浏览器开发模式有模拟数据，真实麦克风、权限和目标 App 插入需要 Tauri 进程。UI 状态入口在 `src/state/`，`src/pages/_atoms.tsx` 存放展示组件。文案资源为简中、繁中、英语、日语和韩语。仓库的 `openless-all/design_handoff_openless/` 保存设计参考。

外部工具可以用 `--toggle-dictation`、`--cancel-dictation`、`--toggle-qa`、`--toggle-assistant`、`--assistant-ask`、`--mcp-voice-reply` 和 `--reload-prefs` 调起主实例，也可以通过 `openless --mcp-server` 启动独立于单实例锁的内置 **Stype Voice MCP 标准 JSON-RPC 2.0 服务**（`src-tauri/src/mcp_server.rs`），供 Claude Code、Cursor 与 Antigravity 读取近期口述上下文、执行 SQLite FTS5 搜索、本地语音播报以及零触碰光标的免手 VAD 双向语音问答（`coordinator/mcp_voice.rs`）。`src-tauri/src/cli.rs` 解析参数，`lib.rs` 将首次启动与 single-instance 转发交给同一分发函数。修改运行中应用的偏好文件后，要触发热重载以刷新内存状态和监听器。

## 一次听写如何完成（Cargo 六包微内核与 7 阶流水线）

`src-tauri/Cargo.toml` 采用 Cargo Workspace 组织六大包：主宿主 `openless` 与五大纯领域内核 `crates/{stype-domain, stype-storage, stype-audio, stype-intent, stype-lexicon}`（`backend-tests` 独立隔离）。`coordinator.rs` 组织系统资源，`coordinator_state.rs` 保存可脱离 UI 测试的状态转换，`coordinator/dictation.rs` 编排实际工作，`coordinator/resources.rs` 管理会话与温热音频池资源。

1. **捕获目标并启动。** 监听器或 CLI 将请求交给 Coordinator。状态从 `Idle` 进入 `Starting`，记录会话 UUID、原前台应用和可获取的焦点目标。热键支持切换和按住说话。云识别所需配置或麦克风权限缺失时，应用显示错误并释放本次资源。启动期间提前松键或再次按键会设置 `pending_stop`，就绪后立即停止。
2. **采音、剪贴板锚定和识别。** `recorder.rs` 用 CPAL 生成 16 kHz 单声道 16 位 PCM，同时报告音量。开启录音期剪贴板参考时，`live_clipboard.rs` 仅记录启动基线指纹（旧剪贴板绝不上传），只捕获录音期间用户新按 `Cmd+C`/`Ctrl+C` 复制的文本，完成本地密钥脱敏并在胶囊提示关联状态。按所选提供商，音频经缓冲后送到 WebSocket、收齐后经 HTTP 上传，或交给本机引擎。录音就绪后按 `CapsuleMonitorPolicy` 在鼠标所在屏幕或主屏底部居中显示胶囊。结束录音进入 `Processing`；若前一句仍在后台润色，协调器通过 `detach_processing_for_rapid_next_session_state` 摘离旧会话并立即开启下一句录音，最终上屏由 `FinalizeOrderGuard` 严格保序（FIFO）。
3. **保留原文并处理。** 历史的 `rawTranscript` 在个人词条和纠错前复制。启用的词条可按应用匹配，`personal_terms.rs` 与 `correction.rs` 对工作副本处理。随后匹配常用片段，按配置直接插入或在胶囊等用户确认。普通路径读取当前风格包、翻译键状态和场景规则，决定本次输出方式。对于 Light 模式下干净无口癖的超短句（默认 `≤ 6` 字且未挂载新复制参考），可直接走短句直通旁路（`shortUtterance`）省去云端往返。
4. **生成最终文本与前缀缓存对齐。** 内置原文路径可在没有 LLM 时工作。带特定提示的自定义 Raw 包可使用 LLM。`polish.rs` 将静态角色、规则与示例固定在 `system_prompt` 的 Byte 0，将热词、跨会话风格记忆、`live_clipboard` 参考与当前前台应用语境追加在尾部，跨应用切换自动命中 LLM Prefix KV-Cache。调用失败由协调器处理回退并记录错误，避免识别所得文本丢失。经适用的最终纠错、文字转换和格式检查后得到 `finalText`。
5. **插入、液态变形确认与留证据。** 一次性写入进入 `Inserting` 后拒绝新的取消请求，避免发出粘贴和显示取消同时发生。满足条件的流式路径经滑窗纠偏器 `StreamingLookaheadCorrector`（`crates/stype-lexicon/src/streaming_corrector.rs`）实时归正个人词条与同音词并逐段送入光标，跳过整段重复插入。选区 `✦ AI` 改写、断网本机急救与防改错一键退回原话由三态变形胶囊 `coordinator/capsule_morph.rs` 与 `MorphDeck.tsx` 驱动。结束记录含原文、最终文本、插入结果、耗时、词条处理、风格包与场景快照，再回到 `Idle`。历史重用、重新润色以及恢复原文都可以从该记录开始。

### 风格、场景和输出顺序

`StylePack` 使用稳定的 ID。四个基础模式为 Raw、Light、Structured、Formal。八个内置专家包覆盖编程、网页设计、视效、产品需求、制片、社交回复、时尚美术和品牌运营。专家配置沿用同一个结构，`expertProfile` 可选，旧包可以读取。实际内置定义见 `src/lib/builtin-expert-style-packs.json` 和 `types.rs`。风格包 ZIP 的清单、示例与资源由 `persistence.rs` 读写。

`scene_recognition.rs` 根据前台应用、文本触发词、排除词、用户规则与启用的风格包确定候选。关闭、建议、自动三种模式分别控制是否参与选择；建议可以稍后采纳，自动应用只替换此次所用包。激活翻译时跳过场景路由。用于润色的前台应用语境可以独立提供，专家输出长度由用户设置及当次快捷键调整。个人表达偏好和近期上下文按路径选择，翻译和基础原文不会自动沿用普通润色的多轮上下文。

轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator` 组织专家通道、长度和必需标题，承载背景摘要并做结构校验，而非引入高延迟的完整自修复专家引擎。格式检查会记录缺失项；安全版 `format-only repair` 仅整理已有内容的标题等格式（不用空占位假装修复），结果随会话保存并在 `Result Card/History` 可观测。`app_catalog.rs` 内置六大跨平台应用分类预设并支持无触发词纯应用绑定路由及录音中按键单次临时跳过自动风格。`post_insert_learner.rs` 与 `style_diff_learner.rs` 支持上屏后 8 秒焦点控件无感编辑观测（自动跳过密码框）以及结果卡/历史页原位修订，本地零云端耗时提取词条替换、禁用套话或应用专属表达习惯，经用户一键确认后写入词库或 `StyleMemory`。诊断这类问题时依次查看会话的风格快照、风格记忆命中数、场景是否实际应用、输出长度和格式结果。

## 识别、模型和附属功能

| 功能 | 运行位置与依赖 | 实现入口 |
|---|---|---|
| 火山 / morewater ASR | 共用 SAUC 二进制 WebSocket 客户端。morewater 使用独立配置，默认地址为 `wss://api.morewater.vip/asr/v3/sauc/bigmodel` 和资源 `volc.seedasr.sauc.duration`。新式 API Key 和旧式认证头按配置选择。 | `asr/volcengine.rs`、`asr/frame.rs`、`commands.rs` |
| 百炼及 Whisper 兼容 ASR | 百炼走 DashScope 实时 WebSocket。Whisper 兼容提供商将录音编码成 WAV 后通过转写 HTTP 接口提交。 | `asr/bailian.rs`、`asr/whisper.rs`、`asr/wav.rs` |
| 本机 ASR | macOS 的 Qwen3-ASR 通过 C FFI 使用 Accelerate，`src-tauri/build.rs` 编译 `vendor/qwen-asr` 源码。Windows 分支使用 Foundry Local Whisper。模型管理支持下载、缓存与释放，运行时模型放在用户数据目录。 | `asr/local/`、`src/pages/LocalAsr.tsx` |
| 润色、翻译和 QA | 常规提供商走 OpenAI 兼容接口；另有 Gemini 原生请求、Codex OAuth 分支。按实现选择流式或一次性响应。 | `polish.rs`、`llm_gemini.rs`、`coordinator.rs` |
| 划词问答 | `selection.rs` 读取选区，macOS 优先用辅助功能。QA 面板维护本轮选区和多轮问答。改写由用户预览、确认后写回，目标失效时可保留到剪贴板。 | `coordinator/qa.rs`、`selection.rs`、`src/pages/QaPanel.tsx` |
| 语音助手 | 可从录音或文本开始，保存独立会话。助手引擎通过 OpenAI 兼容接口进行有限轮工具调用，图片请求需要已配置的视觉模型。技能、记忆、文件及系统工具有各自的存储与调用边界，文件发送、命令和委托按对应策略确认。 | `coordinator/assistant_panel.rs`、`assistant/{engine,tools,store,memory,skills}.rs` |
| 朗读 | 短文本发音与长文分段朗读各有路由。macOS 实现可用内置中英 MeloTTS / sherpa-onnx、按配置使用火山语音，或回退系统语音。 | `speech.rs`、`src/pages/ReadAloud.tsx` |
| 截图标注 | macOS 通过系统截屏生成图像，前端执行选区、标注并回传 PNG，后端写剪贴板或指定目录。冻屏方式需屏幕录制权限，目前捕获主屏。 | `screenshot.rs`、`src/pages/Annotate.tsx` |

本机识别只决定识别音频的处理位置。启用云 ASR 时，音频送到所选服务。启用模型润色、QA 或助手时，对应文本、所用上下文或选择的图像按请求发给模型。凭据通过 Rust 获取，WebView 通过 IPC 发起功能调用。

## 平台和插入结果

| 平台 | 热键、输入与权限 |
|---|---|
| macOS | Tauri 配置最低版本 12.0。修饰键监听走原生 CGEventTap。录音需麦克风权限，模拟粘贴和选区读取依赖辅助功能。原生 Cocoa 文本控件支持经 `AXSelectedText` 零剪贴板直写并立即读回 `AXValue` 校验；Electron/浏览器或校验未命中时走 `NSPasteboard` 多类型快照后向原目标发 Cmd+V 并异步无损恢复（录音期间新截取的截图自动强制保留）；流式输入在适用时用 Unicode 键事件。macOS 分支将成功写入标作 `Inserted`。 |
| Windows | 主链先为当前会话准备 TSF 输入法，向目标提交文本，最后恢复之前的输入配置。原生 DLL 的 x86/x64 工程在 `windows-ime/`，Rust 桥在 `windows_ime_*.rs`。允许非 TSF 回退时尝试 Unicode SendInput，随后可用剪贴板和配置的粘贴组合键。 |
| Linux | 有热键、剪贴板、凭据库及 XDG 路径的条件分支。Wayland 下可由桌面快捷键启动 CLI 再转给主实例。本快照所列产品发行记录针对 macOS arm64。 |

结果分为 `Inserted`、`PasteSent`、`CopiedFallback` 与 `Failed`。快捷键已发出不能证明第三方控件已接收。目标丢失时协调器按平台回退策略决定是否只复制。验证“输入到了哪里”需看目标应用内的文本。关键位置为 `insertion.rs`、`unicode_keystroke.rs` 和 `coordinator/dictation.rs`。

## 用户数据、凭据和诊断

`persistence.rs` 统一解析数据根目录。macOS 使用 `~/Library/Application Support/OpenLess/`，Windows 使用 `%APPDATA%\OpenLess\`，Linux 使用 `$XDG_DATA_HOME/OpenLess/`，未设置时使用 `~/.local/share/OpenLess/`。

| 数据 | 相对路径及行为 |
|---|---|
| 偏好、听写历史和用量 | `preferences.json`、`history.json`、`usage.json` 与嵌入式 **`stype_v2.db`（SQLite WAL + FTS5 双写镜像，含 `session_traces` 与 `audio_vault` 表）**。追加历史时按设定保留天数清理并最多保留 200 条 JSON 快照以维持 100% 向前向后无损兼容。 |
| 词条、替换和复用 | `dictionary.json`（支持搜狗 `.scel` / Rime `.dict.yaml` / CSV 批量导入导出、中英音素容错与前台 IDE 工作区符号雷达）、`vocab-presets.json`、`correction-rules.json`、`snippets.json`。现有词库使用文件名 `dictionary.json`。 |
| 风格 | `style-packs.json`、`style-pack-assets/`、`style-memory.json`。 |
| 助手 | `assistant/sessions/`、`assistant/skills/`、`assistant/persona.md`、`assistant/MEMORY.md`、`assistant/USER.md`。与听写历史分别维护。 |
| 模型与录音路径 | `models/qwen3-asr/` 或 Windows 的 `models/foundry-local/`。录音查询接口会查找 `recordings/<session-id>.wav`，只有实际存在的文件才能读取。 |

凭据由 `CredentialsVault` 写入系统凭据库并在进程启动后台预热内存缓存（`warm_cache`），兼容旧明文配置的一次性迁移，成功写入后移除旧文件；`DictionaryStore`、`CorrectionRuleStore`、`SnippetStore` 与 `StyleMemoryStore` 均采用写透内存缓存消除热路径同步磁盘解析。Codex OAuth 复用本机身份。听写历史和助手会话包含用户正文，诊断时优先使用插入状态、模型 ID、错误分类、耗时和字符数。默认 ASR / 润色日志应避免记录原文、响应正文和密钥。macOS 日志为 `~/Library/Logs/OpenLess/openless.log`，Windows 为 `%LOCALAPPDATA%\OpenLess\Logs\openless.log`。

首页 Doctor 从 `commands.rs::get_stype_doctor_status` 聚合状态；上屏速度与网络/代理智能体检仪由 `network_doctor.rs` 与 `src/components/SpeedDoctorPanel.tsx` 实现，执行系统代理/TUN/Fake-IP（`198.18.0.0/15`）检测、直连 vs 系统代理双路并发竞速、真实流式首字（TTFT）与推理思考 Token 探针，以及最近听写四段式 P50/P90 瀑布聚合，提供一键关闭隐式推理或复制代理分流规则等自愈动作。麦克风与辅助功能取系统检查，热键取监听器状态，历史与词库取实际读取结果。ASR 连接状态来自所选配置及最近会话；LLM 可调用状态需要匹配当前提供商和模型的主动验证结果。拉到模型清单、完成基础原文听写和验证模型响应分别是三种不同证据。目标插入状态取最近历史记录。

## 构建、发行与回归入口

前端从锁文件用 `npm ci` 恢复，`npm run build` 执行 TypeScript 检查并用 Vite 输出 `dist/`，Tauri 将该目录装入应用。开发模式用 `npm run tauri dev`。Rust 依赖由 `src-tauri/Cargo.lock` 固定。macOS 构建要求完整的 `src-tauri/vendor/qwen-asr/`。发行包内的本地朗读模型来自 `src-tauri/resources/tts/melo-zh-en/`，其中包含 `model.onnx`、词典、词表和 FST 文件。sherpa-onnx **静态库和语音模型是两份不同的依赖**；工程的 `.cargo/config.toml` 给静态库配置了原机器的缓存目录，换机需提供匹配目标的归档或使用该 crate 支持的下载方式。

macOS 构建脚本为 `scripts/build-mac.sh`，只构建可设置 `INSTALL=0`。本地 bundle 的制作、正式公证和稳定更新清单生成分别由 `package-macos-local-app.mjs`、`notarize-macos-release.sh` 和 `write-updater-manifest.mjs` 承担，均在 `scripts/` 下。Stype 的发行配置在 `.appops/stype.json`，采用独立官网及稳定更新源。构建脚本可注入发行渠道的更新地址，仓库默认配置仍列有上游更新源。2026-09-29 的项目记录给出了 1.3.22 macOS arm64 的公证、发布与哈希，2026-10-28 的升级记录沿用该版本。Windows 构建脚本及上游标签 CI 在仓库保留，Windows 分发还需 NSIS / WiX 和 x86、x64 两份 TSF DLL。

改动不同层时可以选用下列入口查证。

| 改动 | 验证入口 |
|---|---|
| 页面、类型和 IPC | `npm run build`，检查 Rust command 是否注册、TS 调用参数与 serde 字段是否一致。浏览器预览用于界面检查。 |
| 会话、模型路由、存储 | `cargo test --manifest-path src-tauri/Cargo.toml --lib` 支持按测试名称筛选。独立的 `src-tauri/backend-tests/` 可运行部分无窗口后端测试。 |
| 风格、场景、准确性和日志 | `npm run check:style-pack-archive-compat`、`npm run check:scene-recognition-router`、`npm run check:accuracy-eval` 和 `npm run check:privacy-logs`。用 `package.json` 查询其他专项脚本。 |
| 真机集成 | 在安装版检查权限和实际模型连接，然后在 TextEdit 等目标应用用麦克风完成听写，核对文字、历史与插入状态。Windows TSF 需要 Windows 目标机。 |
