# Handoff · 2026-07-06/07 语音套件大轮次（UI 极简化 → 划词问答 → 表达习惯 → TTS/朗读）

> 接手前先读：本文件 → [交接索引](2026-07-05-stype-cross-machine-handoff-index.md) → 三份设计契约
> （[表达习惯](2026-07-06-style-memory-redesign.zh-CN.md) /
> [划词问答升级](2026-07-06-qa-panel-upgrade.zh-CN.md) /
> [语音朗读](2026-07-07-read-aloud-design.zh-CN.md)）。
> 本轮 24 个提交（98cf7fb..546f18a），全部**仅在本地**（见「未完成」§gh 推送）。

## 0. 当前真实状态（2026-07-07 晚核实）

- 安装版：`/Applications/Stype.app`，**231MB**（内置 MeloTTS 模型），Developer ID
  签名（TeamIdentifier=42M7GZT4B7），`npm run check:installed-bundle` 一致
- 运行健康：听写/润色/插入全通；豆包 TTS 已开通并成功合成过；本地 TTS 引擎
  启动预热正常（日志 `本地 TTS 引擎就绪`）
- 测试基线：`cargo test --lib` **416 过 0 挂**（含 MeloTTS 真合成冒烟 ~1.6s）；
  `npm run build` 与 `npm run check:i18n-visible-copy` 全绿
- 签名与授权：**换用本机现成 Developer ID 证书后，重装不再触发钥匙串弹窗
  与 TCC 重授**（此前 ad-hoc 每次构建换哈希是反复弹窗根因）

## 1. 已完成（按主题，含关键文件）

### 1.1 UI 极简化与品牌（98cf7fb / 2cee206 / 7a6539e / 750a2c4 / 6280874 / 4ef96c8）
- 首页分状态：老用户默认 L 稿极简构图，引导区块收进「能力地图与自检」按钮
  — `src/pages/Overview.tsx`
- 托盘面板一屏化（输出风格→分段控件、专家包→下拉、窗口 560→452）
  — `src/pages/TrayPanel.tsx`、`src-tauri/tauri.conf.json`
- SelectLite 小窗翻转+限高（下拉不再被裁）— `src/components/ui/SelectLite.tsx`
- logo 全套换绿+饱和度 +20%（51 个图标文件：icns/ico/iOS/Android/Square/UI）
  — `src-tauri/icons/`、`public/AppIcon.png`
- 托盘单击=面板(260ms 防抖)/双击=直达设置 — `src-tauri/src/lib.rs`（tray 事件）、
  `src/components/FloatingShell.tsx`（监听 `main:open-settings`）
- 快捷键设置页分组重排 — `src/pages/settings/ShortcutsSection.tsx`

### 1.2 表达习惯重做（9ce42ab）
- 语音叮嘱→LLM 整理→逐条确认；replacement 类候选路由到纠正规则
- Rust：`organize_style_memory_instruction`（复用 `answer_chat_dispatch`，
  LLM 只整理不落库）— `src-tauri/src/coordinator.rs`、`commands.rs`
- 页面整重写 — `src/pages/StyleMemory.tsx`；契约见设计文档

### 1.3 划词问答升级（111bdcc / 67de4df / 30ce888 / 4d6031c / 14de336 / ec3ed7a）
- 快捷动作条（选区感知排序）+ TL;DR + `[[关联词]]`下钻 + 面包屑 + 词解释
  localStorage 缓存 + 前情折叠 — `src/pages/QaPanel.tsx`、`src/lib/qaQuickActions.ts`、
  `src/lib/qaMarkdown.ts`
- 文字直问命令 `qa_submit_text_question`（与语音共用 `run_qa_question_turn`）
  — `src-tauri/src/coordinator.rs`
- 一键即答（带选区开窗自动答，⚡开关 + 划词问答页开关，localStorage 同源）
- 取词三层：显式选区 →「指哪取哪」AX（`AXUIElementCopyElementAtPosition`+
  RangeForPosition，含 Chromium/Electron AX 树激活重试）→ **OCR 兜底**
  （screencapture 鼠标周边 680×320 + Vision 本地识别，需屏幕录制权限）
  — `src-tauri/src/selection.rs`
