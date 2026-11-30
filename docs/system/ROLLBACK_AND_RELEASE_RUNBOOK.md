# Stype 阶段性版本完整可回滚保存与发布运维手册（Rollback & Release Runbook）

- **当前保护里程碑**：`Stype v1.4.0`（Phase 4 完整收口基线）
- **Git 里程碑标签**：`v1.4.0-phase4-milestone`（上一历史接手标签：`v1.3.22-handoff-baseline`）
- **仓库外离线全量快照库**：`~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/`
- **更新日期**：2026-11-30
- **关联文档**：[文档总导航](../README.md) · [研发与门禁手册](DEVELOPER_GUIDE.md) · [演进进度台账](PROGRESS_AND_ITERATION_LOG.md)

---

## 1. 为什么采用「双层四维」可回滚保存架构？

单靠 Git Commit/Tag 只能回滚**受 Git 跟踪的文本源码**，无法覆盖 `.gitignore` 排除的 **原生编译归档（`sherpa-onnx`）、170MB 本地朗读模型（`MeloTTS`）、已通过 Apple 公证的 `/Applications/Stype.app` 二进制包**，以及重大结构升级可能演进的 **`~/Library/Application Support/OpenLess/*.json` 用户配置结构**。

因此，本里程碑建立了**仓库内 Git 标签 + 仓库外独立自包含离线保险箱**双层保护（保险箱位于 `~/.local/share/appops/backups/`，绝不污染 Git 工作树卫生）：

| 保护维度 | 保存载体与位置 | 覆盖内容 | 安全与隐私保证 |
|---|---|---|---|
| **维度 1：全量 Git 历史与标签** | Git Tag `v1.4.0-phase4-milestone` + 离线包 `stype-repo-all.bundle` | 从初始接手 `efa294a` 到 Phase 4 文档封板的全部提交、分支与标签 | 即使工作目录损坏或误操作 `git reset`，可从 `.bundle` 100% 离线克隆复原 |
| **维度 2：非 Git 跟踪原生构建依赖** | 离线包 `build-deps/` + 原生模型 SHA-256 清单 | `sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2` 及 `melo-zh-en` 完整性哈希锚点 | 断网或新工作树恢复后无需重爬外网即可直接通过 `cargo check` / `build-mac.sh` |
| **维度 3：本机已签名公证运行包** | 离线包 `Stype-1.4.0-Notarized.app` | 当前稳定运行在 `/Applications/Stype.app` 的 Apple Developer ID 签名公证版 `1.4.0` | 结构性大改期间若开发包异常，3 秒 `ditto` 恢复稳定版且**不丢 TCC 麦克风/辅助功能授权** |
| **维度 4：本机用户配置与词库快照** | 离线包 `user-data-snapshot/*.json` | `preferences.json`、`dictionary.json`、`style-packs.json`、`style-memory.json`、`snippets.json`、`correction-rules.json`、`history.json`、`usage.json` | **严禁导出系统钥匙串（Keychain）明文 API Key**；钥匙串凭据天然常驻系统安全区 |

---

## 2. 四种典型回滚场景与一键执行指令

### 场景 A：结构性重构中途想一键回退源码（秒级）

若在后续重大结构重构分支或工作树试验不理想，想立即回到 `v1.4.0` Phase 4 纯净源码态：

```bash
cd /Users/fengyang-macbook-m2max/Desktop/myappcode/Stype-1.3.22

# 方式 1（推荐，无损保留当前试验改动到临时分支后再切回基线）：
git switch -c wip/structural-experiment-backup
git switch main
git reset --hard v1.4.0-phase4-milestone

# 方式 2（直接在独立目录检出一份纯净基线做对照）：
git worktree add ../Stype-v1.4.0-baseline v1.4.0-phase4-milestone
```

### 场景 B：使用仓库外离线保险箱一键恢复（`RESTORE_MILESTONE.sh`）

离线保险箱内置了经过校验的自包含恢复脚本，支持按需恢复源码、构建依赖、本机 App 或用户 JSON 数据：

```bash
# 查看离线保险箱完整性校验与可用参数
bash ~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/RESTORE_MILESTONE.sh --verify

# 仅将源码工作树重置回 v1.4.0-phase4-milestone 并补齐离线原生编译依赖：
bash ~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/RESTORE_MILESTONE.sh --restore-source

# 将本机 /Applications/Stype.app 无损恢复为 1.4.0 公证稳定版（保留 TCC 授权与 Keychain 密钥）：
bash ~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/RESTORE_MILESTONE.sh --restore-app

# 若新版本改动了 JSON Schema 导致旧配置需要回退，恢复里程碑时刻的用户词库/风格包/偏好快照：
bash ~/.local/share/appops/backups/stype-milestone-v1.4.0-phase4/RESTORE_MILESTONE.sh --restore-user-data
```

### 场景 C：本机保留配置与 TCC 权限的无缝重装规范（日常验证必读）

在 macOS 上测试新版构建包时，**切勿直接删除 `/Applications/Stype.app` 或盲跑默认 `./scripts/build-mac.sh`（默认会重置 TCC 权限）**。标准无损覆盖流程如下：

```bash
# 1. 仅构建签名包，不触发 TCC 重置
cd /Users/fengyang-macbook-m2max/Desktop/myappcode/Stype-1.3.22/openless-all/app
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/../../build-deps/sherpa-onnx-archives"
INSTALL=0 ./scripts/build-mac.sh

# 2. 平滑退出当前进程，用 ditto 原位覆盖 Bundle（保留相同 Team ID 签名链与 TCC 授权）
pkill -x openless || true
ditto src-tauri/target/release/bundle/macos/Stype.app /Applications/Stype.app
open -a /Applications/Stype.app
```

### 场景 D：线上官网与私有自动更新源（`stype.sopc.club`）发布与回滚

Stype 生产环境通过仓库内 `.appops/stype.json` 管理，线上域名为 `https://stype.sopc.club`（同时托管官网下载页、`.dmg` 安装包与 Tauri Updater 签名清单 `latest.json`）：

1. **正式发版前置条件**：
   - 五处版本号已递增并提交；10 项工程门禁全绿；
   - 已通过 `scripts/notarize-macos-release.sh` 完成 Apple Developer ID 签名、`notarytool --no-s3-acceleration` 公证与 `stapler staple` 装订；
   - 已生成匹配的 `.app.tar.gz` 与 `.app.tar.gz.sig` 更新签名产物。
2. **线上异常快速回滚**：
   - 通过 `appops` 回滚子命令将线上版本指针与 `latest.json` 切回上一已公证稳定版本（如 `1.3.23` 或 `1.4.0`），并核验 `curl -fsSL https://stype.sopc.club/updater/latest.json` 的版本号与 `https://stype.sopc.club/` HTTP `200` 状态码。
   - 注意：Tauri 客户端仅在远端 `latest.json` 版本号严格高于本地版本时自动提示更新；若需让已升到高版本的少量测试机降级，引导用户下载里程碑 `.dmg` 或运行上述 `--restore-app` 覆盖安装即可。
