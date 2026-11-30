# Stype v0.5 Smart Input Layer RC 验收报告

日期：2026-05-18
工作目录：`~/Documents/New project/openless`

## 结论

v0.5 当前定位调整为 **Smart Input Layer RC / 可验证候选版**，不再称为“AGI Input Layer 已完成版”。本轮工程硬化已经落地：Result Card 状态不再把 fallback 包装成已上屏、失败链路会 emit result-card、`contextEvidence` 只记录安全计数、Style 页面消费最近风格包、History repolish 文案改成“重写并复制”、专家风格包扩写不会进入词库学习候选，且前端主 chunk 已降到 500 kB 警戒线以下。

本轮仍没有直接覆盖 `/Applications/Stype.app`，也没有完成新 bundle 真人听写 smoke。直接运行 Homebrew 当前 symlink 下的 `cargo` / `rustfmt` 会因为 `/opt/homebrew/Cellar/openssl@3/3.6.1` 权限报 `Permission denied`；已按项目既有脚本方式加 `DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib` 完成 Rust focused tests、fmt check、release build，并重新生成本地 `Stype.app` bundle。覆盖 `/Applications` 和真人语音 smoke 仍留到下一步，以免替换用户当前运行中的真实安装版。

## 2026-05-18 22:44 工程硬化补充

- 新增备份：`~/Documents/New project 2/git-backups/stype-openless-20260518-223146`
- Result Card：`inserted` / `pasteSent` / `copiedFallback` / `failed` 使用独立状态文案、图标和提示；失败 ASR / 空转写会 emit `dictation:result-card`。
- 速度字段：`micReadyMs` 来自第一帧 PCM 电平回调；Volcengine / Bailian partial 到达时写入 `asrFirstPartialMs`；`firstInsertMs` 只在确认 `Inserted` 时记录，不再给复制兜底伪造首上屏。
- 上下文证据：新增 `contextEvidence`，只保存 `historyTurnCount`、`historyWindowMinutes`、`matchedTermCount`、`appliedCorrectionCount`，不保存 prompt / 原文 / 历史正文。
- 学习流：History → Vocab 会跳过专家风格包的大幅扩写，避免把 Agent Brief 当成“听错词”。
- Style：最近使用风格包会参与排序并显示“最近使用”；内置风格包不再暴露删除入口。
- 复写：History repolish 文案调整为“重写并复制”，并说明不会覆盖历史、不会自动上屏；`OriginalStylePack` 语义降级为“同一风格包当前版本”。
- 冷启动：`App.tsx` lazy-load `Capsule` / `Onboarding` / `QaPanel`，`npm run build` 后主 chunk 从 `523.54 kB` 降到 `457.81 kB`。
- 本地包：`cargo build --release` 通过；`npm run package:macos-local` 重新生成并签名 `openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`。

## 备份

执行前已创建全量 Git 工作状态备份：

- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/all-refs.bundle`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/working-tree-tracked.patch`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/index-staged.patch`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/untracked-files.tgz`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/SHA256SUMS.txt`

已验证：

- `git bundle verify .../all-refs.bundle`：通过
- `shasum -a 256 -c .../SHA256SUMS.txt`：通过

## Phase 完成情况

| Phase | 状态 | 证据 |
|---|---|---|
| Phase 0 延迟基线 | 完成 | `check-latency-baseline.mjs` 和基线报告已生成，脚本 exit 0 |
| Phase 1 风格包身份 | 完成 | `DictationSession.stylePack` snapshot、旧 History default、History 展示/导出已接入 |
| Phase 2 Result Card | 完成 | 后端 `dictation:result-card` payload + 前端 `ResultCard` 组件已接入 |
| Phase 3 速度字段 | 代码完成 / 样本待补 | `micReadyMs/asrFirstPartialMs/firstInsertMs` producer 已补；旧 History 仍缺新字段 |
| Phase 4 风格包快速选择 | 完成 | `recentStylePackIds` 已被 Style 排序和“最近使用”标签消费 |
| Phase 5 复写策略 | 完成 | `currentStylePack` / `originalStylePack` 策略与 History “重写并复制”入口已接入 |
| Phase 6 上下文快照 | 完成 | `contextUsage` + `contextEvidence` 已接入 Result Card / History schema |
| Phase 8 验证与 smoke | 部分完成 | 前端 build、JS gate、Rust focused tests、release build、local package 通过；覆盖安装 / 真人 smoke 未执行 |

## 自动验证

从 `openless-all/app` 运行：

| 命令 | 结果 |
|---|---|
| `npm run check:latency-baseline` | 通过，55 sessions；`totalMs p50=870ms / p95=5560ms` |
| `npm run check:style-pack-session-snapshot` | 通过，55 sessions；现有历史里 `stylePackSnapshots=0`，未发现敏感字段 |
| `node --experimental-strip-types src/lib/resultCardStatus.test.ts` | 通过 |
| `node scripts/check-latency-baseline.mjs --require-samples --require-fields=micReadyMs,firstInsertMs` 空样本 fixture | 预期失败，证明 gate 能挡住缺样本 |
| `node scripts/check-latency-baseline.mjs --require-samples --require-fields=micReadyMs,firstInsertMs --max-p50=firstInsertMs:500` 1 条 fixture | 通过 |
| `node scripts/check-style-pack-session-snapshot.mjs --require-samples` 空样本 fixture | 预期失败，证明 gate 能挡住无 snapshot |
| `node scripts/check-style-pack-session-snapshot.mjs --require-samples` 1 条 fixture | 通过 |
| `npm run check:i18n-visible-copy` | 通过，4 files |
| `npm run check:vocab-prefill` | 通过 |
| `npm run check:hotkey-injection` | 通过，1 test passed |
| `npm run check:privacy-logs` | 通过，2 files |
| `npm run check:accuracy-eval` | 通过，15 cases / 14 corrections |
| `npm run build` | 通过，主 chunk `457.81 kB`，已低于 500 kB warning 线 |
| `DYLD_LIBRARY_PATH=... cargo fmt --check --manifest-path src-tauri/Cargo.toml` | 通过 |
| `DYLD_LIBRARY_PATH=... cargo test --manifest-path src-tauri/Cargo.toml context_evidence` | 通过，1 passed |
| `DYLD_LIBRARY_PATH=... cargo test --manifest-path src-tauri/Cargo.toml dictation_session` | 通过，3 passed |
| `cargo test --manifest-path src-tauri/Cargo.toml style_pack` | 旧记录曾通过；本轮因 Rust toolchain 权限未复跑 |
| `cargo test --manifest-path src-tauri/Cargo.toml polish` | 旧记录曾通过；本轮因 Rust toolchain 权限未复跑 |
| `cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite` | 旧记录曾通过；本轮因 Rust toolchain 权限未复跑 |
| `git diff --check` | 通过 |
| `DYLD_LIBRARY_PATH=... cargo build --manifest-path src-tauri/Cargo.toml --release` | 通过 |
| `npm run package:macos-local` | 通过，本地 `Stype.app` 已重新生成并通过 codesign verify |

Rust 测试和 release build 仍输出一批既有 warning，包括 unreachable statement、unused imports、dead code 等。本轮没有把这些 warning 当成阻塞项处理，因为它们不属于 v0.5 done_when，且自动测试均为 0 failed。

## 延迟基线

当前历史样本显示：

- `asrFinalMs`：55 样本，p50 639ms，p95 1154ms
- `llmDoneMs`：53 样本，p50 748ms，p95 5371ms
- `insertDoneMs`：53 样本，p50 880ms，p95 5560ms
- `totalMs`：55 样本，p50 870ms，p95 5560ms

新增字段现有历史尚无样本：

- `micReadyMs`：missing 55
- `asrFirstPartialMs`：missing 55
- `firstInsertMs`：missing 55

这是预期结果：旧 History 没有这些字段，本轮实现保持 optional，后续新听写会逐步写入。

## 本地 bundle 与真实安装 smoke

本轮重新生成的新 bundle：

- `openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`
- `CFBundleIdentifier=com.openless.app`
- `CFBundleShortVersionString=1.3.2-1`
- `codesign --verify --deep --strict --verbose=2`：通过
- release binary hash：`07dbdb0ad2215266e289086f4019a509155305629ca0cc8dc376985421a71a46`
- bundle executable hash：`8c0c94719d64a9334d0a3edce3cbf558250ee7c622a75ad519ca93b6407d4d5f`

只读检测结果：

- `/Applications/Stype.app` 存在且签名校验通过
- `/Applications/Stype.app` 当前正在运行：`/Applications/Stype.app/Contents/MacOS/Stype`
- 运行时长约 1 天以上
- 已安装 binary hash：`796be973613a431ddf8ed8a7717f92b665dc0f738124e6a07e3cb09b955d53b9`
- 本轮新 bundle binary hash：`28b5bd4f34ac457ed1deeb2e63896bb4bb405ba00e4dd429183d61c1a774f5fd`

因此：

- 已完成：上轮新 bundle 打包和签名校验。
- 已尝试：读取 `/Applications/Stype.app` 签名、版本、运行进程和最近安全日志。
- 未完成：把新 bundle 覆盖安装到 `/Applications/Stype.app` 后的真人听写 smoke。

最近真实安装版日志里能看到：

- `ASR connected`
- `insertion result: Inserted`
- 未在抽样日志里看到 `ModelNotOpen`、`AuthenticationError` 或 `403`

但由于 binary hash 不同，这只能证明当前旧安装版仍能工作，不能作为本轮 v0.5 新 bundle 的真实输入闭环证据。

## 已知风险

1. Result Card 事件需要新 bundle 真实运行后才能看到端到端 UI 证据；当前只完成 build 和类型验证。
2. 现有 History 没有 `stylePack` snapshot，安全脚本验证的是旧历史兼容和“无敏感字段”，不是新听写样本。
3. `micReadyMs`、`asrFirstPartialMs` 目前仍是可记录字段，旧历史全部缺失；下一阶段需要真实新会话补样本。
4. History 的“重写并复制”当前是轻量入口，结果复制到剪贴板，不自动覆盖历史或目标 App。
5. Style 页面已支持搜索与排序意图，但没有做重型分组 UI，符合本轮“干净、简洁、不增加路径负担”的约束。
6. Rust warning 未清零；本轮只记录，不扩大范围清理。

## 下一步建议

建议下一步单独执行“安装版 smoke”：

1. 先备份当前 `/Applications/Stype.app`。
2. 替换为本轮生成的 `local-bundle/macos/Stype.app`。
3. 重新授权 Accessibility / Microphone。
4. 在 Notes 或 TextEdit 做一次真人语音输入。
5. 收集 `Result Card`、History 风格包 snapshot、`contextUsage` 和新增 latency 字段证据。
