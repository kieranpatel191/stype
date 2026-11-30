# Stype 主线交接报告

**日期:** 2026-05-21  
**仓库:** `~/Documents/New project/openless`  
**应用目录:** `openless-all/app`  
**当前分支:** `codex/stype-personal-accuracy-foundation`  
**定位:** v0.6+ 智能输入候选版，可本机和局域网真实测试；公开发布前仍需分 lane 样本、强类型专家门禁和工作树收口。

## 1. 一句话状态

Stype 已经不只是“语音转文字 + 润色”。当前主线已经具备：本地优先听写、Doctor/首次测试、History/Vocab 学习流、Result Card、专家角色卡 v2、6 个内置专家包、用户自定义专家兼容、场景识别关闭/建议/自动、7 档输出长度滑杆、本机覆盖安装验证、`test-mac-a` 局域网 Mac mini 部署验证。

但它还不能被称为公开发布版：工作树尚未拆分整理，专家格式仍主要靠 prompt/fixture，分 lane 速度样本不足，局域网包是 ad-hoc 签名。

## 2. 当前能力总览

### 基础输入

- Raw 输入链路可用。
- 麦克风、辅助功能、热键、目标应用插入都已进入 Doctor/日志可观测路径。
- `rawTranscript` 保留 ASR 原文，不被个人词条或 LLM 覆盖。
- 默认日志已避免记录完整口述正文、ASR JSON 和 LLM response body。

### 智能输入层

- Result Card 区分 `inserted / pasteSent / copiedFallback / failed`。
- History 保存风格包 snapshot、上下文证据、场景识别路线。
- History 重写是“重写并复制”，不覆盖历史、不自动上屏。
- History -> Vocab 避免把专家扩写误判成听错词学习候选。

### 专家角色卡 v2

- 内置专家包 6 个：
  - `编程 Agent Brief`
  - `网页设计 Brief`
  - `视效 Prompt 专家`
  - `聊天/社交回复专家`
  - `PRD/产品需求专家`
  - `职业制片人`
- `StylePack.expertProfile` 可选；旧包继续旧行为。
- 用户自定义专家包支持角色卡、触发词、场景规则、导入导出。
- 聊天/社交专家现在定位为“直接生成可发送正文”，不是给建议。
- 输出长度滑杆 1-7 档进入 runtime prompt。
- 手动专家包和滑杆优先于前台 App 语境。

### 场景识别

- 全局模式：关闭 / 建议 / 自动。
- 单包模式：跟随全局 / 关闭 / 建议 / 自动。
- 规则支持 App 场景、触发词、排除词、置信度。
- 默认全局关闭，不影响普通输入速度。
- Result Card / History 可展示场景识别是否应用或建议。

### 本机和局域网部署

- 本机 `/Applications/Stype.app` 已覆盖安装当前包。
- 本机 local bundle / installed app / running process hash 一致。
- `target-mac.example` 已部署同 hash 版本。
- 远端已同步 preferences、style packs、vocab presets 和 Keychain credentials。
- 远端真实日志证明 ASR、LLM、专家包、插入链路都跑通过。

## 3. 关键证据

### 本机安装一致性

```text
localBinarySha256=ce9af6367b0129c76ce524e24a7735e3435668b03bbcfda521c7c1bbe111fb42
installedBinarySha256=ce9af6367b0129c76ce524e24a7735e3435668b03bbcfda521c7c1bbe111fb42
installedMatchesLocal=true
runningPath=/Applications/Stype.app/Contents/MacOS/Stype
```

### 远端 `test-mac-a` 真实链路

```text
REMOTE_APP_HASH=ce9af6367b0129c76ce524e24a7735e3435668b03bbcfda521c7c1bbe111fb42
Accessibility status = Granted
AVAudioApplication.recordPermission -> Granted
ASR connected
server response final_frame=true
polish_streaming provider=ark model=doubao-1-5-lite-32k-250115
polish stream done; chars=510
insertion result: Inserted
```

### 当前门禁

```text
npm run build
npm run check:installed-bundle -- --require-match
npm run check:expert-style-pack-output
npm run check:scene-recognition-router
npm run check:style-pack-session-snapshot
npm run check:i18n-visible-copy
npm run check:privacy-logs
npm run check:latency-baseline
git diff --check
cargo test style_pack_migration --lib
cargo test scene_recognition --lib
cargo test expert_output_length_instruction_overrides_app_context_shortness --lib
cargo test human_expression_output_length_can_expand_to_long_reply --lib
```

