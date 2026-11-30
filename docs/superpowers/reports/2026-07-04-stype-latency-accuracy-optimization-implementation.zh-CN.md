# Stype 语音链路速度/准确性优化实施报告

日期：2026-07-04

## 结论

本次优化已经完成到本地可构建、可打包、可回滚的工程版本。核心策略不是牺牲纠错换速度，而是把“用户可感知等待”前移到胶囊预览，同时保留最终写入前的个人词库、纠错规则、自动场景识别和专家包输出契约。

本地可用包：

`~/Documents/New project/openless/openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`

此包未自动覆盖 `/Applications/Stype.app`。

## 回滚备份

开工前备份位置：

`~/Desktop/Stype-rollback/stype-pre-opt-20260704T181943`

备份内容：

- `source/`：源码快照，排除 `node_modules/` 与 Rust `target/`
- `openless-all-refs.bundle`：Git refs bundle
- `tracked-working-tree.diff`：开工前 tracked diff
- `git-status-short.txt`、`git-head.txt`、`git-branch.txt`、`git-diff-stat.txt`
- `source-file-manifest.txt`、`SHA256SUMS`
- `RESTORE.zh-CN.md`
- `verify-backup.sh`

复检结果：

```text
openless-all-refs.bundle: OK
tracked-working-tree.diff: OK
backup ok: ~/Desktop/Stype-rollback/stype-pre-opt-20260704T181943
```

备份大小：`163M`

## 实施范围

已落地：

- 增加 `firstVisiblePreviewMs`、`sceneRouteMs`、`streamGuardReason`、`correctionOutcome` 等延迟与链路观测字段。
- 胶囊在 ASR 最终文本出来后先显示“已识别：...”预览，但不提前写入目标应用。
- 新增 StreamGuard：仅在不会破坏个人词库、纠错规则、自动场景识别和专家包契约时允许流式写入。
- 自动场景识别增加快路径：翻译模式或全局关闭时跳过不必要的 pack/rule 读取与路由。
- 专家包链路保持 final-only，不把 LLM delta 流式写进目标应用。
- 修复 `format-only repair` 的文档/实现冲突：只规范已有且有内容的编号标题，不补空标题、不伪造结构。
- Result Card 展示预览、ASR、场景路由、首 token、LLM 完成、StreamGuard 原因和纠错结果。
- 补静态契约脚本：`npm run check:latency-accuracy-optimization`。

明确未做：

- 未改动 ASR/LLM provider key。
- 未改动 bundle id、Keychain、TCC 权限或系统安装版。
- 未默认把 partial/delta 写入目标 App。
- 未关闭个人词库、纠错规则、场景识别或专家包。

## 验证记录

通过的验证：

```text
npm run check:latency-accuracy-optimization
npm run check:expert-style-pack-output
npm run check:scene-recognition-router
npm run check:i18n-visible-copy
npm run check:phase23-static-contracts
node scripts/check-latency-baseline.mjs --recent=30 --group-by=lane
cargo test --manifest-path src-tauri/Cargo.toml style_pack_format -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml streaming_insert -- --nocapture
cargo test --manifest-path src-tauri/Cargo.toml scene_recognition -- --nocapture
npm run build
cargo build --manifest-path src-tauri/Cargo.toml --release
npm run package:macos-local
git diff --check
```

关键结果：

- 专家包 fixture：`expectationsMet=14`，`failures=0`
- 场景识别路由 fixture：`21 cases passed`
- `style_pack_format`：`4 passed`
- `streaming_insert`：`6 passed`
- `scene_recognition`：`21 passed`
- 前端生产构建通过
- release 二进制构建通过
- 本地 `Stype.app` 已生成，并通过脚本内置 `codesign --verify`

本地包信息：

```text
path=~/Documents/New project/openless/openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app
size=26M
bundleIdentifier=com.openless.app
version=1.3.2-1
binarySha256=a7cff078cad355b7cfbdae083c7380d61ac9d7546b4a8e02651f3d607529b089
```

## 风险边界

- 当前验证没有做真实麦克风人工 smoke，因此“真实网络、真实 ASR、真实 LLM、真实目标 App 粘贴”的体感延迟还需要用本地包启动后验证。
- 旧历史记录没有新 telemetry 字段，`check-latency-baseline` 会显示旧样本缺失 `firstVisiblePreviewMs` / `sceneRouteMs`，这是兼容预期；新会话会开始写入。
- Rust 编译仍有项目既有 warning，主要是 unused/dead_code 类噪声；本次没有扩大清理，避免引入无关重构风险。

## 验收标准状态

- 速度：已通过胶囊预览减少用户感知等待，并增加首 token/场景路由观测。
- 效率：场景关闭和翻译模式跳过不必要路由。
- 准确性：最终写入仍经过个人词库、纠错规则和 LLM polish。
- 自动化：自动场景识别保留，且不会被流式写入绕过。
- 专家包：专家包仍走 final-only，并保留输出结构契约验证。
- 精准纠错：个人词库和纠错规则会阻止流式写入，避免提前写入未纠错内容。
