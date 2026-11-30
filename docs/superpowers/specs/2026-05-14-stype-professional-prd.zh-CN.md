# Stype 专业 PRD

**日期:** 2026-05-14  
**状态:** 待执行草稿  
**基座:** OpenLess beta / Tauri 2 / Rust / React / TypeScript  
**产品名:** Stype  

## 1. 一句话定义

Stype 是一款面向中文、英文和专业术语混合输入场景的本地优先语音输入工具：它不只把声音转成文字，还会记住用户自己的发音习惯、常用词、应用场景和修改偏好，让每一次语音输入都更快、更准、更像用户本人。

## 2. 背景与判断

OpenLess 已经具备可作为 Stype 基座的核心能力：

- Tauri 桌面外壳与 Rust 协调器。
- 多 ASR/LLM Provider。
- 本地 Qwen ASR 子模块。
- 词汇、Correction Rule、Style Pack、History、QA 面板。
- 可选 streaming insert。
- 前台应用名称捕获。

但如果目标是“比 Typeless 更人性化、更好用”，不能只堆功能。Stype 第一阶段必须解决三个真实痛点：

- 用户经常说不准的常用词，系统应该越用越懂。
- 用户需要知道系统为什么改了文字，不能感到被黑箱接管。
- 用户第一次启动到第一次成功输入之间，不能被 Provider、API Key、ASR、LLM 等工程术语劝退。

## 3. 产品定位

### 3.1 目标用户

第一阶段聚焦以下人群：

- 中文为主、夹杂英文术语的知识工作者。
- 开发者、AI 工作者、产品经理、内容创作者。
- 高频使用 Cursor、ChatGPT、微信、飞书、邮件、Notion、文档编辑器的人。
- 对隐私和可控性敏感，愿意选择 local-first 工具的人。

### 3.2 非目标用户

第一阶段不追求覆盖：

- 完全无配置、云端账号体系驱动的大众语音输入。
- 团队级共享词库和企业管理后台。
- 会议转写、字幕、播客剪辑等长音频工作流。
- 全平台同步和移动端输入法。

### 3.3 差异化

Stype 不以“开源版 Typeless”定位，而以“更懂个人表达习惯的本地语音输入层”定位。

核心差异：

- **个人准确词库:** 记住用户的真实说法、误识别结果和正确写法。
- **应用语境:** 在 Cursor、微信、邮件、文档里使用不同的术语和语气规则。
- **可解释修正:** 告诉用户本次按哪些习惯修正了文字。
- **本地优先:** 学习、历史、词库默认在本机，敏感信息不进入云同步。
- **可退出:** 每一次学习建议都必须允许忽略、撤销或只在当前应用生效。

## 4. 成功标准

### 4.1 第一阶段成功标准

在不大改架构的前提下，完成一个可验证的 Stype v0.1 foundation：

- 用户可以维护“我的常用说法”，包含正确写法、可能的读法、常见误识别、适用应用和优先级。
- 一次普通 dictation 能在最终文本插入前应用个人准确词库。
- History 能记录原始识别、最终文本、个人词库命中数和基础延迟数据。
- Capsule 或 History 能用低打扰方式提示“按你的习惯修正了 N 处”。
- 旧的 OpenLess 词库数据可以继续读取，不因新增字段损坏。
- streaming insert 默认不承诺同等修正能力，产品文案和实现都显性标注。

### 4.2 指标

- 10 个个人高频词中，至少 8 个能在一次性 dictation 路径中被正确修正。
- 新增字段对旧 JSON 数据兼容。
- 对 20 条历史输入样本计算延迟时，能区分音频时长与真实处理耗时。
- 新用户在无专业术语解释压力下完成第一次试说、插入、看到修正反馈。

## 5. 用户故事

### 5.1 个人常用词

作为开发者，我经常把 “Codex” 读成 “code x” 或 “扣得克斯”。我希望 Stype 记住这几个说法都应该写作 `Codex`，下次不用手动改。

验收：

- 我能添加正确写法 `Codex`。
- 我能添加可能说法 `code x`、`扣得克斯`。
- 我能添加常见误识别 `代码克斯`。
- 下次说出相近内容时，最终文本写作 `Codex`。

### 5.2 应用范围

作为用户，我希望 “PRD” 在 Cursor 和 Notion 里保持英文缩写，但在微信里可以按我的生活表达方式处理。

验收：

- 词条可以选择全部应用或指定应用。
- 当前应用不匹配时，词条不强行生效。
- History 能记录本次前台应用身份。

### 5.3 可解释修正

作为不懂技术的新用户，我不想研究规则语法。我只想知道 Stype 这次帮我修正了什么。

验收：

- Dictation 完成后，Capsule 或 History 显示“按你的习惯修正 1 处”。
- History 详情可以看到原始识别和最终文本。
- 用户能关闭某条词条或不再提醒。

### 5.4 学习建议

作为高频用户，我希望 Stype 从我的手动修改中发现常见错误，但不要擅自替我学习。

验收：

- Stype 可以基于 raw/final 差异提出建议。
- 建议必须由用户确认后才进入词库。
- 用户可以选择“只在此应用记住”。

### 5.5 速度信任

作为重度输入用户，我关心的是从说完到文字出现的真实等待时间，而不是音频长度。

验收：

- History/Overview 不再把音频时长误称为平均延迟。
- 系统记录 ASR、修正、LLM、插入等阶段耗时。
- UI 可以展示真实完成耗时或暂不展示，不展示时不能误导。

## 6. 第一阶段功能范围

