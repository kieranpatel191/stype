# Stype 研发、模块导航与门禁实战手册（Developer Guide · v1.4）

- **适用版本**：`Stype v1.4.0`（Phase 4 完整工程里程碑）
- **更新日期**：2026-11-30
- **关联文档**：[文档总导航](../README.md) · [HLD 高层系统架构设计](HLD.md) · [AGENTS.md](../../AGENTS.md)

---

## 1. 开发环境与原生依赖一次性就绪

### 1.1 工具链基线
- **macOS（主力开发与公证发版机）**：macOS 12+（推荐 Apple Silicon），Node.js `22.x`、npm `10.x`、Rust/Cargo Stable（`1.85+`）、Xcode Command Line Tools。
- **Windows（跨平台兼容构建）**：Windows 10/11 x64，MSVC C++ Build Tools（需同时勾选 **x64 与 x86** 组件以编译双架构 TSF IME DLL）、Windows SDK、Node.js `22.x`、Rust Stable、WebView2 Runtime。

### 1.2 三项关键非纯源码原生依赖（必查）
由于 Git 仓库保持轻量化，以下原生归档与离线语音模型需在新机或新工作树确认就位：

| 依赖项 | 仓库内相对路径 | 作用与缺失修复方式 |
|---|---|---|
| **1. sherpa-onnx 静态库归档** | `build-deps/sherpa-onnx-archives/sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2` | 供 `sherpa-onnx-sys` 离线编译链接；在 `openless-all/app` 运行 `npm run check:native-deps` 校验，缺失时运行 `npm run fetch:native-deps` 自动拉取并校验 SHA-256。 |
| **2. Qwen3-ASR 原生 C 引擎** | `openless-all/app/src-tauri/vendor/qwen-asr/` | macOS `build.rs` 调用 Accelerate 框架直接编译 C 源码（含 `qwen_asr.c` 与测试音频样例）。已在仓库内完整跟踪。 |
| **3. MeloTTS 中英离线朗读模型** | `openless-all/app/src-tauri/resources/tts/melo-zh-en/model.onnx` | 随 macOS `.app` 打包至 `Contents/Resources/tts/melo-zh-en/`（`model.onnx` 约 `170.4 MB` + `lexicon.txt` + `tokens.txt` + FST）。新克隆仓库请从里程碑快照恢复或按 `src-tauri/resources/tts/README.md` 放置。 |

### 1.3 日常开发与打包高频命令

```bash
# 从仓库根目录启动开发环境
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd openless-all/app
npm ci

# 1. 启动 Tauri 桌面热重载开发（注意：先退出 /Applications/Stype.app 避免单实例锁转发）
npm run tauri dev

# 2. 仅前端 TypeScript 类型检查 + Vite 分包生产构建
npm run build

# 3. 后端 Rust 零警告编译检查（含全部测试目标）
RUSTFLAGS="-D warnings" cargo check --locked --manifest-path src-tauri/Cargo.toml --tests

# 4. 构建 macOS 发行包（仅打包不覆盖本机 /Applications/Stype.app、不重置 TCC）
INSTALL=0 ./scripts/build-mac.sh
```

> **重要提醒**：`./scripts/build-mac.sh` 若不传 `INSTALL=0`，默认会覆盖 `/Applications/Stype.app` 并执行 `tccutil reset` 重置麦克风与辅助功能权限！若希望**保留本机 TCC 授权与配置无缝热替换升级**，请先用 `INSTALL=0 ./scripts/build-mac.sh` 产出签名公证包，再使用 `ditto` 覆盖 `/Applications/Stype.app`（详见 [回滚与发布手册](ROLLBACK_AND_RELEASE_RUNBOOK.md)）。

---

## 2. 前后端 IPC 命令分域与前端目录导航

### 2.1 后端 `commands/*` ↔ 前端 `src/lib/ipc.ts` 映射表

