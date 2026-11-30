# Stype 语音助手 — 2026-07-08 全量交接文档

> 本文档为**接手/压缩上下文后无痛继续**而写。所有"已完成/测试/状态"均基于真实命令核实（见文末「核实方法」）。
> 不覆盖团队既有英文规范（PRD/HLD 等保持不变），本文为**新增中文交接文档**。

## 0. 一句话现状

语音助手（内置于 Stype，Tauri 2 + Rust + React/TS）本轮从"问答型"升级为**三层调度 + 联网看图 + 双模型 + 用量统计**的完整助手。
**本机 = 最新可用版；全部提交已推送远端。**

- **分支**：`codex/stype-personal-accuracy-foundation`
- **HEAD**：`00814d1`（= 远端 `origin/codex/stype-personal-accuracy-foundation`，已同步）
- **测试**：`cargo test --lib` → **490 passed / 0 failed / 1 ignored**
- **工作树**：干净（0 未提交）
- **本机装机**：`installedMatchesLocal=true`（`/Applications/Stype.app` = 最新代码）

---

## 1. 本轮已完成（按 commit，真实哈希）

今日（2026-07-07 晚 → 07-08）提交，从旧到新：

| commit | 内容 |
|---|---|
| `7af0eec` | 主窗口对话加工具确认 UI + 首页入口落对话 tab |
| `9a1cc4d` | 导航提权到首页下第二位 + 首页快捷入口 + 会话多选批量删除 |
| `11a3c08` | 语音助手主窗口页（对话/设置分离）+ 流式折叠 + 圆形发送 |
| `6532d50` | 快速/专家升级为**双模型切换**（设置可自定义） |
| `7ebf36f` | **第三方模型源接入**（OpenAI-compatible）+ delegate 同步带结果 |
| `e37965c` | **write_file 工具** + 委托后端改 codex CLI + 视觉读图管线骨架 |
| `44dc4a7` | 工具参数宽松解析 + 被拒后禁谎称在处理 |
| `6c205ed` | 热键召唤**直达主窗口助手页**（不再弹浮窗） |
| `6f4eac1` | 打开面板即执行 reset-time 判定（超时=新对话，不显示旧会话） |
| `0306386` | 助手设置 tab 加「召唤快捷键」录制行 |
| `57bd042` | 用户实机快捷键配置**固化为出厂默认** |
| `5c6099e` | 助手热键**按住式/切换式双模式**（默认按住） |
| `e3c3d02` | 读图入口拿真实路径（原生对话框 + 原生拖放） |
| `2b4a505` | 拖放监听改**窗口通道**（修拖图无反应） |
| `10d9ec6` | 拖放去掉落点命中判定，整窗接受 |
| `f769d63` | 视觉附图自动压缩（sips 1600px JPEG）+ 4xx 响应体日志 |
| `265311c` | 带图消息**自动路由视觉模型**（无视快速/专家开关） |
| `82f3b77` | 视觉图片**一律归一化为 JPEG**（修拖入 PNG 模型静默看不到） |
| `77acdc5` | **用量花费统计**（token→估算价格，不含余额） |
| `00814d1` | **区域截图消除黑屏闪** + 用量统计收尾（= HEAD） |

### 能力总览
- **三层调度**：①直接答/联网搜索 ②本机工具（开网页/截图/剪贴板/读写文件/mchat）③委托 codex 做复杂任务（如 PPT）
- **联网看图**：拖图/+号选图/截屏 → 自动归一化 JPEG + 压缩 → 多模态请求；带图自动切视觉模型
- **模型**：快速/专家双模型可自定义；第三方 OpenAI-compatible 源（API 地址 + Keychain 存 Key）
- **交互**：热键直达主窗口、按住/切换式、快捷键出厂默认固化
- **用量统计**：捕获 Ark usage(token) → 估算花费（LLM 0.8/8 元每百万，ASR 1 元/小时，TTS 本地免费）

---

## 2. 真实文件路径（关键实现位置）

