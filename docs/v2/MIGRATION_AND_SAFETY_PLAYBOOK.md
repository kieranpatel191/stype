# Stype 2.0 零停机安全升级与破坏性变更防护手册（Migration & Safety Playbook）

> **最高工程原则**：「宁可多写一层 50 行的兼容门面，也绝不允许任何一次提交让现有 App 编译不过、启动白屏、热键失灵或丢失老用户词库。」

---

## 1. 潜在破坏点分级与专业拆弹方案

在从 `v1.4.0` 单体架构向 `v2.0` 微内核 + SQLite + 双轨交互升级的过程中，我们识别出 **6 类高危变更边界**，并逐一制定了零故障演进方案：

| 风险编号 | 潜在破坏性变更点 | 若粗暴硬改会发生什么灾难？ | 我们的专业无损演进方案（Strangler Fig + Dual-Write） |
|---|---|---|---|
| **R1** | **Cargo 多 Crate 拆分** | 若把 `src-tauri/Cargo.toml` 改成纯虚拟 Workspace 或删掉 `src/types.rs`：`tauri build` 会找不到主包，`backend-tests` 的 `#[path = "../../src/types.rs"]` 会直接编译爆炸，`check:phase23-static-contracts` 也会红灯。 | **根包兼任 Workspace**：在 `src-tauri/Cargo.toml` 保留 `[package] name = "openless"`，同时追加 `[workspace] members = ["crates/*"] exclude = ["backend-tests"]`；`src/types.rs` 等原有路径保留为兼容门面（`pub use` 重导出新 Crate 类型），所有外部测试与打包脚本 **100% 原地兼容**！ |
| **R2** | **JSON 存储升级至 SQLite** | 若直接废弃 `dictionary.json` / `history.json` 只写 SQLite：一旦老用户回退版本或外部脚本读取 JSON，数据将出现断层甚至被当成空词库覆盖。 | **非破坏性影子导入 + 写透镜像（Dual-Write Mirror）**：新增 `stype_v2.db`（WAL + FTS5）承担高速全文搜索、十万词库索引与 `SessionTrace` 存储；首次启动幂等导入现有 `.json`（原文件原封保留），日常增删改同时原子同步回 `dictionary.json` / `history.json`——**向上升级秒享 SQLite 性能，向下回退零数据丢失！** |
| **R3** | **偏好与历史 Schema 扩展** | 新增隐私气隙、连说温热窗、真值锁、口语微指令开关等字段时，若缺少默认值或破坏 camelCase，会导致读取旧版 `preferences.json` 反序列化失败重置用户配置。 | **严格 `#[serde(default)]` 加法契约**：所有新增 Rust 与 TS 字段一律为可选或带显式默认函数，且必须附带“用 `v1.4.0` 真实 JSON 样本反序列化”的回归单测。 |
| **R4** | **主听写与 `✦` 指令双轨改造** | 若推翻重写 `coordinator/dictation.rs`：极易弄丢短句旁路、连说 FIFO 队列、实时剪贴板保护或专家格式修复等已打磨成熟的边缘分支。 | **钩子式管线注入（Hooked Stage Extraction）**：保留主状态机骨架与 `FinalizeOrderGuard` 不变，将「隐私气隙预检」「口语顺嘴微指令」「拼音与代码符号词库」「真值锁审计」「SessionTrace 采集」封装为独立纯函数 Stage 模块逐一挂入，每挂一个跑通全部 600+ 存量单测。 |
| **R5** | **温热音频流与 macOS 隐私灯** | 若后台永久挂着麦克风流：macOS 顶部橙色麦克风灯常亮，且可能与 QA / 语音助手抢占同一麦克风设备报错。 | **受租约管控的温热流（Lease-Bounded Warmth）**：仅在主听写连说间隙按配置保持 `15s`（默认安全关闭或智能超时立停），一旦 QA/助手请求麦克风或租约到期立即归还底层设备句柄。 |
| **R6** | **本机 `/Applications/Stype.app` 验证** | 若直接运行默认 `./scripts/build-mac.sh`，脚本内置的 `tccutil reset` 会清空用户已授权的辅助功能与麦克风权限。 | **只构建不重置铁律**：编译打包一律执行 `INSTALL=0 ./scripts/build-mac.sh`；需要更新本机安装版时仅用 `ditto` 原位覆盖，确保 TCC 权限与系统钥匙串 `com.openless.app` 毫发无损。 |

---

## 2. 每个原子切片的强制执行闭环（The 5-Step Slice Discipline）

在推进 [`EXECUTION_PROGRESS.md`](EXECUTION_PROGRESS.md) 中的任何一个切片（`S1.1` ~ `S5.2`）时，必须严格走完以下五步，缺一不可：

1. **Pre-Check（动刀前基线确认）**：确认当前修改仅限于本切片声明的模块范围，不跨切片混改。
2. **Implement + Unit Test（实现与单测同行）**：每个新子 Crate 或新特性必须自带覆盖正常路径、边界输入与回退路径的单元测试（零 `TODO` 桩、零 `@ts-ignore`、零编译 Warning）。
3. **Gate Verification（门禁实跑验证）**：
   - 后端切片必跑：`RUSTFLAGS="-D warnings" cargo test --workspace --lib` + `cargo test --manifest-path src-tauri/backend-tests/Cargo.toml`
   - 前后端联调切片加跑：`npm run build` + `npm run check:i18n-visible-copy` + `npm run check:privacy-logs` + `npm run check:phase23-static-contracts` + `npm run check:worktree-hygiene`
4. **Update Progress Ledger（刷新断点账本）**：将本切片状态改为 `DONE`，填入实测通过的测试数与关键产物说明。
5. **Atomic Git Checkpoint（原子检查点提交）**：执行清晰的 `git commit`，确保任何时刻工作树都是可随时交付或回退的稳定检查点。
