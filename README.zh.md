<p align="center">
  <img src="openless-all/app/src-tauri/icons/128x128@2x.png" alt="Stype" width="144" />
</p>

<h1 align="center">Stype</h1>

<p align="center">
  <strong>本地优先的 macOS &amp; Windows AI 语音输入与桌面生产力增强套件（v1.4.0）</strong><br/>
  按一次快捷键自然说话，经毫秒级词库纠错、场景化专家润色与自学习记忆后，零损直写当前光标。
</p>

<p align="center">
  <a href="https://stype.sopc.club"><strong>🌐 官方网站与公证版下载 — stype.sopc.club</strong></a>
  &nbsp;·&nbsp;
  <a href="docs/README.md"><strong>📚 项目文档总导航（PRD / HLD / 研发与回滚）</strong></a>
  &nbsp;·&nbsp;
  <a href="README.md">English</a>
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/Stype-v1.4.0_Phase_4-1e3ba5?style=flat-square" />
  <img alt="license" src="https://img.shields.io/badge/License-MIT-2f855a?style=flat-square" />
  <img alt="macOS" src="https://img.shields.io/badge/macOS-12%2B_(Notarized)-1f425f?style=flat-square" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-10%2B_(TSF_IME)-0078d4?style=flat-square" />
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2-24c8db?style=flat-square" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-ce422b?style=flat-square" />
</p>

---

## 1. Stype 是什么？

**Stype** 基于开源项目 OpenLess（MIT `1.3.x` 分支）深度独立演进（Clean-Room MIT），旨在打造**思维速度级、越用越懂你、完全本地可控**的桌面语音生产力入口。

把光标放在 **Cursor、Claude、Codex、Antigravity、终端、Figma、Notion、飞书、微信或邮件** 的任意输入框里，按下全局快捷键说话：
- **不止是语音转逐字稿**：自动去口癖、补标点，或按当前前台应用自动切换为 **编程 Agent Brief / 产品 PRD / UI 设计 / 品牌运营 / 高情商回复** 等专业结构。
- **边复制报错边口述**：录音期间新按 `Cmd+C` 复制的报错日志自动在本地剥离敏感密钥并关联为润色上下文；录音期间新截的图自动加锁保护，绝不被剪贴板恢复冲掉。
- **越改越懂你（零额外云端耗时）**：文字上屏后 8 秒内你在输入框随手改掉的专有名词或删掉的 AI 套话，Stype 会在本地静默识别并供你一键沉淀到词库或长期风格记忆。
- **你说过的话绝不丢失**：云端异常静默回退原文，目标控件不可写自动回退系统剪贴板。

---

## 2. 核心文档导航（渐进式披露体系）

全仓文档采用 **L0 → L1 → L2 → L3** 四层渐进式披露组织，30 秒直达所需深度：

