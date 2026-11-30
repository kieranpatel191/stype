# Stype 当前最新进度与交接

> 本文保留 2026-07-04 的阶段记录。当前版本、架构和换机步骤见[工程交接入口](../../../../HANDOFF.md)。

日期：2026-07-04 23:32 CST
范围：本轮模型、专家包速度、自动场景识别、常用片段回退、建议模式、托盘专家包、原文后悔药、输出长短数字档位的收口记录。
用途：上下文压缩后，先读这份，再继续开发或验证。

## 当前权威版本

- 应用版本：`openless-app 1.3.2-1`
- 当前安装包：`/Applications/Stype.app`
- 本地构建包：`~/Documents/New project/openless/openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`
- 当前运行进程：`94782 /Applications/Stype.app/Contents/MacOS/Stype`
- 当前安装包与本地构建一致：`installedMatchesLocal=true`
- 当前二进制 SHA256：`a261f851d06a843b8b671d383d94f7487d36be8f4f2c31b952d50bf05a9b8d32`
- 签名状态：`adhoc`，`codesign` 校验通过

说明：早一点的功能文档里会记录各阶段安装时的旧 SHA。继续工作时以本文件的 SHA 和安装状态为准。

## 当前配置策略

- ASR：继续使用火山/豆包新 ASR 链路，文档里不落 API Key。
- LLM：按简化方案回到旧快模型 `doubao-1-5-lite-32k-250115`，用于降低专家包延迟。
- 专家包：保留专家包能力，不绕开本地错别字/个人词库纠错。
- 场景识别：已优化自动路由逻辑，但当前偏好不强制打开；用户开启全自动后应用新路由。
- 当前偏好快照显示：`activeAsrProvider=volcengine`，`activeLlmProvider=ark`，`activeStylePackId=builtin.raw`。

## 已完成板块

### 1. 模型与速度配置

已完成 ASR 新链路 + LLM 旧快模型的简化配置，并降低部分长专家包默认输出预算。目标是保住新 ASR 的转写能力，同时把专家包 LLM 等待时间压下来。

对应文档：

- `docs/zh-CN/2026-07-04-stype-simple-asr2-llm-lite.md`
- `~/Desktop/APP/Stype-简化配置落地-2026-07-04.zh-CN.md`

### 2. 专家包 A/B 与延迟归因

已完成真实语音链路 A/B 审查。结论是 ASR 不是主要瓶颈，专家包慢主要来自 LLM 模型、长 prompt、长输出预算和专家包非流式插入等待。

对应文档：

- `docs/zh-CN/2026-07-04-stype-expert-pack-ab-review.md`
- `~/Desktop/APP/Stype-专家包语音链路AB审查-2026-07-04.zh-CN.md`

### 3. 全自动场景识别路由

已加入编程上下文保护，降低在 Codex/Cursor/VSCode/Terminal 中把编程任务误跳到网页设计专家包的概率。没有新增 LLM 路由层，走本地确定性规则，避免拖慢输入。

对应文档：

- `docs/zh-CN/2026-07-04-stype-auto-scene-recognition-routing-optimization.md`
- `~/Desktop/APP/Stype-全自动场景识别智能路由优化-2026-07-04.zh-CN.md`

### 4. 建议模式、托盘专家包、原文后悔药

已完成：

- 建议模式提示里显示采纳快捷键。
- `Cmd+Shift+Enter` 采纳最近的专家包建议，并用推荐专家包重新处理最近原始转写。
- 托盘“选择专家包”补齐 `原文`、`轻度润色`、`清晰结构`、`正式表达` 和专家包，并显示当前选择。
- `Cmd+Shift+0` 切回原文模式，并用最近原始转写重新输出。

对应文档：

- `docs/zh-CN/2026-07-04-stype-suggest-mode-shortcuts-and-tray.md`
- `~/Desktop/APP/Stype-建议模式快捷键与托盘专家包-2026-07-04.zh-CN.md`