本轮结果全部通过。Rust targeted tests 仍输出既有 warnings，未清零。

## 4. 当前不干净的地方

### 工作树

工作树非常脏，包含：

- 品牌图标和 Tauri 图标更新。
- ASR/LLM、Coordinator、Persistence、StylePack、SceneRecognition、ResultCard、History、Settings、Style 页等大量代码改动。
- 新增脚本：安装包一致性、场景识别、专家包输出、隐私日志、延迟基线、LAN 打包等。
- 新增文档：计划、报告、安装说明、架构、发现清单。
- 新增 evals 和测试 helper。

建议下一轮不要直接继续堆功能，先按主题分组审 diff，再拆 commit 或至少做阶段性备份。

### 文档

本轮已同步：

- `task_plan.md`
- `findings.md`
- `architecture.md`
- 本交接报告

仍可能滞后：

- v0.5/v0.6 旧验收报告中部分“待安装 / 待 smoke”措辞已被后续真实安装覆盖，但没有逐份回写。
- Style 页完整 i18n 迁移仍未完成。
- 公开发布 checklist 尚未和签名/公证流程合并。

### 测速证据

`check:latency-baseline` 当前能跑，但历史样本混合了 Raw/Light/Expert，不能证明默认路径速度提升。当前历史概览：

```text
sessions=128
micReadyMs samples=73 missing=55 p50=103ms p95=114ms
asrFirstPartialMs samples=66 missing=62 p50=1392ms p95=2296ms
firstInsertMs samples=66 missing=62 p50=2170ms p95=12570ms
insertDoneMs samples=119 missing=9 p50=1296ms p95=7801ms
```

结论：速度字段 producer 已经存在，但发布判断必须采集新的分 lane 真人样本。

## 5. 推荐下次推进顺序

1. **冻结当前可试用状态**
   - 跑 `npm run check:installed-bundle -- --require-match`。
   - 确认本机 `/Applications/Stype.app` 仍是当前 hash。

2. **真人分 lane 验证**
   - Raw 3-5 条。
   - Light/基础润色 3-5 条。
   - Expert 3-5 条，至少覆盖 `编程 Agent Brief` 和 `聊天/社交回复专家`。
   - 单独记录 p50/p95，不混算。

3. **专家格式强类型化**
   - 引入轻量 `StylePackExecutionPlan`。
   - 引入 `ProjectContextCapsule`，避免历史输出污染专家格式。
   - 引入 `FormatValidator`，失败时在 Result Card/History 显示安全摘要。

4. **Style 页收口**
   - 角色卡文案迁入 i18n。
   - `check:i18n-visible-copy` 扩大扫描到 Style 页。
   - 确认用户新建/导入/导出自定义专家包不丢字段。

5. **工作树清理**
   - 按主题拆 diff：部署、专家系统、场景识别、History/ResultCard、UI/i18n、图标品牌、文档。
   - 不要顺手清 unrelated warnings。

6. **发布准备**
   - ad-hoc LAN 测试包继续用于内测。
   - 公开发布前补 Developer ID 签名和 notarization。
   - Keychain 迁移不要依赖 SSH 注入；优先 UI 配置或正式签名后的 Keychain ACL。

## 6. 不要误判的点

- 自动场景识别默认是关闭的；前台 App 语境不是自动场景识别。
- 如果用户手动选择专家包，专家包和滑杆优先于 App 语境。
- Expert 慢不是默认输入慢；必须分 lane 解释。
- `check:latency-baseline` 通过只代表脚本可读历史，不代表速度达标。
- `check:expert-style-pack-output` 是 fixture gate，不是完整运行时 FormatValidator。
- 局域网远端 Keychain 全量同步已经做过，但这不是公开分发方案。

## 7. 推荐入口文件

- 主计划：`task_plan.md`
- 发现清单：`findings.md`
- 架构边界：`architecture.md`
- v0.6 方案：`docs/superpowers/plans/2026-05-18-stype-v06-verification-and-two-lane-optimization.md`
- 场景识别方案：`docs/superpowers/plans/2026-05-19-stype-scene-recognition.md`
- LAN 安装说明：`docs/stype-lan-test-install.zh-CN.md`
- 当前交接：`docs/superpowers/reports/2026-05-21-stype-mainline-handoff.zh-CN.md`
