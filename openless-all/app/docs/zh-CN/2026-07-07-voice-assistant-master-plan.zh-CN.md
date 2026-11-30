# Stype 语音助手（Assistant）总体实施方案

> 状态：已与用户完成 3 轮对齐，方案冻结。执行者：Codex 子 agent（分阶段移交），监督者：Claude。
> 阅读顺序：本文件 → [截图套件 handoff](2026-07-07-handoff-screenshot-suite.zh-CN.md)（工程惯例与坑）
> → [agent CLI 接口](agent-cli-interface.zh-CN.md)。

## 0. 一页概览

**目标**：在 Stype 内集成一个热键召唤的语音助手（对标豆包 App，交互要求更快更人性化）：
按热键说话 → 豆包模型流式回答（自动朗读可关）→ 可追问；闲置超时自动开新会话；
主窗口可回看/续聊历史会话；具备工具调用 + skill 调用能力（能动手：发文件、开网站、
开 app、经 CLI 操控 mchat/emeeting 等自研工具）；三层记忆 + 全自动上下文压缩。

**非目标（v1 明确不做）**：端到端实时语音（Realtime API，留 v2"通话模式"）、
多显示器细节、向量检索记忆、会话全文搜索（FTS，留 v2）、skill 市场/分发。

**基座决策**：不引任何 agent 框架（rig/LangChain/Vercel AI SDK 均已调研否决），
在现有 Rust 链路上自研微型 harness。净新增依赖目标 0~1 个 crate（允许
`eventsource-stream` 级别的微 crate，但现有 SSE 手解链路够用则不加）。
LLM 调用必须留在 Rust 侧（密钥不出 Keychain，前端永远拿不到 API key——铁律）。

## 1. 已对齐的产品决策（不要再改）

| 决策点 | 结论 |
|---|---|
| 会话策略 | reset-time：闲置超过 N 分钟（默认 5，可配 1min~永不）后召唤自动开新会话；短间隔再召唤=继续追问；浮窗内有"新会话"按钮可强制新开 |
| 窗口形态 | 独立助手浮窗（不抢焦点，风格与 qa 浮窗同源、稍大）+ 主窗口新增「助手」导航页 |
| 朗读 | 默认自动朗读回答，浮窗一键关；再按热键说话即打断朗读。默认本地 TTS，设置可切豆包云端流式 TTS |
| v1 交互增项 | Enter 把回答粘贴回召唤前聚焦的应用（复用现有插入链路）；浮窗支持键盘打字提问/追问 |
| 模型 | 助手独立模型设置 `assistant_model_id`（默认豆包 Seed 2.0 系列，见 §5-坑8；空=跟随全局）；压缩/摘要/起标题等杂活走辅助模型（flash 级，独立设置 `assistant_aux_model_id`，默认 doubao-seed-1.6-flash） |
| 权限边界 | 只有"数据出本机"（scp 发送）、委托本机 agent、skill 白名单外的 run_command 需要浮窗一行确认（Enter 允许/Esc 拒绝）；其余工具全放行 |
| skill | 手动/CLI 投喂 markdown 文件 + 主窗口管理 UI（列表/启用开关/内置编辑/新建模板/Finder 显示） |
| 快捷键 | 新增助手热键，设定统一放 设置→快捷键（用户铁则：所有快捷键一处设置；文案里不硬编码键名，用 HotkeyLine/⟦hotkey⟧ 哨兵渲染真实绑定） |

## 2. 架构（自研微型 harness）

```
热键(仿 qa_hotkey.rs) ──► 即按即录(复用 Recorder + 火山流式 ASR,仿 begin/end_qa_session)
        │
        ▼
AssistantEngine (新 src-tauri/src/assistant/ 模块)
  ├── prompt: 冻结快照 = persona.md + MEMORY.md + USER.md + skill 索引(仅名字/描述) + 工具 schema
  │            (会话开始时拼一次,会话中不变 → Ark 前缀缓存稳定命中)
  ├── loop:   复用 polish.rs 的 OpenAI-compatible SSE 链路(answer_chat_streaming 同源),
  │            加 tool_call 分支: 收到 tool_calls → 执行 → 结果 append 回 messages → 再请求,
  │            直到纯文本回答;每个 delta 经事件推给浮窗
  ├── tools:  工具注册表(见 §2.1),危险操作经"确认事件"往返浮窗
  ├── memory: memory 工具(add/replace/remove,§ 分隔条目,字符上限,后台单线程写盘)
  └── compact: token 超阈值(默认上下文 60%)→ 后台用辅助模型压缩中段(见 §2.2)
        │
        ▼
assistant:state 事件流 ──► 助手浮窗(录音/转写/思考/流式回答/工具过程/确认条)
会话落盘 ──► assistant/sessions/{uuid}.json + index.json
```