### 5. 输出长短 1-7 档快捷键

已完成：

- 新增 `Cmd+Shift+1` 到 `Cmd+Shift+7`，直接指定下一次专家包输出长短档位。
- 设置页不再显示旧的“输出更短 / 输出更长”快捷键。
- 运行时不再注册旧的更短/更长监听。
- 旧偏好字段保留，只用于兼容和冲突检查。

对应文档：

- `docs/zh-CN/2026-07-04-stype-output-length-level-hotkeys.md`
- `~/Desktop/APP/Stype-输出长短数字档位快捷键-2026-07-04.zh-CN.md`

### 6. 常用片段与自动场景识别回退审查

已完成：

- 片段命中后，右键/确认只走片段插入；左键/放弃会恢复本次原始听写上下文，重新进入自动场景识别。
- `Auto` 模式下，片段放弃后可以按本地路由临时切到专家包；`Suggest` 模式下只提示，不强行改掉当前基础专家包。
- 回退重写和手动重写都优先使用原始目标 App 的 `app_name / app_bundle_id`，避免浮窗或胶囊抢前台后让个人词库 app 作用域失效。
- 清理片段热键确认路径的重复 `snippet:confirmation-resolved` 事件，避免前端状态收到重复完成信号。
- 场景识别压力脚本加入 3 个片段回退用例，并支持 `--stress` 反复跑 2000 轮。

## 当前快捷键权威表

| 功能 | 当前默认快捷键 | 说明 |
|---|---|---|
| 听写 | `RightOption` | 主录音入口，不建议和数字快捷键混用。 |
| 采纳专家包建议 | `Cmd+Shift+Enter` | 只采纳最近一条“建议但未自动应用”的场景识别结果。 |
| 原文后悔药 | `Cmd+Shift+0` | 切到 `builtin.raw` 并重放最近原始转写。 |
| 输出长短 1/7 到 7/7 | `Cmd+Shift+1` 到 `Cmd+Shift+7` | 只影响下一次专家包生成；非专家包模式不强行改写。 |

其他既有快捷键以设置页和 `preferences.json` 当前值为准。本轮没有把 `RightOption+0` 或 `RightOption+数字` 作为默认值，因为会和按住右 Option 录音链路抢键。

## 备份与回滚点

- 最新功能安装前备份：`~/Desktop/APP/stype-before-output-length-level-hotkeys-20260704-212315/Stype.app`
- 建议模式功能安装前备份：`~/Desktop/APP/stype-before-suggestion-shortcuts-20260704-210612/Stype.app`
- 自动路由功能安装前备份：`~/Desktop/APP/stype-before-auto-router-20260704-204139/Stype.app`
- 简化配置备份：`~/Library/Application Support/OpenLess/style-packs.json.backup-20260704122343-simple-speed-budget`
- 本次片段/场景审查安装前备份：`~/Documents/New project/openless/openless-all/stype-app-backups/Stype-before-snippet-scene-audit-20260704-232631.app`

如需回滚 App，本轮优先使用本次片段/场景审查安装前备份；如需只回滚专家包输出预算，优先用 `style-packs.json.backup-20260704122343-simple-speed-budget`。

## 代码改动地图

高层入口：

- `src-tauri/src/types.rs`：偏好模型、快捷键默认值、输出长短档位配置。
- `src-tauri/src/coordinator.rs`：全局快捷键监听、采纳建议、原文重放、输出长短临时 override。
- `src-tauri/src/coordinator/dictation.rs`：建议提示、专家包输出长短临时档位应用。
- `src-tauri/src/commands.rs`：设置页命令、快捷键冲突检查、测试。
- `src-tauri/src/lib.rs`：Tauri command、启动/退出监听、托盘专家包菜单。
- `src/pages/settings/ShortcutsSection.tsx`：设置页快捷键显示。
- `src/lib/ipc.ts`、`src/lib/types.ts`：前端 IPC 与类型。
- `src/i18n/*.ts`：多语言可见文案。
- `src-tauri/src/scene_recognition.rs`、`evals/scene-recognition-router-cases.zh-CN.json`、`scripts/check-scene-recognition-router.mjs`：自动场景识别路由优化。
- `src-tauri/src/coordinator.rs`、`src-tauri/src/coordinator/dictation.rs`、`scripts/check-scene-recognition-router.mjs`：常用片段命中、确认/放弃、自动场景识别回退和压力验证。
- `src/lib/builtin-expert-style-packs.json`、`src-tauri/src/persistence.rs`、`src-tauri/src/polish.rs`：专家包输出长短预算与 prompt 约束相关改动。

