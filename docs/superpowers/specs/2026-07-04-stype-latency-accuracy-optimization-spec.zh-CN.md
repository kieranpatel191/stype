# Stype 速度 / 准确性 / 自动专家包优化工程 SPEC

**日期**：2026-07-04  
**状态**：执行中  
**范围**：`openless-all/app` 语音听写主链路、胶囊反馈、History/Result Card 证据、专家包格式校验与门禁脚本  
**备份点**：`~/Desktop/Stype-rollback/stype-pre-opt-20260704T181943`

## 1. 目标

把当前 Stype 从“最终结果可用，但 Light/Expert 等待时体感慢”推进到“可见反馈更早、精确纠错不丢、自动专家包可解释、慢路径可审计”的工程级版本。

成功标准：

1. 用户停止录音后，应尽早看到已识别文本预览；预览不写入目标 App，不写入最终 History。
2. 个人词库和 correction rules 默认优先于速度，不能因流式路径失效。
3. 自动场景识别只在用户开启 Suggest/Auto 时参与；使用已纠正 raw text 作为路由输入。
4. Expert lane 不进入默认 target streaming；必须先完成专家格式校验，再写入最终结果。
5. History/Result Card 记录足够字段，让后续判断“到底慢在哪里”不靠猜。
6. 变更必须有单测 / 脚本门禁 / latency baseline 的初步验证。

## 2. 非目标

本轮不做：

- 不替换已配置的 ASR/LLM provider 或重新写 key。
- 不把 ASR partial 或 LLM streaming delta 直接写进目标 App 作为默认行为。
- 不为了速度关闭个人词库、correction rules、场景识别或专家包。
- 不改 bundle id、Keychain service、TCC 身份。
- 不做公开发布、公证、LAN 多机同步；这些放到优化验证通过后的独立 rollout。

## 3. 关键发现

当前证据：

- 最近 Light lane `firstInsertMs p50≈1995ms / p95≈3031ms`，`llmDoneMs p50≈1799ms`。
- `llmFirstTokenMs` 字段存在，但当前历史没有实际填充样本。
- Volcengine ASR 已缓存 partial，但没有 UI preview 通道。
- `should_use_streaming_insert` 当前在有个人词候选或 correction rules 时禁用流式，这保护准确性，但原因不可见。
- SceneRecognition 当前本机偏好为 off；代码仍先准备 enabled packs 再 route，有轻微可优化空间。
- `architecture.md` 曾描述 format-only repair 已接入，但源码里 `apply_style_pack_format_only_repair` 直接返回 `None`；必须修正这个冲突。

## 4. 架构原则

### 4.1 分 lane，而不是混算

- `FastRaw`：原文输入或 raw style pack。
- `Light`：普通 LLM 润色。
- `Expert`：任何带 `expertProfile` 的 StylePack 或自动场景识别命中的专家包。

Expert 慢路径不能包装成默认速度退化；要在 UI/History 中独立可见。

### 4.2 分“可见速度”和“最终提交”

- 可见速度：胶囊中展示已纠正 raw preview、专家包切换提示、LLM 处理中状态。
- 最终提交：只在 deterministic correction、scene route、LLM、format validation 都完成后写目标 App。

### 4.3 精准默认

默认 `精准优先`：

- 有个人词候选：禁用 target streaming。
- 有 enabled correction rule：禁用 target streaming。
- translation active：禁用 target streaming。
- scene route applied：禁用 target streaming。
- Expert pack：禁用 target streaming。

这是一个明确选择：本轮不为了极限速度牺牲精准纠错。

## 5. 执行方案

### Phase 0：备份与 SPEC

动作：

- 生成完整源码快照、Git bundle、dirty diff 和恢复说明。
- 写本 SPEC。

验收：

- `verify-backup.sh` 通过。
- SPEC 落盘。

### Phase 1：观测字段补齐

新增字段：

- `DictationLatency.firstVisiblePreviewMs`
- `DictationLatency.sceneRouteMs`
- `DictationLatency.streamGuardReason`
- `DictationLatency.correctionOutcome`

脚本更新：