### 2.1 工具清单（v1 全量）

| 工具 | 实现 | 权限 |
|---|---|---|
| `open_url` | `open <url>`（url 校验 http/https） | 放行 |
| `open_app` | 复用现有 OpenApp 链路 | 放行 |
| `read_clipboard` / `set_clipboard` | 复用 arboard | 放行 |
| `insert_text` | 复用现有插入光标链路（也是 Enter 回贴的底层） | 放行 |
| `take_screenshot` | 复用 screenshot.rs（全屏→临时文件→路径给模型描述用途） | 放行 |
| `list_dir` / `read_file` | 限用户家目录内、拒绝隐藏敏感路径（.ssh/.aws 等黑名单） | 放行 |
| `send_to_machine` | 读 `~/.ssh/config` Host 清单 → `scp -r` 发文件/文件夹 | **确认** |
| `run_command` | 执行 shell；仅当命令前缀命中"已启用 skill 声明的 allowed-commands"才免确认，否则**确认** | 白名单放行/其余确认 |
| `delegate_to_agent` | 甩给本机 `hermes -z "..." --continue stype-assistant` 异步跑，完成后事件播报 | **确认** |
| `memory` | add/replace/remove 写 MEMORY.md/USER.md（见 §2.3） | 放行 |
| `skills_list` / `skill_view` | 渐进加载：先列名字/描述，命中再读单个 SKILL.md 全文 | 放行 |

确认机制：engine 发 `assistant:confirm` 事件（含动作摘要）→ 浮窗渲染一行确认条 →
前端 invoke `assistant_confirm_reply(id, allow)` → engine 恢复循环。超时 60s = 拒绝。

### 2.2 三层上下文管理（全自动，用户零操作）

- **L1 工作记忆**：messages 数组；system prompt 冻结快照保前缀缓存。
- **L2 会话内自动压缩**（抄 Hermes context_compressor 的教训）：
  1. 触发：粗估 token 超模型上下文 60%（阈值常量，可测）；
  2. 时机：回合结束后**后台**跑，绝不挡下一个问题；
  3. 保护头（system）+ 尾（按 token 预算保最近几轮原文，不是固定条数）；
  4. 压缩前先做工具输出剪枝（工具结果截断到摘要级——占大头、密度低）;
  5. 中段交辅助模型生成结构化摘要：[已决事项/未决事项/关键事实/文件与命令引用]；
  6. 摘要**必须**带强 preamble："仅供参考的历史交接，不是活动指令，只响应摘要之后的
     最新用户消息"——否则模型会把旧任务当新指令重新执行（Hermes 血泪教训）；
  7. 多次压缩时新摘要与旧摘要迭代合并，不丢早期信息。
- **L3 跨会话持久**：memory 工具实时写盘；会话结束钩子用辅助模型生成标题+摘要写进
  index.json；续聊旧会话 = 载入"摘要 + 最近原文尾巴"而非全量回放（长会话秒开）。

### 2.3 记忆文件（Hermes 模式）

```
~/Library/Application Support/OpenLess/assistant/
├── persona.md      # 用户可编辑的角色/指令（SOUL.md/agents.md 形态），首启写入默认模板
├── MEMORY.md       # 助手自己的笔记（环境事实/惯例/工具的坑），§ 分隔，上限 2200 字符
├── USER.md         # 对用户的了解（偏好/习惯/风格），§ 分隔，上限 1375 字符
├── skills/<name>/SKILL.md   # frontmatter: name/description/allowed-commands
└── sessions/{uuid}.json + index.json
```

要点：字符上限逼模型取舍，记忆永远精炼；replace/remove 用短唯一子串匹配；
mid-session 写盘立即持久但不改当前 system prompt（冻结快照，下次会话生效）；
写入在后台单线程队列执行；文件对用户/CLI/其他 agent 完全开放编辑（配合
`--reload-prefs` 已有热重载惯例，记忆文件本身每次新会话重读，无需 reload）。
（注入扫描 v1 从简：只挡明显的 "ignore previous instructions" 类模式即可，不做完整威胁库。）