注意：当前 git worktree 里还有大量本轮和前序的未提交改动、未跟踪脚本与报告。压缩后继续工作时先跑 `git status --short`，不要把未确认的历史改动当成可以随手清理的垃圾。

## 验证状态

本轮功能开发阶段已通过：

- `cargo fmt`
- `npm run check:i18n-visible-copy`
- `npm run build`
- `cargo test commands::tests::output_length --lib`
- `cargo test --lib`
- `cargo build --release`
- `npm run package:macos-local`

本次文档收口阶段刚重新验证：

- `cargo fmt --check`：通过。
- `cargo check`：通过，仍有既有未用代码 warning；本次修掉了 `coordinator.rs` 的跨平台不可达语句 warning。
- `cargo test pending_snippet_fallback --lib`：3 passed。
- `cargo test scene_recognition --lib`：24 passed。
- `cargo test snippet --lib`：7 passed。
- `npm run check:scene-recognition-router -- --stress`：23 个路由用例 + 3 个片段回退用例，2000 轮通过。
- `npm run check:latency-accuracy-optimization`：通过。
- `npm run tauri -- build --bundles app`：通过，生成 `src-tauri/target/release/bundle/macos/Stype.app`。
- `npm run package:macos-local`：通过，生成并签名 `src-tauri/target/release/local-bundle/macos/Stype.app`。
- `npm run check:installed-bundle`：通过，安装包与本地构建一致，当前 SHA 为 `a261f851d06a843b8b671d383d94f7487d36be8f4f2c31b952d50bf05a9b8d32`。

未在本次文档收口阶段重跑完整语音人测。此前语音 A/B 和 TextEdit 插入证据见桌面 `APP` 下的 `stype-voice-ab-*`、`stype-textedit-ab-*`、`stype-simple-config-smoke-*` 目录。

项目级 `npm run check:phase23-gate` 未作为当前硬通过项：业务检查、构建和静态契约已经跑到通过段，但 gate 末尾失败于旧 human-smoke runbook 固定 hash `51288e...` 与当前安装 hash 不一致，以及历史未提交文档/备份文件的 whitespace hygiene。没有把旧真人 smoke 结果改写成通过。

## 已知边界

- 建议采纳和原文后悔药复用现有插入链路：目标 App 里有选区时替换选区，没有选区时在光标处插入；没有做跨 App 自动删除上一段输出。
- 输出长短数字档位是一次性 override，用完清空；它服务专家包输出，不强行改变原文/普通内置模式。
- 旧的“输出更短 / 输出更长”字段仍可能存在于偏好文件里，但不再作为 UI 和运行时主入口。
- 自动场景识别路由能力已更新，但全自动是否开启仍尊重用户偏好，不在代码里强制打开。
- 功能文档中的旧安装 SHA 是阶段记录，不代表当前最终安装版。

## 压缩后继续入口

1. 先读本文件。
2. 再读 `docs/zh-CN/2026-07-04-stype-doc-index.md`，确认要接哪条链路。
3. 如果继续功能开发，先执行 `git status --short`，分清当前未提交改动来源。
4. 如果继续验证，先执行 `npm run check:installed-bundle -- --require-match`，确认运行的仍是当前安装包。
5. 不要重新引入 `RightOption+数字` 默认快捷键，除非先重设录音触发逻辑。