- `scripts/check-latency-baseline.mjs` 支持 `firstVisiblePreviewMs`、`sceneRouteMs`。
- 允许 `--require-fields=firstVisiblePreviewMs,sceneRouteMs` 做门禁。

验收：

- 新字段进入 History / Result Card payload。
- 旧 history 缺字段仍可反序列化。

### Phase 2：胶囊预览

动作：

- ASR final + 本地纠错完成后，在胶囊 `polishing` 状态展示短 preview。
- preview 仅作为 UI feedback，不作为 final text，不触发 History final，不触发目标 App 插入。
- 记录 `firstVisiblePreviewMs`。

验收：

- 有 ASR 文本时，Light/Expert 等 LLM 期间胶囊显示“已识别：xxx”。
- 录音失败、空文本、snippet 命中等路径不受影响。

### Phase 3：StreamGuard 显性化

动作：

- 用结构化判定替代零散布尔判断，输出 `eligible + reason`。
- 严格默认理由包括：
  - `pref-disabled`
  - `translation-active`
  - `raw-no-llm`
  - `personal-terms-available`
  - `correction-rules-enabled`
  - `scene-route-applied`
  - `expert-pack`
  - `eligible`
- 把 reason 写入 latency，便于 History 归因。

验收：

- 单测覆盖 allowed / personal terms / correction rules / expert / scene route。
- 当前个人词库不因优化失效。

### Phase 4：SceneRouter 快路径

动作：

- `globalMode=off` 或 translation active 时，不再构造 enabled packs 做场景匹配。
- `sceneRouteMs` 记录路由耗时；off/translation 为 0。
- 保持 corrected raw text 作为路由输入。

验收：

- 现有 scene_recognition 单测继续通过。
- off 状态不改变 active pack。

### Phase 5：Expert 格式合同冲突修正

动作：

- 不再宣称“空标题补齐即 repair 成功”。
- `apply_style_pack_format_only_repair` 只做不发明内容的安全修复：例如去掉编号/列表符号，使已有标题内容能被 validator 识别。
- 若缺失标题没有实质内容，保持失败并在 Result Card / History 中显性化。

验收：

- placeholder heading 仍不能通过。
- numbered heading normalization 可以通过。
- Expert lane 默认仍 final-only target insert。

### Phase 6：验证

至少运行：

- `cargo test --manifest-path src-tauri/Cargo.toml dictation`
- `cargo test --manifest-path src-tauri/Cargo.toml scene_recognition`
- `cargo test --manifest-path src-tauri/Cargo.toml style_pack_format`
- `node scripts/check-latency-baseline.mjs --recent=30 --group-by=lane`
- `npm run build`

如果本机环境导致某项失败，必须记录具体错误，不默认成功。

## 6. 风险与回滚

| 风险 | 触发 | 缓解 |
|---|---|---|
| 个人词库失效 | target streaming 绕过 final correction | 默认禁用个人词候选下的 target streaming，并记录 guard reason |
| Expert 输出结构错 | LLM 缺标题 | format validation fail loud，不用空 placeholder 假装修复 |
| 速度改善不可证明 | 缺 first visible / scene route 指标 | 补 telemetry 后再比较 |
| 胶囊文字太长 | preview 挤压胶囊 | 只显示短 preview，超长截断 |
| 场景识别误触发 | Auto 开启且触发词过宽 | 继续使用 corrected raw + confidence + exclude phrases |

回滚：

```bash
cd "~/Documents/New project/openless"
rsync -a --delete \
  --exclude 'openless-all/app/node_modules/' \
  --exclude 'openless-all/app/src-tauri/target/' \
  "~/Desktop/Stype-rollback/stype-pre-opt-20260704T181943/source/" \
  "~/Documents/New project/openless/"
```

## 7. 完成定义

本轮完成不是 MVP。必须满足：

- 备份可验证。
- SPEC 落盘。
- 代码实现可构建或明确列出环境阻塞。
- 个人词库、correction rules、scene recognition、Expert format validation 均有测试或脚本覆盖。
- 速度链路可观测字段进入 History。
- 最终报告说明改了什么、验证了什么、还剩什么风险。
