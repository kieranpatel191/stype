<goal>
把 Stype 从当前 v0.4 友好用户试用基线推进到 v0.5 AGI Input Layer。v0.5 必须在不牺牲默认输入速度的前提下完成：延迟基线可测、风格包身份贯穿 History/Result Card/repolish、输入结果轻量可解释、上下文使用可见、快速切换不覆盖自定义风格包，并产出可验证代码、计划、报告和真实 macOS smoke 证据。
</goal>

<context>
工作目录：`~/Documents/New project/openless`。

执行前已完成全量 Git 工作状态备份：
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/all-refs.bundle`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/working-tree-tracked.patch`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/untracked-files.tgz`
- `~/Documents/New project 2/git-backups/stype-openless-20260518-211346/SHA256SUMS.txt`

先读：
- `AGENTS.md`
- `architecture.md`
- `docs/superpowers/specs/2026-05-16-stype-v0.4-autonomous-goal.zh-CN.md`
- `docs/superpowers/plans/2026-05-16-stype-v0.4-autonomous-master-plan.md`
- `docs/superpowers/plans/2026-05-18-stype-agi-input-layer-v05.md`
- `docs/superpowers/reports/2026-05-16-stype-v0.4-rc-readiness.zh-CN.md`

核心代码入口：
- `openless-all/app/src-tauri/src/types.rs`
- `openless-all/app/src-tauri/src/coordinator/dictation.rs`
- `openless-all/app/src-tauri/src/coordinator.rs`
- `openless-all/app/src-tauri/src/commands.rs`
- `openless-all/app/src-tauri/src/persistence.rs`
- `openless-all/app/src-tauri/src/lib.rs`
- `openless-all/app/src/lib/types.ts`
- `openless-all/app/src/lib/ipc.ts`
- `openless-all/app/src/components/FloatingShell.tsx`
- `openless-all/app/src/pages/History.tsx`
- `openless-all/app/src/pages/Style.tsx`
- `openless-all/app/src/pages/Overview.tsx`
</context>

<constraints>
- 默认使用简体中文写计划、总结、风险和验收报告；代码标识、命令、日志原文保留英文。
- 保护当前 dirty working tree，不回滚、不覆盖用户或已有 Stype 改动。
- 不使用 `git reset --hard`、`git checkout -- .`、`git clean`。
- 不提交，除非用户明确要求 commit。
- 新交互必须以 `StylePack.id` 为主轴；不得把自定义/导入风格包折叠成 `raw/light/structured/formal`。
- `rawTranscript` 必须保留真实 ASR 原文。
- 默认输入链路不能被 LLM、风格包解释、Result Card 或上下文读取阻塞。
- Result Card、History、报告不得保存或展示完整 prompt、API Key、Keychain 值。
- 上下文读取必须显性：当前 App、选中文本、剪贴板、历史上下文要能被 Context chips 或 History 解释。
- v0.5 不做公开 Marketplace、账号体系、云同步、bundle id 迁移、Keychain service 迁移。
- 不做黑箱自动学习；个人表达模型只作为 v0.6 方向，不进入本轮默认功能。
- 激进低延迟能力分阶段落地：本轮先做可测、可解释、可回退；常驻音频 ring buffer / Provider race 只保留设计，不默认实现。
</constraints>

<done_when>
Phase 0 完成：
- 备份 bundle 和 SHA256 校验通过。
- `openless-all/app/scripts/check-latency-baseline.mjs` 存在，读取 History 延迟但不输出用户文本。
- `npm run check:latency-baseline` 可运行。
- `docs/superpowers/reports/2026-05-18-stype-v05-latency-baseline.zh-CN.md` 存在。

Phase 1 完成：
- `DictationSession` 支持 `stylePack` snapshot，旧 History 兼容。
- snapshot 只保存 `id/name/kind/baseMode/tags`，不保存 prompt。
- 听写成功和 empty transcript 历史能写入或安全缺省该 snapshot。
- History 列表、详情和导出能显示真实风格包名，旧记录回退到 mode label。

Phase 2 完成：
- 后端发出 `dictation:result-card` 事件。
- 前端有轻量 Result Card，默认只显示插入状态、风格包、耗时和最多 3 个来源 chips。
- Result Card 不抢焦点、不显示完整 prompt、不需要用户多点一步才能继续输入。

Phase 3 完成：
- `DictationLatency` 增加 `micReadyMs/asrFirstPartialMs/firstInsertMs` optional 字段。
- 有字段缺失时显式缺省，不伪造 partial。
- 延迟基线脚本统计新增字段 missing count。

Phase 4 完成：
- `UserPreferences` 支持最近使用风格包 ids。
- 激活风格包后最近列表更新，最多 8 个，删除缺失 pack 后不崩。
- Style 页面至少支持搜索，并把当前/最近/自定义/专家/基础的排序意图落地。

Phase 5 完成：
- 新增 repolish strategy：`currentStylePack` 和 `originalStylePack`。
- History 可发起“用当前风格重写”和“用当时风格重写”。
- 当时风格包不可用时返回明确错误，不静默退化。

Phase 6 完成：
- `DictationSession` 支持 `contextUsage` snapshot。
- Result Card / History 能解释当前 App、个人词库、风格包、历史上下文等使用来源。

Phase 8 验证完成：
- 自动验证尽量运行并记录结果。
- 本机 `/Applications/Stype.app` smoke 尝试；若权限、麦克风或用户操作阻塞，报告必须显性说明。
- `docs/superpowers/reports/2026-05-18-stype-v05-acceptance.zh-CN.md` 存在。
</done_when>

<workflow>
1. Checkpoint 0：只读盘点。
   - `git status --short --branch`
   - `git describe --tags --always --dirty`
   - 校验备份。
   - 复核 v0.5 plan 是否无占位、无明显冲突。

2. Phase 0：速度基线。
   - 写 `check-latency-baseline.mjs`。
   - 接入 `package.json` script。
   - 写 latency baseline report。
   - 运行 `npm run check:latency-baseline`。

3. Phase 1：风格包身份。
   - TDD 增加 Rust/TS 类型。
   - 在 dictation history 保存 snapshot。
   - History UI 和导出显示风格包名。
   - 验证旧 History 兼容。

4. Phase 2：Result Card。
   - 后端定义 payload 并 emit event。
   - 前端新增 ResultCard 组件并接入 FloatingShell/App。
   - 保持 UI 干净、短文案、无大弹窗。

5. Phase 3-6：增强主干。
   - 补体感延迟字段。
   - 补 recent style pack ids 和 Style 搜索/分组。
   - 补 repolish strategy。
   - 补 context usage snapshot。

6. Phase 8：验证和报告。
   - 运行 Rust focused tests、npm scripts、build、diff check。
   - 尝试真实安装/运行 smoke，不能完成时写清阻塞。
   - 写 v0.5 acceptance report。
</workflow>

<verification_loop>
Focused commands from `openless-all/app`:

```bash
npm run check:latency-baseline
npm run check:style-pack-session-snapshot
npm run check:i18n-visible-copy
npm run build
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo fmt --check --manifest-path src-tauri/Cargo.toml
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml dictation_session
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml style_pack
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml polish
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path src-tauri/Cargo.toml qa_rewrite
git diff --check
```

Release readiness commands:

```bash
npm run package:macos-local
open -b com.openless.app
tail -n 200 "$HOME/Library/Logs/OpenLess/openless.log" | rg "Accessibility status|ASR|insertion result|Inserted|clipboard|ModelNotOpen|AuthenticationError|403"
```

When a check cannot run, write the exact command, error text, and whether it blocks v0.5.
</verification_loop>

<execution_rules>
- Check git status before edits.
- Prefer `rg` over `grep`.
- Use `apply_patch` for manual edits.
- Run focused tests before broad tests.
- Do not paper over failures.
- Do not widen scope beyond v0.5 done_when.
- Keep user updates short and in Chinese.
- Preserve unrelated user changes.
- Do not print credentials.
- Do not commit unless explicitly asked.
</execution_rules>

<output_contract>
Final response must be in Simplified Chinese and include:
- 当前完成到哪个 Phase。
- 改了哪些 files。
- 自动验证命令和结果。
- 真实 smoke 是否完成；若未完成，说明具体阻塞。
- 未解决风险。
- 下一步推荐执行入口。

Required artifacts:
- `docs/superpowers/plans/2026-05-18-stype-agi-input-layer-v05.md`
- `docs/superpowers/goals/2026-05-18-stype-agi-input-layer-v05.goal.md`
- `docs/superpowers/reports/2026-05-18-stype-v05-latency-baseline.zh-CN.md`
- `docs/superpowers/reports/2026-05-18-stype-v05-acceptance.zh-CN.md`
</output_contract>