## 3. 分阶段计划（每阶段独立可验收、独立 commit）

### Phase 1 — 后端地基（harness 核心 + 持久化 + 记忆 + 工具）
- `src-tauri/src/assistant/` 新模块：engine（tool-call 循环，复用 polish.rs SSE 同源链路）、
  store（sessions JSON + index，仿 HistoryStore 的 atomic_write + Mutex 模式）、
  memory（三文件读写 + memory 工具 + 冻结快照）、tools（注册表 + §2.1 全部工具 + 确认往返）、
  skills（frontmatter 解析 + list/view）。
- `types.rs` prefs 新字段（五件套惯例）：`assistant_hotkey`、`assistant_model_id`、
  `assistant_aux_model_id`、`assistant_auto_speak`、`assistant_reset_minutes`、
  `assistant_cloud_tts`。
- `commands.rs`：assistant_send（文字路）、assistant_confirm_reply、会话 CRUD、
  记忆/persona/skill 读写命令、set_assistant_*_hotkey/设置命令。
- **验收**：`cargo test --lib` 全绿（新增单测：store 读写/index 一致性、SSE tool_call
  分帧解析、memory 增删改+上限+子串匹配、skill frontmatter 解析、run_command 白名单
  判定、send_to_machine 的 ssh config Host 解析）；基线 419 个旧测试 0 挂。

### Phase 2 — 热键 + 浮窗（语音闭环）
- 新窗口三件套：`tauri.conf.json` windows 加 `assistant`（无边框/alwaysOnTop/不抢焦点，
  参数仿 qa 窗）+ **`capabilities/default.json` windows 数组加 `assistant`（漏了=IPC 全
  静默被拒，页面永远加载中——已踩过的坑）** + `main.tsx`/`App.tsx` 路由。
- 热键仿 `qa_hotkey.rs` 独立监听器；即按即录（复用 Recorder + 火山流式 ASR，
  仿 begin/end_qa_session 但落自己的 assistant session；**不要**复用 QA 的路由，避免
  重蹈"翻译边沿被 QA 抢走"的坑）。
- 浮窗 `src/pages/Assistant.tsx`：录音波形+实时转写 → 松手即发 → 思考骨架 → 流式
  Markdown 气泡（复用 qaMarkdown/StreamingAssistantBubble 模式）→ 工具过程行
  （🔧 执行 xxx…）→ 确认条 → 完成。Esc 分级取消（录音丢弃/生成停止/关窗）；
  Enter 回贴原应用；可打字追问；自动朗读（复用 read_aloud_text）+ 一键静音；
  reset-time 新会话逻辑 + "新会话"按钮。
- **验收**：真机热键全链路（合成键盘事件测不了 Carbon 热键——必须真按）；浏览器
  `?window=assistant` 假数据 + playwright 回归浮窗交互；旧测试全绿。

### Phase 3 — 主窗口「助手」页 + 设置（管理面）
- FloatingShell NAV 加 `assistant` 页：会话列表（标题/时间/摘要，点选回看，一键"续聊"
  唤起浮窗）、persona 编辑器、MEMORY/USER 查看与清理、skill 管理 UI（§1 决策）、
  模型两项设置、朗读/云 TTS/reset-time 设置。
- 设置→快捷键加助手热键行；i18n 5 语言全量（zh-CN 为源）+ `check:i18n-visible-copy` 绿。
- **验收**：npm build + i18n 门禁绿；会话回看/续聊/编辑 persona/skill 开关全链路手测。

### Phase 4 — 上下文压缩 + 辅助模型（§2.2 全量）
- 压缩器 + 触发阈值 + 后台执行 + 迭代合并；会话结束标题/摘要钩子；续聊载入摘要+尾巴。
- **验收**：单测（阈值触发/头尾保护/合并逻辑，用 mock LLM）；长会话实测压缩后回答
  仍连贯且不复读旧任务。

### Phase 5 — 本地工具联动落地（skill 实弹）
- `mchat` 瘦 CLI（**在 ~/mchat-project 仓库内新建**，node + tinode-sdk，认证/发送逻辑
  从 `agent/local-agent/local-agent-bot.cjs` 抽取，支持 `mchat send <联系人> "<文本>"` 和
  `mchat unread`，装到 /opt/homebrew/bin 或 ~/.local/bin）。