工作目录：`~/Documents/New project/openless/openless-all/app`

| 功能 | 文件 |
|---|---|
| 助手引擎（流式/工具循环/usage 捕获/多模态 content/模型路由） | `src-tauri/src/assistant/engine.rs` |
| 会话存储（AssistantMessage，含 images/usage 字段） | `src-tauri/src/assistant/store.rs` |
| 工具集（web_search/web_fetch/write_file/open_url/take_screenshot/delegate_to_agent 等） | `src-tauri/src/assistant/tools.rs` |
| system prompt / 三层调度规则 | `src-tauri/src/assistant/memory.rs` |
| 图片归一化 JPEG（sips） | `src-tauri/src/assistant/engine.rs`（`prepare_assistant_image_*`） |
| 命令层（get_usage_summary/reset_usage/set_assistant_* 等） | `src-tauri/src/commands.rs` |
| 截图（区域=冻屏蒙层/全屏/标注窗） | `src-tauri/src/screenshot.rs` + `src-tauri/src/lib.rs`（`show_annotate_window`） |
| 区域截图黑闪修复（等冻屏图画好再显示遮罩窗） | `src-tauri/src/lib.rs` + `src-tauri/src/coordinator.rs`（ScreenshotArea 分支 ~2255） |
| 助手主窗口 UI（对话/设置分离、模型面板、召唤快捷键、用量面板） | `src/pages/AssistantHub.tsx` |
| ipc 封装 | `src/lib/ipc.ts` |
| i18n（zh-CN 为源，另 zh-TW/en/ja/ko） | `src/i18n/*.ts` |
| 前端重嵌标记（纯前端改动需 +1） | `src-tauri/src/lib.rs` 顶部 `build-marker` |
| mchat CLI（裸 WebSocket 直连 Tinode，非 tinode-sdk） | `~/mchat-project/agent/mchat-cli.cjs` |
| ppt skill（原生优先，复杂委托 codex） | `~/Library/Application Support/OpenLess/assistant/skills/ppt/SKILL.md` |

---

## 3. 如何验证（真实命令）

```bash
cd "~/Documents/New project/openless/openless-all/app"

# 后端测试（应 490 passed / 0 failed / 1 ignored）
cargo test --lib --manifest-path src-tauri/Cargo.toml 2>&1 | grep "test result:"

# 前端编译 + i18n 门禁
npm run build && npm run check:i18n-visible-copy

# 本机装机版是否 = 最新代码
npm run check:installed-bundle 2>&1 | grep installedMatchesLocal   # 期望 true

# 本地/远端 HEAD 一致（已推送）
git rev-parse --short HEAD
git rev-parse --short origin/codex/stype-personal-accuracy-foundation
```

### 需人工在界面亲验的项（我这会话对 UI 的自动断言不可靠，务必亲验）
1. **区域截图黑闪**：按 ⌘4，看是否还黑闪一下（应无）。
2. **用量面板**：助手页 → 设置 → 「模型」子分段附近，确认有用量/花费展示；每条回答下有 token 小字。**后端命令 + ipc 已确认存在，前端面板需你亲眼确认。**
3. **看图**：拖一张 PNG 进对话问"这是什么"，应正常识别（需专家模型为支持视觉的，如 `doubao-seed-1-6-250615`）。
4. **模型面板**：设置 →「模型」子分段有：模型来源(API 地址/Key)、快速模型、专家模型、拉取按钮。

---

## 4. 如何回滚

```bash
# 回滚单个功能（保留其他）——用 revert，不改历史
git revert <commit>        # 如 git revert 00814d1 撤销黑闪修复+用量收尾

# 回滚到本轮之前（谨慎，会丢今日全部）——先建备份分支
git branch backup-before-rollback
git reset --hard 7af0eec^  # 7af0eec 之前的状态；^ 表示其父

# 装机回滚：重新 build + package 旧代码 + 覆盖 /Applications/Stype.app
cargo build --release --manifest-path src-tauri/Cargo.toml
npm run package:macos-local
rm -rf /Applications/Stype.app && cp -R src-tauri/target/release/local-bundle/macos/Stype.app /Applications/
```
> 远端已推送，回滚本地后如需同步远端用 `git push --force-with-lease`（团队协作时先沟通）。

