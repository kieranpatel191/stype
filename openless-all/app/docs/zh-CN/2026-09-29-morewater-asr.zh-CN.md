# Stype 1.3.22：morewater ASR

## 配置与行为

- 设置 → 提供商 → ASR 新增 `morewater`，使用独立的系统凭据库条目，保留原有火山引擎配置。
- 协议复用火山引擎 bigasr/SAUC WebSocket；不走 OpenAI 音频转写 HTTP 接口。
- 默认接口：`wss://api.morewater.vip/asr/v3/sauc/bigmodel`，可编辑。
- 默认 Resource ID：`volc.seedasr.sauc.duration`。
- 在 `API Key（新版控制台）` 中填写 morewater 的 `sk-` 站点令牌；本机已保存用户提供的临时测试令牌，用户可替换。
- 新建 morewater 配置的 App ID / Access Token 为空。API Key 存在时仅发送 `X-Api-Key`，不发送旧版认证头。
- 凭据不内置在源码、安装包或本文中；其他机器首次选择时需要填写自己的令牌。
- 首次选择会补齐地址和 Resource ID，后续切换不覆盖已保存的自定义值。
- 听写、语音问答、助手录音和连接验证共享同一套可覆盖地址的火山 ASR 客户端。

## 变更位置

- `src/pages/Settings.tsx`、`src/pages/settings/shared.tsx`、五种语言资源：供应商预设和设置表单。
- `src-tauri/src/persistence.rs`：morewater 首次启用默认值。
- `src-tauri/src/asr/volcengine.rs`、`src-tauri/src/coordinator.rs`：运行时使用保存的接口地址，空地址仍回退官方默认值。
- `src-tauri/src/commands.rs`：连接检查、模型列表和配置状态复用火山协议。
- 五处版本文件同步为 `1.3.22`。

## 已验证

- `npm run build` 与 `npx --no-install tsx src/lib/providerSetup.test.ts` 通过。
- 火山 ASR 单测 11 项通过；凭据/路由相关单测 3 项通过。
- 显式运行 `morewater_live_connection`：真实 WebSocket 连接通过；使用 16kHz 单声道 s16le 合成中文音频完成转写，最终文本包含“语音识别测试”。
- `cargo build --release` 与项目本机打包脚本通过，使用 Developer ID `42M7GZT4B7` 签名。
- 已更新 `/Applications/Stype.app` 为最终公证包；安装包匹配检查通过，版本 `1.3.22`，二进制 SHA-256 为 `d58eed205f0f34a6d9472bd031e9ade5bd5e96b605199c9d7a575d79ffeb954d`。
- 真实 Stype 设置窗口选择 morewater、保存令牌后显示“连接检查通过”；重启后首页仍显示 morewater 已配置。

## 本次范围

本次完成本机更新、Apple 公证和官网正式发布，尚未直接安装到局域网其他电脑。合成语音转写验证不替代真人麦克风和目标应用插入验收。

## 正式发布记录

- AppOps 成功任务：`20260929-105745-1c1373f9`，完成时间 `2026-09-29T02:58:05Z`。
- 官网：`https://stype.morewater.top/`，沿用原网站，只修改版本、下载地址、体积和更新说明。
- DMG：`https://stype.morewater.top/downloads/stable/1.3.22/Stype_1.3.22_aarch64.dmg`。
- DMG 大小：`182663065` 字节；SHA-256：`a77bfb0699308918aa3b042f4769fe8939ff7d3fec903116272129824b36a1c2`。
- 网站部署：`/var/www/appops-sites/stype/deployments/website-1.3.22-20260929-025758`。
- VPS、NAS 和本地五个制品的 SHA-256 一致；稳定 updater 清单已同步到 `1.3.22`。
- 两份 app 和 DMG 均已获 Apple 公证通过，staple、Gatekeeper 和单实例退出后的启动冒烟通过。
- 公开页面检查、Chrome 中的版本/下载链接/更新说明检查通过；公网 Range 下载返回 HTTP 206，前 65536 字节与本地一致。整包公网下载在 60 秒内未完成，属于实测带宽限制；站点本机 HTTPS 整包下载的 SHA-256 与原始 DMG 一致。
- 公网上传中止后，以已验证的前缀和分片恢复 DMG，完整校验后恢复 AppOps 发布。恢复过程保留在任务日志与 `~/.local/share/appops/operations/stype/`。
- AppOps 新增旧版制品差量基准、同版本重试复用和远端完整 SHA-256 门禁，22 项测试通过。官网同步复用原部署的未修改资源。
- LC3 当前 LAN 地址实测为 `lan-host.example`，本次归档通过临时 SSH 复用会话走 LAN；原 VPS 隧道配置保留。

构建存在既有字体资源与 Rust warning；本次相关文件的 `git diff --check` 通过。整个工作区包含本次开始前已有的修改，未清理或回退。

旧版应用保留在 `~/.local/share/appops/stype-before-morewater-Nm4nML/Stype.app`，用于本机回退。

## 复验

```bash
npm run build
npx --no-install tsx src/lib/providerSetup.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib asr::volcengine::tests
cargo test --manifest-path src-tauri/Cargo.toml --lib commands::tests::volcengine_asr_
```

真实网络测试默认忽略，显式提供 `STYPE_ASR_TEST_TOKEN` 后运行：

```bash
cargo test --manifest-path src-tauri/Cargo.toml --lib morewater_live_connection -- --ignored
```

如需验证转写，额外设置 `STYPE_ASR_TEST_PCM` 指向 16kHz 单声道 s16le 文件，并设置 `STYPE_ASR_TEST_EXPECTED` 为应出现的测试短语。不要把真实令牌写入命令历史、测试源码或报告。
