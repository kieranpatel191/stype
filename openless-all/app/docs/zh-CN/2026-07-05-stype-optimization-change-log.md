# Stype 优化与修改调整总表

日期：2026-07-05
用途：把 2026-07-04 到 2026-07-05 的关键优化、架构调整、验证结果和剩余风险集中到一份可审查文档。

## 1. 当前权威版本

- App：`/Applications/Stype.app`
- 本地包：`src-tauri/target/release/local-bundle/macos/Stype.app`
- SHA256：`a261f851d06a843b8b671d383d94f7487d36be8f4f2c31b952d50bf05a9b8d32`
- 回滚 App：`~/Documents/New project/openless/openless-all/stype-app-backups/Stype-before-snippet-scene-audit-20260704-232631.app`
- 配置回滚：`~/Library/Application Support/OpenLess/style-packs.json.backup-20260704122343-simple-speed-budget`

## 2. 优化总览

| 板块 | 改动 | 目的 | 状态 |
|---|---|---|---|
| 模型配置 | ASR 保持新链路，LLM 回到旧快模型 | 保持 ASR 能力，同时降低专家包延迟 | 已完成 |
| 专家包输出预算 | 降低部分长专家包默认输出长度 | 缩短等待，减少超时 | 已完成 |
| 场景识别 | 增加编程上下文保护 | 降低编程任务误跳网页设计 | 已完成 |
| 建议模式 | `Cmd+Shift+Enter` 采纳建议并重写 | 建议可快速变成行动 | 已完成 |
| 托盘专家包 | 补齐内置模式和专家包选择显示 | 让当前模式可见可控 | 已完成 |
| 原文后悔药 | `Cmd+Shift+0` 切回 raw 并重放 | 给专家包输出提供回退 | 已完成 |
| 输出长短 | `Cmd+Shift+1..7` 直接指定档位 | 替代更短/更长相对调节 | 已完成 |
| 常用片段 | 命中提示、确认、放弃回退 | 片段与自动场景互补 | 已完成 |
| 个人词库作用域 | 回退/重写使用原始目标 App | 避免浮窗抢前台导致词库失效 | 已完成 |
| 压力验证 | 场景识别脚本支持 `--stress` | 锁住回退与路由行为 | 已完成 |

## 3. 关键设计取舍

### 3.1 不做 LLM 路由

原因：

- 用户核心要求是速度、准确、自动化并存。
- LLM 路由会增加每次输入前置等待。
- 当前误判主要集中在编程上下文中的 UI 词，可以用本地规则解决。

结果：

- 场景识别保持本地确定性。
- 通过 fixture 和压力脚本验证。
- 后续新增专家包时，继续扩展规则和样本。

### 3.2 常用片段不并入专家包

原因：

- 片段是轻量命令模板，适合直接插入。
- 专家包是深度改写/生成层，需要 LLM。
- 二者混成一个层会让状态回退和用户预期变复杂。

结果：

- 片段命中后先让用户确认。
- 确认：插入片段。
- 放弃：回到原始听写，继续自动识别或普通链路。

### 3.3 输出长度改为绝对档位

原因：

- “更短/更长”相对调节不直观，用户不知道当前已经调到哪一档。
- 1-7 档能一次表达明确意图。

结果：

- 保留旧字段做兼容。
- UI 和运行时主入口切到 1-7。
- 档位一次性生效，用完清空。

### 3.4 原文后悔药不自动删除旧输出

原因：

- 跨任意 App 自动删除上一段文本风险高。
- 当前没有可靠的可回滚插入范围追踪。

结果：

- 有选区时替换选区。
- 无选区时在光标处插入。
- 后续若要自动替换，需要先实现插入范围追踪。

## 4. 已修复问题

| 问题 | 根因 | 修复 |
|---|---|---|
| 专家包慢 | 新 LLM 模型和长输出导致等待放大 | LLM 回旧快模型，降低部分输出预算 |
| 编程时误跳网页设计 | UI 词在编程上下文中得分过高 | `coding_context_guard` 保护编程专家包 |
| 片段放弃后不回自动识别 | 片段和场景识别状态没有完整恢复 | 放弃后用原始上下文重建 fallback plan |
| 放弃片段可能丢专家包 | fallback 没保存基础 style pack | pending snippet 保存 `base_style_pack_id` |
| 个人词库 app 作用域可能失效 | 浮窗/胶囊抢前台后重新抓 front app | 手动重写和回退优先用 source app context |
| 片段热键重复 resolved | hotkey bridge 和 confirm/dismiss 都发完成事件 | 去掉桥接层重复 emit |
| `coordinator.rs` 不可达 warning | 平台 `cfg` 写法不严谨 | Windows 分支 `Ok(())` 加 `cfg(target_os = "windows")` |

## 5. 验证矩阵

| 验证 | 结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo check` | 通过；仍有既有未用代码 warning |
| `cargo test pending_snippet_fallback --lib` | 3 passed |
| `cargo test scene_recognition --lib` | 24 passed |
| `cargo test snippet --lib` | 7 passed |
| `npm run check:scene-recognition-router -- --stress` | 23 路由用例 + 3 片段回退用例，2000 轮通过 |
| `npm run check:latency-accuracy-optimization` | 通过 |
| `npm run tauri -- build --bundles app` | 通过 |
| `npm run package:macos-local` | 通过 |
| `npm run check:installed-bundle` | 通过 |
| `codesign --verify --deep --strict --verbose=2 /Applications/Stype.app` | 通过 |

## 6. 当前不宣称通过的项

- 没有在 2026-07-05 文档收口阶段重新做真人语音 smoke。
- `npm run check:phase23-gate` 未作为硬通过项，因为旧 human-smoke runbook 固定 hash `51288e...` 与当前安装 SHA 不一致，且历史未提交文档/备份文件存在 whitespace hygiene 问题。
- 没有清理整个 dirty worktree，因为里面包含大量前序改动和历史文档，不能在本轮随手删除或重排。

## 7. 后续优化路线

### P0：回归与接手

- 在另一台电脑上按 handoff index 完成安装、配置和最小 smoke。
- 更新旧 human-smoke runbook 的 hash 或生成新的 2026-07-05 smoke runbook。
- 分组整理 dirty worktree，避免未来提交混入无关改动。

### P1：专家包体感

- 胶囊/浮层流式预览专家包生成进度。
- 长专家包 12-15 秒超时提示，支持继续等待或 Raw 保留。
- 为短专家包探索安全流式插入。

### P2：自动识别可解释性

- 在 UI 或 History 中显示“为什么推荐这个专家包”。
- 增加用户手动选择短期记忆，连续手动选择可提高该专家包权重。
- 收集更多误判样本写入 `evals/scene-recognition-router-cases.zh-CN.json`。

## 8. 关联文档

- `docs/zh-CN/2026-07-05-stype-final-prd.md`
- `docs/zh-CN/2026-07-05-stype-hld.md`
- `docs/zh-CN/2026-07-05-stype-cross-machine-handoff-index.md`
- `docs/zh-CN/2026-07-04-stype-current-handoff.md`