- 隐形语境：划词/hover 均附 ≤300 字上下文进「# 上下文」段（前端不渲染），
  改写路径不带 — `selection.rs`、`coordinator.rs::compose_qa_user_content`、
  `QaPanel.tsx::splitFirstTurnUser`
- **QA 默认键改 ⌘2**（原 ⌘⇧; 在用户环境永远被抢）— `types.rs::default_qa`、
  `src/lib/hotkey.ts`

### 1.4 TTS 与语音朗读（7be2ca7 / 273644d / 4260508 / 60b0351 / 8894b8a / 38f9f4e / 2e928d5 / e562737 / 581627b / 2c5823e / 546f18a）
- 语音后端 `src-tauri/src/speech.rs`（本轮新文件，核心）：
  - 豆包大模型 TTS：`/api/v3/tts/unidirectional`，头 `X-Api-App-Id`
    （≠ASR 的 App-Key，值同）+ `X-Api-Resource-Id: seed-tts-1.0`，NDJSON 流帧
    拼 mp3；复用 volcengine 凭证
  - **内置本地模型 MeloTTS zh_en**（196MB，MIT）：sherpa-onnx crate 1.13，
    模型在 `src-tauri/resources/tts/melo-zh-en/`（**不入 git**，下载说明见
    `resources/tts/README.md`），打包进 `Stype.app/Contents/Resources/tts/`
  - **韵律引擎**：`prosody_units` 句读/换行切单元 + 音频层插静音
    （句 360 / 分句 280 / 换行 520 / 段落 760 / 破折号 320 / 省略号 450 /
    冒号 240ms；3:15、URL、a.b 不误伤；markdown 噪声清洗）；
    `synth_units_to_wav` 逐单元合成拼接（自写 16-bit WAV writer）
  - 朗读队列：首段 80 字快出声 + 预取下一段无缝；⌘3 toggle；
    引擎启动预热；ENGINE_STATE/READ_PHASE 状态原子
  - **发音（单词）恒走标准优先链：豆包→本地→say**，与朗读的
    `tts_provider` 路由解耦（546f18a）
- 朗读入口：全局 ⌘3（ActionHotkeyKind::ReadAloud）+ 主窗口「语音朗读」页
  （试读/语速/来源/链路两通道点灯/键帽用法）— `src/pages/ReadAloud.tsx`
- QA 回答整段朗读按钮（走朗读引擎）— `QaPanel.tsx`
- 设置 → 提供商 →「发音」卡（来源=内置本地[默认]/豆包，speaker、语速、试听）
  — `src/pages/Settings.tsx::TtsCard`
- 命令面：`qa_speak_text/qa_stop_speaking/read_aloud_text/read_aloud_stop/
  read_aloud_status/set_read_aloud_hotkey`

### 1.5 键帽映射铁律（b55b4d7）
- 新组件 `src/components/ui/HotkeyLine.tsx`：i18n 文案用 `⟦hotkey⟧/⟦record⟧`
  哨兵，渲染时映射**用户真实绑定**为 KbdCap 键帽。已应用：划词追问
  「使用方法」、语音朗读「怎么用」、**首页速查条**（原写死 ⌘⇧↩/⌘⇧0/⌘⇧1–7
  已全部动态化）。新说明文案一律走此组件，禁止写死键位。

## 2. 构建 / 打包 / 安装（本机正确姿势）

```bash
cd openless-all/app
npm run build                                  # tsc + vite
cargo build --release --manifest-path src-tauri/Cargo.toml
npm run package:macos-local                    # 自动探测 Developer ID 签名 + 拷模型
pkill -x Stype; rm -rf /Applications/Stype.app
cp -R src-tauri/target/release/local-bundle/macos/Stype.app /Applications/
npm run check:installed-bundle                 # installedMatchesLocal=true 才算装对
open /Applications/Stype.app
```

关键环境约束：
- **`SHERPA_ONNX_ARCHIVE_DIR`**（已固化于 `app/.cargo/config.toml`，指向
  `~/.cache/sherpa-onnx-archives/`）：sherpa-onnx-sys 构建脚本直连 GitHub 在本机
  SOCKS 代理下会挂，归档已手动缓存。换机需先下载
  `sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2` 放进该目录。
