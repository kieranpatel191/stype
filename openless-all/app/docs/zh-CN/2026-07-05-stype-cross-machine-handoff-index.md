# Stype 1.3.22 工程交接（历史归档稿）

> **权威导航提示（2026-11-30）**：本文保留 `v1.3.22` 初始接手快照记录。最新 `v1.4.0` Phase 4 研发环境、门禁与无损回滚说明请直达 **[`HANDOFF.md`](../../../../HANDOFF.md)** 与 **[`docs/system/DEVELOPER_GUIDE.md`](../../../../docs/system/DEVELOPER_GUIDE.md)**。

更新于 2026-11-30。解压后从包含 `architecture.md` 和 `openless-all/` 的目录开始。文档沿用最初的文件名，方便从旧索引进入。

## 接手哪一版

| 核对项 | 本次快照 |
|---|---|
| 应用 | Stype 1.3.22，标识 `com.openless.app`。包名 `openless-app`、Rust crate `openless` 和用户数据目录 `OpenLess` 是沿用的内部名称。 |
| 源码 | `codex/stype-personal-accuracy-foundation` 工作树。基线提交 `18e48fe9e8128c5671550c371c33c6e4f9a99aad` 的版本是 1.3.16，后续未提交的实现和资源一起构成这份 1.3.22 源码。要复现此次交接，以解压内容为准。 |
| 版本来源 | `openless-all/app/` 内的 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json` 均为 1.3.22。 |
| 当前功能 | 语音输入与应用内插入、个人词库、专家包与本地场景路由、划词问答、语音助手、截图标注和朗读。1.3.22 新增独立的 morewater ASR 配置。组件关系、状态流与平台差异见[根目录架构文档](../../../../architecture.md)。 |
| 已有发布 | 9 月 29 日的项目发布记录对应已签名、公证的 macOS Apple Silicon 1.3.22。10 月 28 日记录了另一台 Mac 的安装和启动验证。[发布记录](2026-09-29-morewater-asr.zh-CN.md) |

## 在新 Mac 上启动

使用 Node.js 22、npm、稳定版 Rust/Cargo 及 Xcode 命令行工具。交接机实测工具版本为 Node 22.22.2、npm 10.9.7、Rust/Cargo 1.95.0、Xcode 26.6（arm64）。Tauri CLI 由 npm 锁文件提供。首次安装 npm 和 Cargo 依赖需要访问对应的软件包源。

在 Apple Silicon Mac 的解压根目录执行。第一行会覆盖工程 `openless-all/app/.cargo/config.toml` 中原开发机的绝对缓存路径，仅对当前终端及其子进程生效。

```bash
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd openless-all/app
test -s "$SHERPA_ONNX_ARCHIVE_DIR/sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2"
test -s src-tauri/vendor/qwen-asr/qwen_asr.c
test -s src-tauri/vendor/qwen-asr/samples/test_speech.wav
test -s src-tauri/resources/tts/melo-zh-en/model.onnx
npm ci
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml
npm run tauri -- dev
```

退出其他运行中的 Stype 后再启动开发版，以免单实例转发交给已安装的进程。只调界面可单独执行 `npm run dev`，在本机 1420 端口打开 Vite 页面。全局热键、麦克风、系统权限和文本插入需要桌面应用。

### 原生库和模型

- 包内 `src-tauri/vendor/qwen-asr/` 已展开，来源提交为 `b00b789b17051aea61e9717458171100662318a4`。macOS 的 `build.rs` 直接编译 C 源码，Rust 代码还会在编译时嵌入样例 WAV。从带 Git 历史的新克隆接手时，先在仓库根执行 `git submodule update --init --recursive`。
- `src-tauri/resources/tts/melo-zh-en/` 是随应用打包的中英朗读模型。Git 中仅跟踪了下载说明，源代码交接包另附模型本体、字典及许可。运行时代码读取完整的 `model.onnx`（170429550 字节）。同目录可选的 `model.int8.onnx` 为上游 Git LFS 指针，当前路径不加载它。缺件可依[模型说明](../../src-tauri/resources/tts/README.md)恢复目录。
- 原生运行库和语音模型是两份独立资源。`sherpa-onnx-sys` 锁定 1.13.3，包内 macOS arm64 静态归档 SHA-256 为 `8a524849ea13db3abe667f5f785280b2396dee17856c912e22cb24d0344b9a5a`。Intel Mac 需同版本的 `sherpa-onnx-v1.13.3-osx-x64-static-lib.tar.bz2`，Windows x64 需 `sherpa-onnx-v1.13.3-win-x64-static-MT-Release-lib.tar.bz2`。将目标平台的文件放进自己的缓存并设置同名环境变量，也可以在新机工作副本移除上述 Cargo 配置中的缓存项，让 crate 自动下载。[原生库发布页](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.3)
- 启用本地 ASR 时，在应用的本地模型设置中另外准备所选识别模型。云端 ASR 需要配置对应服务的凭据。包内的 MeloTTS 模型用于朗读。

## 首次运行与验收

1. 在 macOS 系统设置中按实际功能授予麦克风、辅助功能权限，授权后完整退出并重开应用。截图功能另需屏幕录制权限。打开 Stype 设置查看当前录音键、触发方式和音频设备。
2. 在设置中选择 ASR 并执行连接检查。morewater 使用兼容火山的 WebSocket 新版 API Key 模式。润色、问答和助手需另设 LLM 供应商及模型。凭据通过界面写入当前用户的系统凭据库。可选的助手外部工具（如 Codex CLI）也需要在目标机单独配置。
3. 在 TextEdit 或另一可编辑应用内放置光标，录制短句、结束录音，检查目标文本、历史中的原始转写与最终结果。再切换专家包，测试一次重写和取消。若需验证问答、截图、朗读，再用选中文本、截取区域和实际音频输出分别走一遍。
4. 遇到异常，先查系统授权、设置中的连接检测和本机日志。macOS 日志为 `~/Library/Logs/OpenLess/openless.log`，用户数据在 `~/Library/Application Support/OpenLess/`。Windows 分别在 `%LOCALAPPDATA%\OpenLess\Logs` 和 `%APPDATA%\OpenLess`。历史、偏好、个人词库分别为 `history.json`、`preferences.json`、`dictionary.json`。项目交接包无需迁移个人数据。

在 `openless-all/app/` 可运行以下工程检查。Rust 单测、源码检查和路由用例分别验证后端逻辑、约定和业务行为。麦克风、前台焦点、插入及朗读需要按上面的步骤在目标机验证。

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
npm run check:privacy-logs
npm run check:i18n-visible-copy
npm run check:scene-recognition-router
```

