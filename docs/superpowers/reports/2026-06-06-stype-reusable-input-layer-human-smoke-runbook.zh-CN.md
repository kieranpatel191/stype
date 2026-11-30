# Stype 可复用输入层真人 Smoke Runbook

**日期:** 2026-06-06
**适用版本:** `/Applications/Stype.app` 与本地 bundle hash `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`
**范围:** Phase 23 可复用输入层：粘贴上次结果、History 重新插入、重写并插入、独立翻译听写、Snippets、听写后 Snippets 检测、风格记忆边界。
**结论口径:** 只有完成本 runbook 的真人 smoke 后，才能把 Phase 23 从“工程闭环可测”推进为“真人输入验收通过”。
**结果记录:** `docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md`

## 1. 测试前确认

在测试前先确认：

- Stype 正在运行，且系统麦克风、辅助功能、自动化权限已授权。
- 测试目标 App 使用 Notes 或 TextEdit；不要用密码框、浏览器地址栏或安全输入区域。
- 设置中默认听写快捷键、翻译听写快捷键、“粘贴上次结果”快捷键都已配置且互不冲突。
- 翻译听写已设置目标语言，例如 English。
- 自动场景识别可保持关闭；本 runbook 测的是可复用输入层，不依赖自动专家包命中。

工程侧最新确认命令：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-readiness
```

期望：

- `humanSmokeReadiness=true`。
- local / installed / running hash 都是 `51288e1cfb6efe966305343f4dcc21f7fd34f1169dcf05202e727a96b2dc48ee`。
- running process 来自 `/Applications/Stype.app/Contents/MacOS/Stype`。
- 回滚 zip `stype-app-backups/Stype.app-20260607-021510/Stype.app-before.zip` 存在且包含 Stype binary。

可选：readiness 通过后，用脚本预填 results 的前置检查表。目标 App 和权限必须按真实状态显式传入，脚本不会填写 Case A-I 或 Evidence：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run prepare:human-smoke-results -- --target-app=TextEdit --mic=Granted --accessibility=Granted
```

测完每个 Case 后，建议用脚本记录结果，避免手改 Markdown 表格出错。脚本只更新指定 Case 行，不会把顶部状态改成 `PASS`：

如果不确定下一项该测什么，先运行结构检查；输出里的 `nextPendingCase`、`nextPendingName`、`nextRecordExample` 和 `nextExpectedObservation` 会指向下一条待测 Case、记录命令和必须观察到的目标 App / History / UI 状态：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-results
```

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=A --status=PASS --evidence="TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底"
```

失败或环境受限时必须补充原因：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=D --status=ENV --evidence="provider 临时不可用，未得到重写结果" --notes="History 原记录未破坏，旧文本仍可重新插入"
```

### 逐项记录速查

下面命令只在你完成对应 Case 且观察结果符合期望后使用；不要提前批量执行。每条 Evidence 都要写可观察事实：目标 App、插入/复制兜底、关键 UI 或 History 状态。

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=A --status=PASS --evidence="TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底"
npm run record:human-smoke-case -- --case=B --status=PASS --evidence="TextEdit 下一行插入上一条 final text；未启动录音"
npm run record:human-smoke-case -- --case=C --status=PASS --evidence="TextEdit 插入所选 History finalText；原 History 记录未修改"
npm run record:human-smoke-case -- --case=D --status=PASS --evidence="TextEdit 插入重写后的结果；原 History 记录未被覆盖"
npm run record:human-smoke-case -- --case=E --status=PASS --evidence="TextEdit 插入目标语言结果；History rawTranscript 为中文且 finalText 为目标语言"
npm run record:human-smoke-case -- --case=F --status=PASS --evidence="Snippets 页面命中会议纪要模板；TextEdit 插入片段内容且未调用 ASR/LLM"
npm run record:human-smoke-case -- --case=G --status=PASS --evidence="关闭听写后检测后，TextEdit 插入原口述文本；未弹出片段确认卡"
npm run record:human-smoke-case -- --case=H --status=PASS --evidence="开启听写后检测后弹出片段确认卡；确认后 TextEdit 插入片段内容"
npm run record:human-smoke-case -- --case=I --status=PASS --evidence="Raw/翻译/Snippet 路径未注入风格记忆；普通润色路径按设置使用表达习惯"
```

