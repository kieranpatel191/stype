# 划词问答升级：选区感知快捷动作 + 关联词下钻（2026-07-06）

吸收来源：Codex Terms（QuillCodexTerms，划词→浮窗解释的 macOS 学习工具）。
只吸收机制，视觉与交互按 Stype Soft Current 语言重做。

## 吸收对照

- 解释层级六档 tabs → 收敛为回答后的追问 chips（再简单点/再专业点/举个例子）
- `[[term]]` 关联词 → 回答中可点击下钻（虚线词），面包屑「选区 › 词1 › 词2」可回跳
- TL;DR 常驻 → 解释类回答第一行 `TL;DR:` 前缀，独立浅底块常驻在气泡顶部
- 术语缓存 → localStorage 词解释缓存（上限 100），命中出「缓存 · 未花费」本地气泡
- OCR 取词 → 不做（要屏幕录制权限，与本地优先气质冲突）

## 新增（Codex Terms 没有的）

- 快捷动作条：不方便说话时点 chip 即问。选区感知排序（本地规则，不调 LLM）：
  术语→解释优先 / 长文→总结优先 / 外语→翻译优先 / 代码→解释这段代码
- `<<format>>` 指令分隔约定：chip 指令 = 给人看的短问题 + 分隔符 + 给模型的格式要求；
  气泡只渲染前半段（stripFormatDirectives），后半段照发 LLM
- 前情折叠：超过 6 条消息旧轮次收成一条「前情 N 轮」分隔线
- 选区引用超长折叠可展开；assistant 气泡悬停出复制按钮

## 链路

- 后端：`qa_submit_text_question` 命令 → `Coordinator::submit_qa_text_question`
  （仅 Idle 接受）→ `run_qa_question_turn`（从 end_qa_session 抽出的共享后半程，
  语音/文字两路共用，事件流、改写预览、qa_save_history 行为完全一致）
- 打开面板即抓一次选区（open_qa_panel），随 idle 事件下发 selection_preview；
  录音路径仍按轮重抓，抓空回落
- 改写 chip 指令含「改写」关键词，自然触发既有 rewrite preview → 替换选区按钮