---

## 5. 风险边界（诚实标注）

1. **⚠️ 本会话可靠性**：生成本轮的对话极长，工具输出多次出现**污染**（重复行、假 commit 哈希、混入英文、错乱 git log）。**因此**：
   - 本文档的"已完成/测试/HEAD/装机"均已用**单行命令或落文件后 Read** 重新核实，可信。
   - 但"用量前端面板是否完整渲染""黑闪是否真的消除"这类 **UI 效果**，请**人工亲验**（见 §3），不要仅凭历史对话中的断言。
2. **用量估算 ≠ 账单**：花费是按公开单价估算，以火山实际账单为准；**未做余额查询**（需火山账户财务 API，本轮明确不做）。
3. **视觉模型限制**：豆包仅部分端点支持图片（`doubao-seed-1-6-250615` 可，`lite`/`flash` 纯文本）。带图会自动路由到专家模型；若专家模型未配支持视觉的，会返回明确错误提示。
4. **mchat 真发**：CLI 已改裸 WebSocket 直连 Tinode（弃用 tinode-sdk，其 umd 在 Node 下 transport 初始化必崩，**勿改回 sdk**）；ssh 登录/联系人 uid 依赖 `~/.mchat-cli.json`。
5. **本机目录间歇锁**：`~/Documents` 与 `~/.codex` 偶发被 Codex.app 的 cua_node 进程锁（"Operation not permitted"）；恢复法：`tccutil reset SystemPolicyDocumentsFolder com.apple.Terminal` + 触发一次访问，或杀 cua_node/xcodebuildmcp 进程。

---

## 6. 未完成 / 下一步建议

| 事项 | 状态 | 建议 |
|---|---|---|
| **test-mac-b 部署**（局域网另一台 Mac） | **未完成**（机器一度离线） | 见 §7；连接姿势已摸清，机器在线即可继续 |
| 用量前端面板最终视觉确认 | 待人工亲验 | 打开设置看面板；若缺失/异常，补 `AssistantHub.tsx` 的 UsageBody 挂载 |
| 火山余额查询 | 未做 | 需火山账户财务 API + AK/SK；用户暂只要估算，可不做 |
| 精简工具定义降本 | 建议 | 每次请求带 ~2000 token 工具定义（单次成本大头），精简可省一半 |
| mchat 发语音/发文件 | 未做 | CLI 目前仅文本 |

---

## 7. 历史部署记录

旧版本的设备连接信息已省略。当前接手步骤见工程根目录的 handoff。

## 8. 压缩上下文后如何无痛继续

新会话第一句话对助手说：
> "读 `docs/zh-CN/2026-07-08-voice-assistant-full-handoff.zh-CN.md`，我要继续 Stype 语音助手。当前 HEAD 应是 `00814d1`（分支 codex/stype-personal-accuracy-foundation），本机已装最新版。"

然后视需要：
- 后续设备升级按当前交接文档操作。
- **验用量面板** → "打开设置看用量面板是否正常，不正常就补 AssistantHub.tsx 的 UsageBody"
- **新功能/修 bug** → 直接描述

### 核实方法（本文档数据来源）
- git 历史：`git log --format=... > /tmp/gitlog.txt` 后用 Read 读（绕开多行 Bash 污染）
- 测试：`cargo test --lib | grep "test result:"`（单行可信）
- 装机：`npm run check:installed-bundle | grep installedMatchesLocal`
- HEAD 同步：本地/远端 `git rev-parse --short` 比对

---

*本文档由 Claude 于 2026-07-08 基于真实命令核实生成；风险边界 §5 已诚实标注本会话的可靠性问题，接手时以真实命令复核为准。*
