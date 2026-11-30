# Stype 私有更新源方案（NAS 优先，VPS 兜底）

日期：2026-07-16

## 结论

可以实现。当前最稳的方案不是“服务器主动推送”，而是沿用 Tauri updater 的签名更新链路：客户端点击“检查更新”后，先访问局域网 NAS manifest；如果不在局域网或 NAS 不可达，再访问公网 VPS manifest。

这样有三个好处：

- 安装包和 manifest 都掌握在我们自己的 NAS/VPS 上，不依赖 GitHub Release 作为主发布源。
- updater 仍校验 Tauri 签名，NAS/VPS 被误改也不能伪造可安装更新。
- 同一套机制以后可以复用到其他 Tauri 项目和桌面 app。

## 目标链路

客户端内置两个 endpoint，按顺序检查：

```text
http(s)://<懒猫微服 NAS 内网地址>/stype/releases/stable/latest-{{target}}-{{arch}}-lan.json
https://<阿里云 VPS 更新域名>/stype/releases/stable/latest-{{target}}-{{arch}}-public.json
```

LAN manifest 里的 `url` 指向 NAS 上的 updater artifact；Public manifest 里的 `url` 指向 VPS 上的同名 artifact。这样局域网内走 NAS，外网走 VPS。

## 已核实地址与仍需确认项

已从 mchat / LC3 / skywebssh 现有链路核实：

- VPS：`release-vps` / `release-vps` / `release-vps`，IP `release-vps.example`。
- 当前可用公网静态下载根：`https://im.morewater.top/downloads/`，对应 VPS `/var/www/mchat-release/downloads/`。
- LC3/NAS 管理入口：`ssh nas-host`。
- LC3/NAS 局域网 IP：`lan-host.example`。
- LC3/NAS 大容量存储：`/lzcsys/data`。

仍需创建：

- LC3/NAS 内网静态文件服务；当前 `lan-host.example:80/443` 不可用。
- 中性公网更新域名；`updates.morewater.top` 当前尚未解析，VPS 也没有对应证书。

短期过渡可以使用：

```bash
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://im.morewater.top/downloads/stype/releases/stable"
```

2026-07-16 补记：Stype `1.3.4` 的 AppOps 发布已先采用项目独立官网域名作为公网更新/下载根：

```bash
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://stype.morewater.top/downloads/stable"
```

对应官网由 AppOps `existing` 模式发布，线上下载为：

```text
https://stype.morewater.top/downloads/stable/1.3.4/Stype_1.3.4_aarch64.dmg
```

这不改变本文的长期建议：统一更新源仍应逐步迁到中性 `updates.morewater.top`，NAS/LAN 源仍需另行落地。

长期推荐使用：


```bash
export OPENLESS_UPDATE_LAN_BASE_URL="http://lan-host.example:8765/software-releases/stype/stable"
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://updates.morewater.top/software-releases/stype/stable"
```

完整跨项目方案见同目录 `2026-07-16-software-distribution-hub.zh-CN.md`。

## 构建种子版本

旧客户端的 updater endpoint 已经写死在旧 app 包里，因此第一次迁移必须手动安装一个“私有更新源种子版本”。这次安装后，以后就可以在 app 内点击检查更新。

```bash
cd ~/Documents/New\ project/openless/openless-all/app

# 必须设置 Tauri updater 私钥，否则不会生成 .app.tar.gz.sig。
export TAURI_SIGNING_PRIVATE_KEY_PATH="/path/to/tauri-private.key"

export OPENLESS_UPDATE_LAN_BASE_URL="http://<nas>/stype/releases/stable"
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://<vps-domain>/stype/releases/stable"

INSTALL=0 ./scripts/build-mac.sh
```

`scripts/build-mac.sh` 会在检测到私有更新源环境变量时，把 NAS/VPS endpoints 注入 Tauri 构建配置；没有设置这些变量时，仍保留仓库默认的 GitHub endpoints。

## 生成发布 manifest

构建完成后，为每个目标平台生成 manifest：

```bash
OPENLESS_UPDATE_TARGET=darwin \
OPENLESS_UPDATE_ARCH=aarch64 \
OPENLESS_UPDATE_LAN_BASE_URL="$OPENLESS_UPDATE_LAN_BASE_URL" \
OPENLESS_UPDATE_PUBLIC_BASE_URL="$OPENLESS_UPDATE_PUBLIC_BASE_URL" \
node scripts/write-updater-manifest.mjs
```

会生成类似文件：

```text
src-tauri/target/release/bundle/latest-darwin-aarch64-lan.json
src-tauri/target/release/bundle/latest-darwin-aarch64-public.json
```

同时需要发布 updater artifact：

```text
src-tauri/target/release/bundle/macos/OpenLess_aarch64.app.tar.gz
src-tauri/target/release/bundle/macos/OpenLess_aarch64.app.tar.gz.sig
```

NAS 目录放 LAN manifest + artifact；VPS 目录放 Public manifest + artifact。

## 版本号规则

以后每次发新包必须 bump 版本号，不能只换二进制 SHA。updater 依赖 manifest `version` 判断是否有更新。

当前项目需要同步的版本号位置：

- `package.json`
- `package-lock.json` 的 root `version`
- `package-lock.json` 的 `packages[""].version`
- `src-tauri/tauri.conf.json`
- `src-tauri/Cargo.toml`
- `src-tauri/Cargo.lock` 里 `name = "openless"` 对应条目

建议种子版本直接升到下一个正常版本，例如 `1.3.3`，不要继续沿用 `1.3.2-1`。

## 发布操作建议

1. bump 版本号。
2. 本机构建并生成签名 updater artifact。
3. 生成 LAN/Public 两份 manifest。
4. 上传 NAS 与 VPS。
5. 用一台已安装种子版本的机器点击“检查更新”验证。
6. 通过 skyssh/局域网安装种子版本到旧机器。
7. 以后只发布新版本到 NAS/VPS，不再逐台覆盖 app。

## 风险和边界

- 这不是主动推送；客户端必须点击“检查更新”，或未来再加后台定期检查。
- 旧版无法自动切到私有源，必须先手动安装一次种子版本。
- 回滚不能简单把 manifest 改回低版本；如果要通过 updater 回滚，需要把回滚包用更高版本号重新发布。
- 公网 VPS 建议只暴露静态下载目录，并使用 HTTPS；Tauri 签名负责更新包完整性，但 HTTPS 能减少中间网络问题。
