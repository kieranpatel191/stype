# Stype v0.6 Gate Implementation Report

**日期:** 2026-05-18
**范围:** v0.6 Release Truth Gate、Latency Lane Gate、Expert Style-Pack Output Gate。
**结论:** P0 门禁脚本已落地；当前 `/Applications/Stype.app` 已覆盖为本轮新 bundle，并通过安装包一致性 gate。v0.6 真实 smoke 仍需要用户真人输入验证。

## 1. 已实现门禁

### 1.1 安装包一致性

新增脚本：

```bash
npm run check:installed-bundle -- --local src-tauri/target/release/local-bundle/macos/Stype.app --installed /Applications/Stype.app
```

脚本会输出：

- local / installed app path
- `CFBundleIdentifier`
- version
- binary SHA256
- `codesign --verify`
- CDHash
- signature / TeamIdentifier
- running process path
- `installedMatchesLocal`

安装前结果：

- local binary SHA256: `e91bd678cf3676b42672b11a44e74147d8a8c3d8e526ac8fd1c0951442a92cf7`
- installed binary SHA256: `8c0c94719d64a9334d0a3edce3cbf558250ee7c622a75ad519ca93b6407d4d5f`
- local CDHash: `42f76b2e784b7f8fcd91cc172e6d41514ba6f6dc`
- installed CDHash: `1df2fa294b220e3b06300f60a60046d02370171e`
- installedMatchesLocal: `false`
- bundleIdentifiersMatch: `true`

覆盖安装后结果：

- local binary SHA256: `048a48f4fe3c67b043e6e9bb52a4fdf7d4fe2726db53583b697c45744200f413`
- installed binary SHA256: `048a48f4fe3c67b043e6e9bb52a4fdf7d4fe2726db53583b697c45744200f413`
- local CDHash: `58aaa4052bb55166f05f1bd558babcbb58483b0d`
- installed CDHash: `58aaa4052bb55166f05f1bd558babcbb58483b0d`
- installedMatchesLocal: `true`
- runningPath: `/Applications/Stype.app/Contents/MacOS/Stype`
- backup: `~/Documents/New project 2/stype-app-backups/Stype.app-20260518-234839`

严格门禁命令：

```bash
npm run check:installed-bundle -- --local src-tauri/target/release/local-bundle/macos/Stype.app --installed /Applications/Stype.app --require-match
```

安装前预期失败：

```text
installed bundle gate failed: installed binary hash does not match local bundle
```

### 1.2 分 lane 延迟统计

增强脚本：

```bash
npm run check:latency-baseline -- --group-by=lane
```

新增能力：

- `--group-by=lane`
- `--group-by=stylePack`
- `--recent=N`
- `--require-fields=...`
- `--max-p50=FastRaw.firstInsertMs:800`
- `--max-p95=FastRaw.firstInsertMs:1600`

当前全量 History 分组结果：

| lane | sessions | firstInsert p50 | firstInsert p95 | 结论 |
|---|---:|---:|---:|---|
| FastRaw | 46 | 552ms | 954ms | 带新字段样本较少，但快路径具备基础 |
| Light | 14 | 2761ms | 2963ms | 智能路径明显更慢 |
| Expert | 9 | 3772ms | 6443ms | 必须显式标记为专家慢路径 |

当前最新 20 条样本严格字段门禁会失败，因为最新样本缺 `micReadyMs/asrFirstPartialMs/firstInsertMs`。现在安装版已经一致，下一步必须重新 smoke，不能拿旧数据验收 v0.6。

### 1.3 专家包输出门禁

新增脚本：

```bash
npm run check:expert-style-pack-output -- --fixture evals/expert-style-pack-cases.zh-CN.json
```

新增 fixture：

```text
evals/expert-style-pack-cases.zh-CN.json
```

当前 fixture 结果：

```text
cases=4
expectationsMet=4
failures=0
```

脚本检查：

- `编程 Agent Brief` 必须包含固定工程 Brief 字段。
- `网页设计 Brief` 必须包含设计/前端字段。
- `视效 Prompt 专家` 必须包含画面控制字段。
- 普通一句话润色不能冒充专家 Brief。

### 1.4 Settings 版本说明

已把 Settings → 关于 / 版本说明从旧的 `v0.4 友好试用版` 更新为 `v0.6 验证门禁版`。

现在版本说明会直接解释：

- 安装包一致性 Gate
- 分路径速度基线
- 专家包格式门禁
- 真实 Smoke 标准
- 专家路径显性化
- 权限身份边界

## 2. 仍未完成

- 未产生安装新包后的 20 条新 latency 样本。
- 未把 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator` 写入 Rust 主链路。
- 未更新 Result Card / Overview 的 v0.6 readiness 状态。

## 3. 下一步

1. 做 3 次 Raw、3 次 Light、3 次 `编程 Agent Brief`、2 次带历史上下文 Expert 真人 smoke。
2. 跑 latency lane gate 和 expert history gate。
3. 再进入 UI 可见化和 Rust 主链路合同化。
