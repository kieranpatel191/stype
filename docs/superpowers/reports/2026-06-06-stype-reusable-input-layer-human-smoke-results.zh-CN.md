# Stype 可复用输入层真人 Smoke 结果记录

**日期:** 2026-06-06
**状态:** PENDING
**适用版本:** `/Applications/Stype.app` 与本地 bundle hash `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`
**Runbook:** `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md`
**结论:** 尚未完成真人输入验收；不得把 Phase 23 标记为真人 smoke 通过。

## 1. 测试前置检查

测试前运行：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-readiness
```

readiness 通过后，可用脚本预填下方前置检查表；`--target-app`、`--mic`、`--accessibility` 必须按真实状态填写：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted --date=2026-06-07
```

记录：

| 项目 | 结果 |
|---|---|
| readiness gate | PASS |
| Stype hash | 51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee |
| 测试日期 | 2026-06-07 |
| 测试目标 App | TextEdit |
| 麦克风权限 | Granted |
| 辅助功能权限 | Granted |

## 2. Case 结果表

状态只使用 `PASS`、`FAIL`、`ENV`、`PENDING`：

- `PASS`：真实目标 App 中按 runbook 验证通过。
- `FAIL`：Stype 行为不符合期望，需要工程修复。
- `ENV`：环境/provider/目标 App 限制导致无法证明，但未破坏数据或旧记录。
- `PENDING`：尚未测试。

| Case | 名称 | Status | Failure Level | Evidence | Notes |
|---|---|---|---|---|---|
| A | 普通听写基线 | PENDING | - |  |  |
| B | 粘贴上次结果 | PENDING | - |  |  |
| C | History 重新插入 | PENDING | - |  |  |
| D | History 重写并插入 | PENDING | - |  |  |
| E | 独立翻译听写 | PENDING | - |  |  |
| F | Snippets 页面手动插入 | PENDING | - |  |  |
| G | 听写后 Snippets 检测关闭 | PENDING | - |  |  |
| H | 听写后 Snippets 检测确认路径 | PENDING | - |  |  |
| I | 风格记忆边界 | PENDING | - |  |  |

测完单个 Case 后，可用脚本记录，脚本会要求非 `PENDING` 状态必须填写 Evidence，`ENV`/`FAIL` 必须填写 Notes。如果不确定下一项该测什么，先运行 `npm run check:human-smoke-results`；输出里的 `nextRecordExample` 是记录命令，`nextExpectedObservation` 是这一项必须观察到的目标 App / History / UI 状态。

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=A --status=PASS --evidence="TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底"
```

Case D 如果因 provider 临时不可用只能标 `ENV`，Notes 必须写明 History/原记录/旧文本未被破坏：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=D --status=ENV --evidence="provider 临时不可用，未得到重写结果" --notes="History 原记录未破坏，旧文本仍可重新插入"
```

所有 Case 和前置检查都完成后，用 finalize 脚本把顶部状态安全改为 `PASS`。如果任一条件不满足，脚本会失败且不写回：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run finalize:human-smoke-results
```

## 3. 通过标准

可以把 Phase 23 标记为真人 smoke 通过，需要同时满足：

- 前置检查表中 `readiness gate` 改为 `PASS`。
- 前置检查表中的 Stype hash 必须等于本文件顶部 hash。
- 测试日期、测试目标 App、麦克风权限、辅助功能权限必须填写。
- Case A、B、C、E、F、G、H、I 为 `PASS`。
- Case D 为 `PASS`，或者在 LLM/provider 临时失败时标为 `ENV`，且 Notes 明确写明未破坏 History 或旧文本。
- 没有 `FAIL` 为 P0/P1。
- 非 `FAIL` Case 的 Failure Level 必须为 `-`；只有 `FAIL` 才允许写 `P0/P1/P2/NON_BLOCKING`。
- 每个非 `PENDING` Case 的 Evidence 必须填写，建议格式：`目标 App + 观察到的结果 + 是否复制兜底`。
- `ENV` 或 `FAIL` 的 Notes 必须填写；Case D 如果是 `ENV`，Notes 必须说明 History/原记录/旧文本没有被破坏。
- 顶部状态从 `PENDING` 改为 `PASS`。

最终检查命令：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-results -- --require-pass
```

## 4. 问题记录

| ID | Case | Level | 现象 | 复现步骤 | 处理状态 |
|---|---|---|---|---|---|
|  |  |  |  |  |  |