如果 Case D 只因为 provider/LLM 临时不可用，且 History 原记录没有被破坏，可以记录为环境受限：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run record:human-smoke-case -- --case=D --status=ENV --evidence="provider 临时不可用，未得到重写结果" --notes="History 原记录未破坏，旧文本仍可重新插入"
```

所有 Case 都记录完成后，用 finalize 脚本收口。它会先用 `check-human-smoke-results -- --require-pass` 验证临时候选文件，只有全部证据满足时才会把 results 顶部状态改为 `PASS`：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run finalize:human-smoke-results
```

## 2. 失败分级

| 等级 | 判断 | 处理 |
|---|---|---|
| P0 阻塞 | App 无法启动、听写无法开始、插入完全不可用、安装 hash 不一致 | 先停止测试，恢复旧 app 或回到安装一致性排查 |
| P1 必修 | 功能入口存在但行为错：插入错文本、误自动保存、关闭开关无效、翻译路径混入专家/风格记忆 | 记录具体步骤，进入工程修复 |
| P2 优化 | UI 文案不清楚、反馈不够明显、动作慢但能完成 | 记录到 `findings.md` 或后续 UX 优化 |
| 非阻塞 | 目标 App 自身不接收粘贴，但 Stype 已复制并明确提示 | 记录目标 App 名称，不算 Stype 主链路失败 |

## 3. Smoke 用例

### Case A: 普通听写基线

目的：确认默认输入仍可用，后续复用功能有真实来源。

步骤：

1. 打开 Notes 或 TextEdit，新建空白文本。
2. 用普通听写快捷键说一句短句，例如：“这是 Stype 可复用输入层的基线测试。”
3. 等待文本插入完成。

期望：

- 目标 App 出现听写结果。
- History 新增记录。
- Result Card 或胶囊不把复制兜底误说成已真实插入。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 目标 App |  |
| 是否插入 |  |
| 备注 |  |

### Case B: 粘贴上次结果

目的：验证不用 ASR/LLM，直接复用最近一次成功结果。

步骤：

1. 接 Case A，光标移动到下一行。
2. 按“粘贴上次结果”快捷键。

期望：

- 目标 App 插入上一条成功 final text。
- 不启动录音。
- 若目标 App 不接受插入，Stype 复制到剪贴板并明确提示手动粘贴。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 是否启动录音 |  |
| 是否插入或复制兜底 |  |
| 备注 |  |

### Case C: History 重新插入

目的：验证 History 中已有结果可以重新插入当前 App。

步骤：

1. 打开 Stype History。
2. 选择 Case A 的记录。
3. 点击“重新插入”。

期望：

- 当前目标 App 插入该条记录的 `finalText`。
- 不修改原 History 记录。
- UI 显示插入成功、尝试粘贴、复制兜底或失败，不混淆状态。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| History 记录是否正确 |  |
| 插入状态文案 |  |
| 备注 |  |

### Case D: History 重写并插入

目的：验证显式 LLM 路径能重写后插入，且失败不破坏旧记录。

步骤：

1. 在 History 选择一条普通听写记录。
2. 点击“重写并插入”。
3. 等待 busy 状态结束。

期望：

- 成功时插入重写后的结果。
- 失败时保留原 History，不清空、不覆盖。
- UI 区分“重写并复制”和“重写并插入”。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 是否调用重写 |  |
| 是否插入重写结果 |  |
| 备注 |  |

### Case E: 独立翻译听写

目的：确认翻译听写是独立意图，不混入专家包、场景识别或风格记忆。

步骤：

1. 在 Settings 中确认目标语言已设置为 English。
2. 打开 Notes 或 TextEdit。
3. 按住翻译听写快捷键，说：“请帮我明天下午三点提醒客户确认合同。”
4. 松开快捷键结束录音。

期望：

- 胶囊显示翻译目标语言。
- 目标 App 插入英文结果。
- History 中 `rawTranscript` 是中文 ASR 原文，`finalText` 是英文。
- 不触发 Snippets、自动专家包或风格记忆摘要。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 目标语言 badge 是否可见 |  |
| finalText 是否为目标语言 |  |
| 备注 |  |

### Case F: Snippets 页面手动插入

目的：验证 Snippets 本地片段管理和手动插入闭环。

步骤：

1. 打开 Snippets 页面。
2. 新建片段：
   - 名称：会议纪要模板
   - 触发词：插入会议纪要模板
   - 内容：会议主题：\n参会人员：\n结论：\n下一步：
   - 启用：开
3. 在页面测试框输入“插入会议纪要模板”。
4. 点击手动插入当前片段或命中片段。

期望：