| 层级 | 核心文档 | 内容摘要 |
|---|---|---|
| **L0 总导航** | **[`docs/README.md`](docs/README.md)** · [`HANDOFF.md`](HANDOFF.md) | 角色速查表、新旧文档冲突裁决准则与里程碑交接入口 |
| **L1 产品与架构** | **[`docs/system/PRD.md`](docs/system/PRD.md)** · **[`docs/system/HLD.md`](docs/system/HLD.md)** · [`architecture.md`](architecture.md) | 八大能力域完整规格、六窗口权限拓扑、极速连说状态机与下一阶段重大结构重构路标 |
| **L2 研发与门禁** | **[`docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)** · [`AGENTS.md`](AGENTS.md) | 原生依赖就绪、Rust/TS 模块字典、IPC/CLI 接口与 10 项必过回归门禁 |
| **L3 进度与回滚** | **[`docs/system/PROGRESS_AND_ITERATION_LOG.md`](docs/system/PROGRESS_AND_ITERATION_LOG.md)** · **[`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`](docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md)** | 全阶段演进台账、Git 标签与仓库外离线快照一键无损回滚手册（历史归档见 [`ARCHIVE_INDEX.md`](docs/system/ARCHIVE_INDEX.md)） |

---

## 3. Stype v1.4.0（Phase 4 基线）八大核心能力

1. **极速听写、连说 FIFO 队列与零损直写**
   - 支持切换式、按住说话与双击锁定；支持**上一句仍在后台润色时立即按键连说下一句**（严格 FIFO 保序上屏）；`Light` 模式下干净超短句（`≤ 6` 字）免云端往返毫秒直通。
   - macOS 原生控件优先走 `AXSelectedText` 零剪贴板直写并读回校验；Electron/浏览器走多 UTI 完整快照粘贴与无损恢复；多显示器支持胶囊自动跟随当前鼠标所在屏幕。
2. **4 基础模式 + 8 内置行业专家包**
   - 内置原文、轻度润色、清晰结构（AI Prompt）、正式表达，以及编程、网页设计、视效、产品 PRD、影视制片、社交回复、时尚美术、品牌运营 8 套专家角色卡；支持 `Cmd+Shift+1..7` 单次输出长度调节、确定性格式校验修复与 `.zip` 资产包导入导出。
3. **全自动场景识别与 6 大类跨平台应用目录（`AppCatalog`）**
   - 内置 46 款常用桌面应用分类一键勾选，支持**无触发词纯应用自动切换风格**，并支持在录音中途按键单次临时跳过自动风格。
4. **个人准确性引擎与 `StyleMemory 2.0` 自学习闭环**
   - 本地毫秒级执行 App 作用域个人词库、`{num}` 参数化纠错与常用片段展开；结合**上屏后 8 秒焦点控件无感编辑观测**与结果卡原位编辑，本地 LCS 差分自动提炼词条替换、禁用词与应用专属语气。
5. **上屏速度与网络/代理智能体检仪（Speed & Proxy Doctor）**
   - 自动检测系统代理、Clash/Surge TUN 虚拟网卡、Fake-IP（`198.18.0.0/15`）及 macOS `IP_BOUND_IF` 物理网卡直连对比（精准识破 `redir-host` 透明劫持）；并发实测直连 vs 代理延迟、大模型首字（TTFT）与隐式思考损耗，并展示四段式 P50/P90 瀑布与 **LLM Prefix KV-Cache 前缀缓存省钱账本**。
6. **独立翻译听写与划词语音问答（QA）**
   - 支持独立翻译热键或录音中按 `Shift` 纯净直译上屏；`Cmd/Ctrl+Shift+;` 唤起划词语音问答面板，三级选区捕获（AX / 剪贴板快照 / 悬停离线 OCR）支持多轮追问与改写预览回填。
7. **多轮工具调用语音助手（Voice Assistant）**
   - 独立会话工作台，支持语音/文字/视觉看图问答、自定义技能（Skills）、长期记忆与受安全策略保护的本地工具调用。
8. **内置离线中英朗读（MeloTTS）与冻屏截图标注**
   - 随包内置中英混合离线 `MeloTTS`（基于 `sherpa-onnx`）+ 火山 TTS + 系统语音三级回退；支持快捷键一键冻屏选区框选批注。

---

## 4. 下载安装与快速构建

### 普通用户安装（macOS Apple Silicon 公证版）
1. 访问 **[stype.sopc.club](https://stype.sopc.club)** 下载已通过 Apple Developer ID 签名与公证的最新版 `Stype_1.4.0_aarch64.dmg`，拖入 `/Applications`（无需 `xattr` 绕过）。
2. 首次启动在系统设置授予**麦克风**与**辅助功能**权限（授权辅助功能后完全退出并重开一次 Stype 以激活原生 `CGEventTap` 全局热键）。
3. 在「设置」中填入云端 ASR / LLM 凭据（安全存入系统钥匙串）或启用本机离线 `Qwen3-ASR`，运行一次「上屏速度与代理体检」确认链路最优即可开始口述。

### 开发者源码构建

```bash
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd openless-all/app
npm ci

# 前端类型检查与多窗口分包构建
npm run build

# 后端零警告测试门禁
RUSTFLAGS="-D warnings" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib

# 构建本地签名 Stype.app（不覆盖 /Applications、不重置 TCC）
INSTALL=0 ./scripts/build-mac.sh
```

完整构建依赖、Windows MSVC + 双架构 TSF IME 打包与 10 大工程门禁请查阅 **[研发与门禁实战手册 `docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)**。

---

## 5. 开源致谢与许可证

- 本项目遵循 **MIT License**（见 [`LICENSE`](LICENSE)）。
- 诚挚感谢上游开源项目 OpenLess（`v1.3.x` MIT 阶段）的早期创作者、贡献者与社区奠定的跨平台 Tauri 语音输入基础。Stype 自 `1.3.x` 分叉后保持独立 MIT Clean-Room 演进。