后端所有 `#[tauri::command]` 统一在 `src-tauri/src/lib.rs` 的 `tauri::generate_handler![...]` 注册，并按业务域拆分在 `src-tauri/src/commands/`：

| 后端命令模块 | 核心职责与代表命令 | 前端主要消费页面 / 模块 |
|---|---|---|
| `commands.rs`（顶层） | 首页 `get_stype_doctor_status` 综合体检聚合、录音控制、胶囊状态查询与基础桥接 | `Overview.tsx`、`Capsule.tsx`、`TrayPanel.tsx` |
| `commands/providers.rs` | ASR / LLM 凭据存取、连接测试、模型列表拉取、本地 `Qwen3-ASR` 模型下载与加载、`run_speed_doctor` 四轨测速体检 | `Settings.tsx`、`LocalAsr.tsx`、`SpeedDoctorPanel.tsx` |
| `commands/workspace.rs` | 历史记录 CRUD/重润色、个人词典、纠错规则、常用片段、风格/专家包（含 ZIP 导入导出）、`AppCatalog`、`StyleMemory` 与 8s 原位学习确认/忽略 | `History.tsx`、`Vocab.tsx`、`Snippets.tsx`、`Style.tsx`、`StyleMemory.tsx`、`ResultCard.tsx` |
| `commands/assistant_qa.rs` | 划词 QA 会话与确认回填、多轮语音助手会话/技能/记忆、中英朗读（TTS）控制、冻屏截图标注保存 | `QaPanel.tsx`、`Assistant.tsx`、`AssistantHub.tsx`、`ReadAloud.tsx`、`Annotate.tsx` |
| `commands/hotkeys.rs` | 主听写热键、组合键、QA 热键及 16 路动作热键（翻译、长度 1–7 档、建议采纳、原文后悔药等）校验与热更新 | `Settings.tsx`、`HotkeySettingsContext.tsx` |
| `commands/system.rs` | macOS TCC 权限检查与系统设置跳转、日志打开、数据目录导入导出、开机自启与更新源查询 | `Overview.tsx`、`Settings.tsx` |

### 2.2 前端目录结构速览（`openless-all/app/src/`）

- `main.tsx`：基于 `?window=` 查询参数懒加载六大窗口根组件（保障浮窗秒开与低内存）。
- `App.tsx`：主窗口（`main`）左侧导航骨架与路由切换。
- `components/`：跨窗口高复用组件（`Capsule.tsx` 录音胶囊、`ResultCard.tsx` 结果卡与原位修订抽屉、`SpeedDoctorPanel.tsx` 速度与代理智能体检面板）。
- `pages/`：各业务页面（`_atoms.tsx` 存放设计系统纯展示原子组件，**非** Recoil 状态库）。
- `state/`：React Context 全局状态提供者（如 `HotkeySettingsContext.tsx`）。
- `lib/`：
  - `ipc.ts`：全量 Tauri `invoke` 封装及纯浏览器开发模式 Mock 分支。
  - `types.ts`：与 Rust `types.rs` 严格镜像的 TypeScript 类型契约（注意 `camelCase` serde 映射）。
  - `styleLearningActions.ts`：结果卡与历史页共用的原位差分学习动作辅助。
  - `recommendations.ts`：纯函数式可复用输入推荐引擎（严禁引入网络或副作用调用）。
- `i18n/`：`zh-CN.ts`（唯一权威文案源）、`zh-TW.ts`、`en.ts`、`ja.ts`、`ko.ts` 五语种资源。

---

## 3. CLI 外部自动化与单实例控制接口（`cli.rs`）

Stype 内置 `tauri-plugin-single-instance`，外部脚本、Raycast、Stream Deck 或 Linux Wayland 快捷键可直接调用二进制转发指令给运行中的主进程：