- 编写 `skills/mchat/SKILL.md`、`skills/emeeting/SKILL.md`（先审 emeeting 现有 CLI 面，
  按需包薄层）；实测"热键说'用 mchat 告诉 xx …'"端到端。
- 更新 `docs/zh-CN/agent-cli-interface.zh-CN.md`（助手的记忆/skill/会话文件均可被外部
  agent 编辑的说明）。
- **验收**：mchat 消息真实送达（看 bot/服务端确认，不轻信模型嘴上说"已发"——
  mchat 项目有过谎报教训）；skill 白名单免确认路径实测。

## 4. 工程铁则（Codex 必读，全部来自本仓库已踩的坑）

1. **沟通与文档用简体中文**；不覆盖英文文档，新中文文档进 `docs/zh-CN/`。
2. 安装验证流：`npm run build` → `cargo build --release --manifest-path src-tauri/Cargo.toml`
   → `npm run package:macos-local` → pkill -x Stype → rm -rf /Applications/Stype.app →
   cp 自 `src-tauri/target/release/local-bundle/macos/Stype.app` →
   `npm run check:installed-bundle`（要求 installedMatchesLocal=true）→ open。
   **build-mac.sh 是坏的（旧名 OpenLess.app），不要用。**
3. `SHERPA_ONNX_ARCHIVE_DIR` 已固定在 `app/.cargo/config.toml`，不要动。
4. 新窗口三件套缺一不可：tauri.conf.windows + **capabilities/default.json windows 白名单**
   + main.tsx/App.tsx 路由。
5. prefs 字段五件套：types.rs 字段 + Wire + Wire default + deserialize + Default impl/default fn。
6. `combo_hotkey::update_binding` 同键重注册 warn "Unable to register" 是**无害**的，勿当故障。
7. mousedown 里创建 input+autoFocus 会被浏览器默认聚焦转移 blur 掉：preventDefault +
   rAF focus（Annotate 的教训）。
8. **Seed 2.0 model ID 上线前必须核实**：设置页交付（Phase 3）前用真实凭据 curl 方舟
   确认当前准确 ID 再定默认值；拿不准就默认空（跟随全局）+ 设置页占位文案给建议值。
9. 前端永远不碰 API key；所有 LLM/scp/shell 在 Rust 侧执行。
10. 提交规范：每 Phase 至少一个主题化 commit；**只 commit 不 push**（gh 未登录）。
11. 测试基线：当前 `cargo test --lib` 419 过 0 挂 1 ignored；不许回退。
12. UI 遵循设计 token（tokens.css）与胶囊设计语言；大字≥40px 用英文（用户铁则）；
    悬停小提示；文案不硬编码快捷键。

## 5. 风险边界

- 全部提交仅在本机（gh 未登录）——每 Phase 结束提醒用户尽早 push。
- run_command 本质是给 LLM 受控 shell：白名单判定必须是"命令规范化后前缀匹配"
  （防 `mchat send; rm -rf` 这类拼接绕过——按 shell word 切分后逐词比对前缀）。
- 记忆文件进 system prompt 且跨会话常驻：写入做基础注入模式过滤（§2.3）。
- delegate_to_agent 依赖本机 hermes 在线，失败要显性报错不静默。

## 5.5 执行进度追踪（实时维护）

**2026-07-07 晚·三层调度架构轮（用户确认的架构,全部真机实测）**：
| 项 | commit | 实测证据 |
|---|---|---|
| 三层调度(问答/工具/agent委托)+web_search/web_fetch+引擎收敛+禁谎报 | 2068206 | "今天足球比赛"→自动搜→**真实赛事结果直接答**(无确认/无委托/搜狗后端);引擎必落盘回答不再卡死 |
| 搜索后端排查 | 8f7e59a→d8231ad | DDG 202/Bing 投毒假SERP/百度302 → **搜狗**真实结果(样本在 src-tauri/testdata/) |
| 主窗口确认UI+首页落对话tab | 7af0eec | 白名单外操作主窗口可确认;mchat等skill白名单**直接执行不确认**(SKILL.md已改直接发) |
| UI迭代(会话⋯菜单/流式折叠/圆形发送/置顶/多选批量删/导航提权/首页入口) | 6b72a31..9a1cc4d | 全部 cu 装机验证 |
遗留:mchat CLI tinode 连接(setNetworkProviders 对 new Tinode 未生效,报错已定位)/拖拽文件完整管线/助手谎报已由调度规则+收敛修复覆盖但需持续观察。测试基线 451。