### 6.1 必做

- Stype PRD 与执行计划文档。
- `DictationLatency` 数据结构与可选历史字段。
- 个人准确词条数据模型扩展。
- 旧词条兼容读取。
- 个人词条解析器。
- one-shot dictation 路径集成个人修正。
- History 记录词条命中数。
- Vocab 页面最小可用编辑能力。
- History 详情或 Capsule 最小反馈。

### 6.2 可延后

- 团队词库、云同步、账号体系。
- 复杂 App Profile 管理后台。
- 自动学习无需确认。
- style marketplace。
- streaming insert 完整修正链路。
- 全量品牌重命名、bundle id 改名、钥匙串服务迁移。
- Windows TSF/IME 相关体验。

## 7. 信息架构

### 7.1 词条模型

最小字段：

- `phrase`: 正确写法。
- `pronunciation_aliases`: 用户可能的读法。
- `wrong_transcripts`: 常见误识别文本。
- `app_matchers`: 生效应用。
- `priority`: `normal` 或 `high`。
- `enabled`: 是否启用。

兼容原则：

- 现有旧词条没有新增字段时，默认空数组、`normal`、启用状态沿用旧值。
- 新字段不得破坏现有 `DictionaryStore`。

### 7.2 延迟模型

建议字段：

- `asr_ready_ms`
- `asr_final_ms`
- `correction_ms`
- `llm_first_token_ms`
- `llm_done_ms`
- `insert_done_ms`
- `total_ms`

兼容原则：

- `latency` 是 optional。
- 旧历史记录无 `latency` 时 UI 显示 “暂无真实延迟数据” 或完全不展示。
- 不再用 `durationMs` 表示平均延迟。

### 7.3 应用身份

第一阶段不做完整 App Profile，只做更可靠的身份记录：

- `app_name`
- `app_bundle_id`
- `window_title` 可选

后续 App Profile 再基于这些字段做规则。

## 8. 核心流程

```mermaid
flowchart TD
  A["用户按快捷键开始说话"] --> B["录音和 ASR"]
  B --> C["得到 raw transcript"]
  C --> D["个人准确词库解析"]
  D --> E["Correction Rules"]
  E --> F["LLM polish / style"]
  F --> G["插入目标应用"]
  G --> H["History 记录 raw/final/latency/app"]
  H --> I["显示低打扰反馈"]
  H --> J["可选学习建议"]
```

## 9. 交互原则

- 不把用户带进工程术语里。界面说“我的常用说法”，不说 “ASR hotwords”。
- 不默认打开复杂表单。优先从 History 的真实修改中生成建议。
- 不黑箱学习。所有学习都需要确认。
- 不把每次修正做成弹窗。Capsule 只做轻量反馈，History 才放细节。
- 不让高级设置挡住首次成功输入。

## 10. 技术边界

### 10.1 使用现有能力

- 继续使用 `DictionaryStore` 和 `CorrectionRuleStore`。
- 继续使用现有 dictation coordinator。
- 继续使用 History 作为事实来源。
- 继续复用 Vocab 页面，不新建大型设置系统。

### 10.2 不做的架构变化

- 第一阶段不迁移数据库。
- 第一阶段不改 bundle id。
- 第一阶段不重写 Provider 抽象。
- 第一阶段不把 streaming insert 作为默认主路径。

## 11. 风险

### 11.1 误修正风险

风险：用户说普通词时被强行改成专业词。

约束：

- 高优先级词条数量要有限。
- app scope 优先于全局生效。
- History 必须能解释命中。
- 用户能快速禁用词条。

### 11.2 延迟增加

风险：词库解析和修正链路增加等待。

约束：

- 个人词条解析必须是确定性本地逻辑。
- 不为个人词条单独调用 LLM。
- 记录 correction 阶段耗时。

### 11.3 数据兼容

风险：旧 OpenLess 词库或历史记录读取失败。

约束：

- 新字段全部提供 serde default。
- 添加旧 JSON 兼容测试。

### 11.4 产品名迁移

风险：直接把工程名从 OpenLess 改成 Stype，影响 bundle id、数据目录、钥匙串、权限、自动更新。

约束：

- 第一阶段只在 PRD、UI 文案和路线图中使用 Stype。
- 工程级 rename 单独作为迁移计划执行。

## 12. 发布切片

### Stype v0.1 Foundation

- 个人准确词库。
- 延迟数据。
- one-shot 修正。
- 低打扰反馈。
- 旧数据兼容。

### Stype v0.2 Context

- App Profile v0。
- 应用场景默认模板。
- 选择文本语音改写 preview。

### Stype v0.3 Onboarding

- 新手试说流程。
- 权限解释。
- 个人词库引导。
- 本地优先隐私说明。

## 13. 第一阶段验收清单

- [x] 旧词库 JSON 可以读取。
- [x] 新词条可保存 aliases、wrong transcripts、app scope。
- [ ] one-shot dictation 能修正常见误识别。代码链路和纯函数测试已通过，仍需真实麦克风口述验收。
- [x] streaming insert 不被误标为完整修正路径。代码注释、计划文档和设置页文案已显性标注边界。
- [x] History 显示 raw/final/app/latency/correction count。
- [x] Overview 不再把 audio duration 当 latency。
- [x] 用户能禁用或删除误触发词条。
- [x] 文档明确 Stype 与 OpenLess 的关系。

当前结论：Stype v0.1 foundation 的工程链路已基本完成；发布前唯一不能自动代替的验收项是真实麦克风口述验证。