- 页面测试命中该片段。
- 手动插入不调用 ASR/LLM。
- 目标 App 插入片段内容；失败时复制兜底并提示。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 测试触发是否命中 |  |
| 是否插入或复制兜底 |  |
| 备注 |  |

### Case G: 听写后 Snippets 检测关闭

目的：验证默认关闭时普通听写不经过 Snippets 检测。

步骤：

1. 在 Snippets 页面关闭“听写后检测片段”。
2. 回到目标 App。
3. 普通听写说：“插入会议纪要模板。”

期望：

- 不弹出片段确认卡。
- 不直接插入片段内容。
- 普通听写按当前模式输出。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 是否出现确认卡 |  |
| 是否误展开片段 |  |
| 备注 |  |

### Case H: 听写后 Snippets 检测确认路径

目的：验证开启后，高风险片段先确认，不自动打断用户。

步骤：

1. 在 Snippets 页面开启“听写后检测片段”。
2. 确认“会议纪要模板”片段仍启用。
3. 普通非 Raw 模式下听写：“插入会议纪要模板。”
4. 出现确认卡后，先点取消；再重复一次并点插入。

期望：

- 第一次命中显示确认卡，点取消后不插入片段。
- 第二次点插入后，目标 App 插入片段内容。
- 确认卡展示片段名、触发词、口述预览和片段预览。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| 取消是否不插入 |  |
| 确认后是否插入 |  |
| 备注 |  |

### Case I: 风格记忆边界

目的：确认风格记忆不会影响 Raw、翻译听写或 Snippets 直接展开。

步骤：

1. 打开“我的表达习惯”，确认可关闭/清空。
2. 关闭风格记忆。
3. 做一次 Raw 听写。
4. 做一次翻译听写。
5. 做一次 Snippet 手动插入。

期望：

- Raw 不注入风格记忆。
- 翻译听写不注入风格记忆。
- Snippets 直接展开不注入风格记忆。
- 关闭后下一次普通润色不再注入。

记录：

| 字段 | 结果 |
|---|---|
| 通过/失败 |  |
| Raw 是否干净 |  |
| 翻译是否干净 |  |
| Snippet 是否干净 |  |
| 备注 |  |

## 4. 通过标准

本轮真人 smoke 通过需要满足：

- 结果文件前置检查表中 `readiness gate` 为 `PASS`，Stype hash 与本 runbook 顶部一致，测试日期、目标 App、麦克风权限、辅助功能权限均已填写。
- Case A、B、C、E、F、G、H 全部通过。
- Case D 如果 LLM/provider 临时失败，可记录为环境失败，但不能破坏 History 或旧文本。
- Case I 至少证明关闭风格记忆后 Raw、翻译、Snippet 三条路径不被注入。
- 任一 P0/P1 失败都不能把 Phase 23 标记为真人验收通过。
- 非 `FAIL` Case 的 Failure Level 必须为 `-`；只有 `FAIL` 才允许写 `P0/P1/P2/NON_BLOCKING`。
- 每个非 `PENDING` Case 的 Evidence 必须写可观察事实，不只写“通过”。建议包含：测试目标 App、插入/复制兜底结果、关键 UI 反馈或 History 状态。
- `ENV` 和 `FAIL` 的 Notes 必须写明原因；Case D 如果记录为 `ENV`，Notes 必须明确 History/原记录/旧文本没有被破坏。

填完结果后运行：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-results -- --require-pass
```

## 5. 回滚方式

如果测试中出现 P0 阻塞：

1. 先退出 Stype。
2. 恢复最近备份：

```bash
tmpdir="$(mktemp -d)"
ditto -x -k "~/Documents/New project/openless/stype-app-backups/Stype.app-20260607-021510/Stype.app-before.zip" "$tmpdir"
rm -rf /Applications/Stype.app
cp -R "$tmpdir/Stype.app" /Applications/Stype.app
rm -rf "$tmpdir"
```

3. 重新打开 Stype，再跑：

```bash
cd "~/Documents/New project/openless/openless-all/app"
npm run check:human-smoke-readiness
```

如果只是 Snippets 或风格记忆误触发：

- 关闭“听写后检测片段”。
- 关闭或清空“我的表达习惯”。
- 场景识别切回关闭。
- 保留失败记录，继续反馈具体 case。

## 6. 总结记录

| 项目 | 结果 |
|---|---|
| 测试日期 |  |
| Stype hash |  |
| 测试目标 App |  |
| 通过 case |  |
| 失败 case |  |
| P0/P1 问题 |  |
| 可进入下一阶段 |  |