| Phase | 状态 | commit | 验收结论 |
|---|---|---|---|
| Phase 1 后端地基 | ✅ 已完成 | 587b25d | 无沙箱全量 428 过 0 挂 1 ignored；助手 14 新测全绿；prefs 五件套规范；既有 4 文件改动精准无越界 |
| Phase 2 热键+浮窗 | ✅ 已完成+真机实测 | 11cedeb / 93647b6 / 3e78753 | **真实 Ark 端到端跑通**:CLI 唤起✓/简单问题直接答✓/open_url 真开 github✓/memory 真写 USER.md✓/delegate 确认拦截✓/自动朗读✓/浮窗 UI 完整(cu 截图)✓。dogfooding 修 2 问题(工具滥用+URL归一化)。435 测试过 |
| Phase 3 助手页+设置+skill UI | ✅ 完成(监督者接手,Codex额度耗尽) | ccd4de8 | 装机 cu 验证:导航项+助手页六区块+会话列表真实数据。5语言完整。模型页拉取列表就绪(用户点选 2.0) |
| Phase 4 上下文压缩+辅助模型 | ✅ 完成+真机实测 | 4812dc1 | AI标题/摘要真机生成("周末在家放松的四种方式")。dogfooding 修3问题(空tools被拒/aux默认flash未开通→跟随全局/session丢失优雅新建)。压缩4单测。440测试过 |
| Phase 5 mchat CLI + skill 实弹 | ✅ 核心完成+真机实测 | 80a04bc / mchat-project 6a62503 | **"能动手操作 mchat"链路真机跑通**:说"用 mchat 给 nega 发晚上好"→skill_view 读 SKILL.md→run_command 白名单放行→真实执行 mchat CLI dry-run(exit=0)→复述确认。dogfooding 修 skill 引导(原把 skill 当工具调)。遗留:真发需本机 tinode 连接调通(疑代理)+用户确认收件人 |

**用户升级要求（2026-07-07 深夜，覆盖此前保守假设）**：要真实可用的成品，不要 MVP；
授权用真实 key 做真实端到端测试；热键先绑一个默认值（明天用户再调冲突），但必须证明
全流程真实跑通。

**监督者据此调整的落地方案**：
- **真实测试路径**：凭据是 app 加密 chunk（命令行读不出明文），故真实 Ark 调用走 app
  内部。验收时补一个 `--assistant-ask "问题"` CLI 入口（single-instance argv 转发，仿
  现有 --toggle-qa）——既做可自动化断言的真实问答 smoke（绕过 Carbon 热键无法合成的
  限制），也是产品级功能（agent 可 CLI 唤起助手）。真实 smoke 断言：真实流式回答返回、
  open_url 等工具真实产生副作用（浏览器真打开）、memory 真实落盘、reset-time 真实建
  新会话 JSON。cu 截图证明浮窗真实渲染。
- **热键默认绑定**：改为预设一个默认值（拟 Cmd+Shift+A，A=Assistant），验收时若与现有
  热键实测冲突再换；用户明天真机调整。
- **Seed 2.0 model ID**：装机后通过 app 的 fetch_provider_models 拉用户账号下**真实可用
  模型列表**确认 2.0 的确切 endpoint id，把 assistant_model_id 默认设为真实的 2.0 id
  （拉不到 2.0 则默认空=跟随全局，并在报告说明用户需在方舟控制台开通）。
- 语音输入路（麦克风）无人值守无法真说话 → 复用已上线验证的 QA 语音链路（recorder +
  火山流式 ASR），可靠性由复用保证；真实 smoke 覆盖文字问答+工具+记忆+流式+朗读+回贴。

## 6. 监督与交接约定

- Codex 每完成一个 Phase：报告改动文件清单 + 测试输出 + 自测结论；监督者（Claude）
  审 diff、跑验收、装机验证后才移交下一 Phase。
- 任何与本方案冲突的实现取舍，停下来上报，不要自作主张改产品决策（§1 表格）。