- 模型缺失时打包只告警不阻塞（朗读自动降系统音色）；补模型见
  `src-tauri/resources/tts/README.md`。
- `scripts/build-mac.sh` **仍是坏的**（写死旧产品名 OpenLess.app），本地链路
  一律用 `package:macos-local`；修复属待办。

## 3. 如何验证（分链路）

| 链路 | 操作 | 期望 |
|---|---|---|
| 听写 | 任意输入框按 Right⌥ 说一句再按 | 润色文本插入光标 |
| 划词问答 | 选中文字按 ⌘2 | 浮窗弹出并**自动开始回答**（一键即答） |
| 指哪取哪 | 不选中，鼠标指着词按 ⌘2 | 同上；Codex 等 AX 死区首次会弹**屏幕录制**授权 |
| 发音 | 浮窗里点词旁小喇叭 | **豆包音色**（标准链；日志 `豆包 TTS OK`） |
| 朗读 | 选长文按 ⌘3 / 语音朗读页粘文点朗读 | 1–2 秒出第一声，MeloTTS 音色，句读/段落有停顿差 |
| 回答朗读 | 浮窗回答下点「朗读」 | 整段播放，再点停止 |
| 回归 | `cargo test --lib` / `npm run build` / `npm run check:i18n-visible-copy` | 416 过 / 绿 / 绿 |
| 日志 | `tail -f ~/Library/Logs/OpenLess/openless.log` | `[speech]`/`[selection]`/`[tray]` 前缀是各链路诊断线 |

## 4. 如何回滚

- 整轮回滚点：git tag **`backup/pre-home-minimal-20260706`**（本轮起点前）；
  应用备份 `openless-all/../stype-app-backups/Stype-before-minimal-home-20260706-162923.app`
- 单项回滚：本轮提交高度主题化，`git revert <hash>` 按 §1 清单摘除即可
- 去掉本地 TTS（还原 30MB 轻量包）：revert 60b0351/38f9f4e 相关 + 删
  `resources/tts/melo-zh-en/` + Cargo 去 `sherpa-onnx` 依赖；朗读自动退系统音色
- 偏好侧改动（默认键 ⌘2、ttsProvider=local）已写入用户
  `~/Library/Application Support/OpenLess/preferences.json`，回滚代码后如需
  也要手动改回该文件

## 5. 风险边界（诚实清单）

1. **全部提交未推送**：远端 `github.com/Open-Less/openless` 从未 fetch/push
   （本机无 gh 登录、无 SSH key）。**单点风险最高项**——本机磁盘即全部。
2. 托盘**单击开面板/双击进设置从未被验证**（合成点击测不出，用户实测被
   反复重装打断）；`lib.rs` 里还留着 `[tray] icon event` 诊断 info 日志，
   验证通过后应降级/移除。
3. OCR 取词依赖**屏幕录制权限**，授权状态未确认（未授时 hover 在 AX 死区
   静默 miss，日志有 `OCR 需要屏幕录制权限`）。
4. 豆包 TTS 有额度（发音每次都走它）；额度尽时自动降本地，无提示 UI。
5. MeloTTS 单音色、英文带轻微中式口音（用户已接受：稳定免费优先）；
   发音场景已用豆包补足。
6. app 231MB、Cargo 构建首次需拉 sherpa 静态库（见 §2 环境约束）。
7. `speech.rs` 中 `synth_local_sync/synth_local_blocking` 在发音改标准链后
   可能已无调用方（编译 warning 会提示），下轮顺手清理。

## 6. 下一步建议（优先级排序）

1. **gh auth login 后 push 全部分支**（消掉最大单点风险）
2. 验证托盘单击/双击（物理点击 + 看 `[tray] icon event` 日志），通过后清诊断日志
3. 确认屏幕录制授权，实测 Codex 里 OCR 取词全链
4. 表达习惯 P2：行为留痕（repolish/还原动作计数、QA 指令沉淀）→「发现你的习惯」确认卡
5. 图表/图片解释（P3）：截图 → 豆包 vision 通道，复用 QA 管线
6. 修 `scripts/build-mac.sh` 旧产品名；真人语音 smoke 与 phase23 gate 旧账
7. 朗读体验迭代候选：胶囊显示朗读进度、段落跳转、豆包侧常用音色下拉（带简介）