| CLI 参数 | 触发行为 |
|---|---|
| `--toggle-dictation` | 切换主语音听写开始 / 停止 |
| `--cancel-dictation` | 立即取消当前正在进行的录音或云端润色 |
| `--toggle-qa` | 打开或关闭划词语音问答面板 |
| `--toggle-assistant` | 打开或关闭多轮语音助手浮窗 |
| `--assistant-ask "<prompt>"` | 唤醒语音助手并直接提交指定问题 |
| `--reload-prefs` | 外部脚本修改 `preferences.json` 后通知主进程热重载内存偏好与热键监听 |

---

## 4. 标准新增功能模块五步法

1. **定义共享类型**：在 `src-tauri/src/types.rs` 与 `src/lib/types.ts` 同步新增数据结构（Rust 侧统一标注 `#[serde(rename_all = "camelCase")]`，新增持久化字段必加 `#[serde(default)]`）。
2. **编写纯叶子模块**：在 `src-tauri/src/<feature>.rs` 实现核心逻辑，**仅允许 `use crate::types::*;`**，共享可变状态使用 `Arc<parking_lot::Mutex<...>>`，并在模块底部附带 `#[cfg(test)] mod tests` 单元测试。
3. **注册与协调编排**：在 `src-tauri/src/lib.rs` 声明 `mod <feature>;`，在 `coordinator/*` 完成跨模块状态串联。
4. **暴露 IPC 与前端 Mock**：在 `src-tauri/src/commands/<domain>.rs` 编写 `#[tauri::command]` 并注册到 `lib.rs::invoke_handler!`，随后在 `src/lib/ipc.ts` 补充调用函数与浏览器预览 Mock 分支。
5. **五语种国际化同步**：所有用户可见字符串写入 `src/i18n/{zh-CN,zh-TW,en,ja,ko}.ts`，切勿在 `.tsx` 中硬编码裸中文。

---

## 5. 版本号升级五处同步清单（缺一不可）

每次发版升级版本号（如 `1.4.0` → `1.5.0`），必须同时更新以下 **5 个文件**，漏改任一文件会导致构建校验或 Updater 签名不匹配：

1. `openless-all/app/package.json` (`version`)
2. `openless-all/app/package-lock.json` (根级 `version` 与 `packages[""].version`)
3. `openless-all/app/src-tauri/tauri.conf.json` (`version`)
4. `openless-all/app/src-tauri/Cargo.toml` (`[package].version`)
5. `openless-all/app/src-tauri/Cargo.lock` (`name = "openless"` 对应的 `version`)

---

## 6. 提交与里程碑封板必跑 10 大门禁（Mandatory Quality Gates）

在 `openless-all/app/` 目录下执行以下全套验证，全部通过方可提交主分支或打里程碑标签：

```bash
cd openless-all/app

# Gate 1: Rust 后端全量单元测试（零警告硬门禁，当前 540+ 用例）
RUSTFLAGS="-D warnings" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib

# Gate 2: 无窗口后端独立契约测试套件（当前 67+ 用例）
cargo test --manifest-path src-tauri/backend-tests/Cargo.toml

# Gate 3: 前端 TypeScript 严格类型检查与 Vite 分包构建
npm run build

# Gate 4: 五语种可见文案覆盖与未翻译硬编码扫描
npm run check:i18n-visible-copy

# Gate 5: 日志隐私红线扫描（严禁在日志打印原文、响应正文或凭据）
npm run check:privacy-logs

# Gate 6: 场景识别路由准确率与片段回退回归集
npm run check:scene-recognition-router

# Gate 7: 专家包 ZIP v1/v2 归档导入导出向后兼容门禁
npm run check:style-pack-archive-compat

# Gate 8: 推荐引擎纯函数与防敏感词泄露回归门禁
npm run check:recommendations

# Gate 9: Phase 23–Phase 4 核心静态契约与导出符号完整性检查
npm run check:phase23-static-contracts

# Gate 10: Git 工作树卫生门禁（零行尾空格、文件末尾换行符、零脏未跟踪源码）
npm run check:worktree-hygiene
```