11 月 30 日交接核查通过了上述三项 npm 检查，场景脚本包括 23 项路由用例和 3 项片段回退用例。额外运行的 `npm run check:style-pack-archive-compat` 也通过了旧专家包导入兼容检查。构建机上 `npm run check:installed-bundle -- --require-match` 返回版本 1.3.22、签名校验通过、安装版与本地包二进制相同，二进制 SHA-256 为 `d58eed205f0f34a6d9472bd031e9ade5bd5e96b605199c9d7a575d79ffeb954d`。这是已有安装包的证据。新机权限、真人听写、跨应用插入和 Windows 构建需在对应环境验证。

在独立工程副本中完成了 `npm ci`、`npm run build`、`cargo check --locked` 与 Rust 单测目标编译。Rust 编译器保留了现有警告。归档中的搜索结果 HTML 测试样例已替换历史签名参数，对应解析用例通过。

## 制作应用安装包

macOS 在应用目录执行以下命令。保持前述原生库环境变量有效。

```bash
INSTALL=0 ./scripts/build-mac.sh
```

产物路径为 `src-tauri/target/release/bundle/macos/Stype.app` 和 `src-tauri/target/release/bundle/dmg/`。脚本的默认安装模式会替换本机应用并重置两项权限。上面的 `INSTALL=0` 仅生成制品。缺少 Developer ID 时走本地 ad-hoc 签名；正式分发回到 AppOps 控制机完成签名、公证和更新包签名。

Windows x64 在已安装 Visual Studio C++ 工具链（含 x86/x64 组件）、Windows SDK、Node/npm、Rust 和 WebView2 Runtime 的机器上构建。从包根 PowerShell 设置本机归档缓存（先放入上文的 Windows 原生库），再运行项目脚本：

```powershell
$env:SHERPA_ONNX_ARCHIVE_DIR = (Resolve-Path .\build-deps\sherpa-onnx-archives).Path
Set-Location .\openless-all\app
.\scripts\windows-package-msvc.cmd
```

Windows 打包脚本编译 x86 和 x64 两份 TSF IME DLL，收集 MSI 与便携 ZIP 到 `.artifacts\windows-msvc`。安装、系统热键、输入法切换与目标应用插入须在 Windows 上检查。Windows 的 MSI 修复和 CI 签名约束见根目录 `AGENTS.md`。

## 代码和发布入口

| 接手工作 | 文件或记录 |
|---|---|
| 追踪一次听写 | `src-tauri/src/coordinator.rs`、`coordinator/dictation.rs`、`asr/`、`insertion.rs`、`persistence.rs`（后四项均在 `src-tauri/src/` 下）。 |
| 改页面或 IPC | `src/App.tsx`、`src/pages/`、`src/lib/ipc.ts` 与 `src/lib/types.ts`。Rust 端注册在 `src-tauri/src/lib.rs`，命令实现见 `commands.rs`。 |
| 助手、截图、朗读 | `src-tauri/src/assistant/`、`screenshot.rs`、`speech.rs` 与相应前端页。[语音助手记录](2026-07-08-voice-assistant-full-handoff.zh-CN.md) · [截图记录](2026-07-07-handoff-screenshot-suite.zh-CN.md) |
| 维护安装版与官网 | 应用内 `.appops/stype.json` 和 `scripts/` 中的构建、签名、网站发布及验证脚本。交接包根目录的 `website/` 提供生效的官网静态源。换发布机时先将 AppOps 清单的项目根、官网目录与签名配置指向本机可用位置。[官网运维](2026-07-16-stype-official-website-appops-existing.zh-CN.md) · [更新源](2026-07-16-private-updater-source.zh-CN.md) |
| 区分源码和安装版 | `zz.morewater.top` 用于此次项目交接。正式 Stype 应用由原 `stype` 项目分发，官网为 `stype.morewater.top`。制作工程快照无需变更应用版本或客户端 updater。 |

旧索引中的进程号、二进制散列、用户偏好、回滚路径和测试计数对应各自日期。需要复验某项历史决策时，按日期查阅同目录专题文件；恢复这份源码快照时使用本文中的相对路径与版本。
