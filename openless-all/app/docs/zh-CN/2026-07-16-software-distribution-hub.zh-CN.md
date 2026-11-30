# 自研软件统一分发源方案

日期：2026-07-16

2026-09-29 补充：LC3 当前局域网地址实测为 `lan-host.example`，SSH 22 端口可达，主机身份仍为 `nas-host`。下文 `lan-host.example` 是 7 月的历史地址；新操作须使用当前实测地址。`nas-host` 公网隧道继续保留为备用入口。

## 结论

建议把所有自研软件、安装包、更新 manifest 和普通下载都纳入同一套“私有分发源”：

- **VPS 做公网静态源、TLS 入口、最近版本缓存和下载页**。
- **懒猫微服 LC3/NAS 做内网发布仓库、长期归档、大包存储和可选 LAN 加速源**。
- **不要让公网下载长期反代回 NAS**，除非是临时调试或明确的内网服务；静态包应该同步到 VPS 后由 VPS 直接返回。

这条路线不只适用于 Stype，也适用于 mchat、Electron 应用、Tauri 应用、CLI、模型包、小工具和发布页附件。

## 已核实的当前地址

公网入口：

```text
VPS SSH alias: release-vps / release-vps / release-vps
VPS IP:        release-vps.example
公网域名:       im.morewater.top / morewater.top
```

mchat 当前公网静态下载：

```text
https://im.morewater.top/downloads/
VPS path: /var/www/mchat-release/downloads/
```

已验证：

- `https://im.morewater.top/app/version.json` 返回 200。
- `https://morewater.top/app/version.json` 返回 200。
- `https://im.morewater.top/downloads/mchat-2.1.0-20260714-1956/SHA256SUMS.txt` 返回 200。
- `im.morewater.top` / `morewater.top` 均解析到 `release-vps.example`。

LC3 / NAS：

```text
SSH 主入口: ssh nas-host
SSH 链路:   本机 -> release-vps -> VPS 127.0.0.1:<PORT> -> LC3 SSH
LAN IP:    lan-host.example
存储根:     /lzcsys/data
可用空间:   约 1.9T
```

已验证：

- `mchat-reverse-tunnel.service` active。
- `lc3-ops-tunnel.service` active。
- LC3 主机名：`nas-host`。
- `/lzcsys/data` 有大容量空间，适合作为长期发布仓库。

未验证 / 当前不存在：

- `lan-host.example:80` / `:443` 当前没有可用 HTTP 静态入口。
- `updates.morewater.top`、`dl.morewater.top`、`software.morewater.top` 当前未解析。
- VPS 当前没有 `updates.morewater.top` 证书。

## 架构选择

### 方案 A：VPS 做公网源，NAS 做内网源和归档

推荐。

```text
发布机
  -> LC3/NAS: /lzcsys/data/software-releases/<project>/<channel>/<version>/
  -> VPS:     /var/www/software-releases/<project>/<channel>/<version>/

内网客户端优先:
  http://lan-host.example:8765/software-releases/...

公网客户端兜底:
  https://updates.morewater.top/software-releases/...
```

优点：

- 公网下载稳定，不依赖家里网络、NAS 在线状态或反向隧道吞吐。
- NAS 保留大容量归档和内网高速分发。
- VPS 只放最近版本和 manifest，磁盘压力可控。
- Tauri/Electron/CLI 都能复用同一目录结构。

代价：

- 每次发布需要同步到两个位置。
- 需要部署一个小的 LC3 静态文件服务。
- 需要新建 `updates.morewater.top` DNS、Nginx 和证书。

### 方案 B：VPS 只做公网反代，中转到 NAS

不推荐作为默认下载源。

问题：

- 公网下载完全依赖 NAS 在线、家里网络上行和反向隧道。
- 大包下载会占用业务隧道资源，可能影响 mchat/Tinode/Agent Gateway。
- 断点续传、Range、超时和缓存更复杂。
- 安全边界变差：静态包下载本来不需要碰 NAS runtime。

适用场景：

- 临时测试。
- 管理后台。
- 需要 NAS 实时状态的动态服务。

### 方案 C：所有东西只放 VPS

可作为短期起步，不适合长期归档。

