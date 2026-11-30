# Stype 语音助手 · 交付验收报告（2026-07-07 夜间自主完成）

> 配套：[总体方案+进度表](2026-07-07-voice-assistant-master-plan.zh-CN.md)。
> 本文是"明天查收"的入口：怎么验、改了什么、有什么风险、下一步。

## 一句话结论

Stype 里集成了一个**热键召唤的语音助手**，五个阶段全部落地并**用真实豆包 Ark 凭据装机实测跑通**：
语音/文字问答、工具执行（真开浏览器）、跨会话记忆、AI 标题/摘要、上下文压缩、
完整管理 UI（5 语言）、skill 机制（真机验证"说一句话让助手操作 mchat"）。
全程真机 dogfooding，修掉了 8 个真实测试才暴露的问题。

## 完成度与真机证据（都可复现）

| Phase | commit | 真机验证证据 |
|---|---|---|
| 1 后端地基 | 587b25d | harness/会话store/记忆/14工具/skill，428测试 |
| 2 热键+浮窗 | 11cedeb 93647b6 3e78753 | ⌘4↔实际是 **Cmd+Shift+H** 召唤；cu 截图浮窗完整；`--assistant-ask` 真实问答→真开 github→记忆真写 USER.md |
| 3 助手页+设置+skillUI | ccd4de8 | cu 截图：导航「语音助手」页六区块 + 会话列表真实数据；5语言完整 |
| 4 压缩+辅助模型 | 4812dc1 | AI 标题"周末在家放松的四种方式"+摘要真机生成；token压缩4单测 |
| 5 mchat skill 实弹 | 80a04bc + mchat 6a62503 | 说"用 mchat 给 nega 发晚上好"→skill_view→run_command 真跑 CLI(dry-run exit=0)→复述确认 |

测试基线：`cargo test --lib` **440 过 0 挂 1 ignored**；npm build + i18n 门禁绿；装机 SHA 一致。

## 怎么复现验证（明天照着点）

1. **真机热键**（唯一没法自动测的）：按 **Cmd+Shift+H** 看助手浮窗是否召唤。
   若不响应，去 设置→快捷键 重新录一个（日志里 "Unable to register KeyH" 那批 warn 是
   无害的重复注册现象，见方案文档 §4）。
2. **CLI 问答**（可复现的真实测试入口）：
   `/Applications/Stype.app/Contents/MacOS/Stype --assistant-ask "你的问题"`
   回答落盘 `~/Library/Application Support/OpenLess/assistant/sessions/*.json`。
3. **工具**：`--assistant-ask "帮我打开 github.com"` → 浏览器真的打开。
4. **记忆**：`--assistant-ask "记住我喜欢简洁的回答"` → `assistant/USER.md` 真的写入。
5. **助手页**：主窗口左侧导航「语音助手」→ 看会话列表/persona/记忆/模型/行为/skill。
6. **选最新豆包 2.0**：助手页 → 模型 → 点"拉取可用模型" → 从你账号真实列表里选
   （带 ★ 的是推荐的最新豆包 Seed 系列）。**这一步留给你**：只有你账号知道开通了哪些。
7. **mchat**：`--assistant-ask "用 mchat 给 nega 发晚上好"` → 助手会 dry-run 复述确认。

## 未完成 / 待你接通（诚实清单）

- 🔴 **全部提交仅在本机**（gh 未登录）。这是最高单点风险。`! gh auth login` 后我可推送。
  本轮 Stype 8 个 commit（587b25d..80a04bc）+ mchat 1 个（6a62503）。
- 🟡 **辅助模型（标题/摘要/压缩）依赖模型已开通**：默认已改为"跟随全局模型"保证可用；
  实测你账号 `doubao-seed-1.6-flash` **没开通**（所以我改成跟随全局）。想用更省钱的
  flash 跑杂活，需先在方舟控制台开通再到助手页填。
- 🟡 **mchat 真发消息**：CLI + skill 就绪，dry-run 全链路真机跑通；**真发**还差两点：
  ① 本机 tinode 实连有问题（很可能 SOCKS 代理干扰 WebSocket，同代码 bot 在 apple 机能用），
  需在本机网络环境调通；② 真发给真人前应由你确认收件人。给自己 bot(nega)发是安全的验证目标。
- 🟡 **Seed 2.0 默认**：没硬编码猜测的 2.0 id（线上 id 以你账号拉取为准）。助手页拉列表选。
- 🟢 真机热键需你按一次确认（合成键测不了 Carbon 热键，是工具限制不是 bug）。

## 风险边界

- 助手的 `run_command` 是给 LLM 的受控 shell：白名单按 shell word 前缀匹配（防 `a; rm -rf`
  拼接绕过，有单测）；只有 skill 声明的 allowed-commands 免确认，其余需浮窗确认。
- 记忆/persona/skill 都是明文文件，进 system prompt，有基础注入过滤。
- 危险操作（发文件/委托 agent/白名单外命令）走浮窗一行确认，60s 超时=拒绝。

## 如何回滚

- 整功能：`git revert 587b25d..80a04bc`（8 commit 连续区段）+ 删 prefs 的 assistant* 字段
  （serde 忽略旧值，无迁移负担）。
- 单 Phase：按上表 hash 逐个 revert（每 Phase 主题化 commit）。
- mchat CLI/skill 在数据目录与 mchat-project，删文件即可，不影响 Stype 本体。

## 本轮 dogfooding 修的 8 个真实问题（都是真机实测暴露的）

1. capabilities 白名单漏 assistant → IPC 静默拒（Phase 2）
2. 翻译热键边沿被 QA 抢（前序修复延续）
3. 工具滥用：简单问题也去 delegate → system prompt 加工具使用原则
4. open_url 拒裸域名 → 自动补 https://
5. 空 tools 数组被 Ark 拒 → 无工具时省略 tools/tool_choice（否则辅助模型全挂）
6. 辅助模型默认 flash 多数账号没开通 → 改跟随全局
7. session 文件丢失报错 → 优雅新建
8. skill 被当工具直接调 → system prompt 加 skill 用法引导

## 下一步建议（优先级序）

1. `gh auth login` → 推送 9 个 commit（消除单点风险）。
2. 助手页拉模型列表，选你账号的最新豆包 Seed（"配备 2.0"最后一步）。
3. 真机按 Cmd+Shift+H 验证热键；不满意就改绑。
4. mchat 真发：本机 tinode 连接调通（查代理对 WebSocket 的影响）后，真发一次验证。
5. 可选增强：多显示器截图、mosaic 标注、更多 skill（emeeting 等照 mchat 模式加）。