优点是简单，缺点是 VPS 当前磁盘约 69G、已用约 52G、可用约 14G。mchat 两个历史下载目录已经各约 700MB；如果多个项目长期保留所有版本，VPS 很快会变成清理负担。

## 推荐目录结构

NAS：

```text
/lzcsys/data/software-releases/
  stype/
    stable/
      1.3.3/
      latest-darwin-aarch64-lan.json
      latest-darwin-aarch64-public.json
    beta/
  mchat/
  t8-penguin-canvas/
  tools/
```

VPS：

```text
/var/www/software-releases/
  stype/
    stable/
      1.3.3/
      latest-darwin-aarch64-public.json
    beta/
  mchat/
  tools/
```

公网 URL：

```text
https://updates.morewater.top/software-releases/stype/stable/latest-darwin-aarch64-public.json
https://updates.morewater.top/software-releases/stype/stable/1.3.3/OpenLess_aarch64.app.tar.gz
```

LAN URL：

```text
http://lan-host.example:8765/software-releases/stype/stable/latest-darwin-aarch64-lan.json
http://lan-host.example:8765/software-releases/stype/stable/1.3.3/OpenLess_aarch64.app.tar.gz
```

## Stype 当前可用配置建议

2026-07-16 补记：Stype `1.3.4` 已先通过 AppOps 发布到独立官网域名：

```text
官网: https://stype.morewater.top/
下载: https://stype.morewater.top/downloads/stable/1.3.4/Stype_1.3.4_aarch64.dmg
当前 AppOps websiteMode: existing
当前官网源码: ~/Desktop/mshare/stype-实战包/stype-video/site-light
```

这属于项目级官网和下载页的当前落地状态；中性统一分发源 `updates.morewater.top` 和 NAS/LAN 加速源仍是长期架构目标。官网发布细节见 `2026-07-16-stype-official-website-appops-existing.zh-CN.md`。

短期不新建域名时，可以先用 mchat 已有公网静态路径：

```bash
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://im.morewater.top/downloads/stype/releases/stable"
```

但这只是过渡方案。正式推荐：

```bash
export OPENLESS_UPDATE_LAN_BASE_URL="http://lan-host.example:8765/software-releases/stype/stable"
export OPENLESS_UPDATE_PUBLIC_BASE_URL="https://updates.morewater.top/software-releases/stype/stable"
```

注意：LAN URL 需要先在 LC3 上部署静态文件服务；Public URL 需要先配置 DNS、证书和 Nginx。

## 版本号规则

所有会被自动更新器识别的软件，每次发布必须升版本号。

建议规则：

- 正式版：`1.3.3`、`1.3.4`
- 热修：`1.3.4+20260716.1` 或项目支持的等价 build 元数据
- Beta：`1.3.4-beta.1`

不要用“同版本号 + 新 SHA”作为自动更新依据。SHA 只用于人工核验和防篡改；自动更新的判断应该靠 manifest 版本号。

## 下一步落地顺序

1. 在 VPS 新建中性域名：`updates.morewater.top`。
2. 配置 Aliyun DNS 指向 `release-vps.example`。
3. 在 VPS 配置 Nginx：`/software-releases/` -> `/var/www/software-releases/`。
4. 为 `updates.morewater.top` 申请/续签 TLS 证书。
5. 在 LC3 新建 `/lzcsys/data/software-releases/`。
6. 在 LC3 启动只读静态服务，内网监听 `lan-host.example:8765`。
7. 写一个通用发布脚本：生成 manifest、校验 SHA、同步 NAS 与 VPS、做 HEAD/Range smoke。
8. Stype 构建一个种子版本，endpoint 顺序为 LAN -> Public。
9. 旧机器手动安装一次种子版本；之后走应用内更新。
10. mchat、T8、其他工具逐步迁入同一目录规范。

## 风险边界

- 不把 LC3 业务端口直接暴露公网。
- 不让公网下载默认穿 mchat 业务隧道回 NAS。
- 不在文档、日志、聊天中打印 DNS secret、SSH 私钥或 updater 私钥。
- VPS 需要保留清理策略：只保留最近 N 个版本，完整历史在 NAS。
- 对 macOS app，自动更新包签名和 Apple 公证是两条线；updater 签名保证包完整性，Gatekeeper 体验还要看 Developer ID / notarization。
