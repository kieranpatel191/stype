# Stype 官网 AppOps existing 发布记录

日期：2026-07-16
用途：记录 Stype 官网从实战包源码上线到 `stype.morewater.top` 的当前真相源、发布方式和后续维护规则。

## 结论

Stype 官网当前不是 AppOps 自动生成的 `managed` 下载页，而是项目已有官网，由 AppOps 以 `existing` 模式发布。

- 线上地址：`https://stype.morewater.top/`
- 官网源码：`~/Desktop/mshare/stype-实战包/stype-video/site-light`
- AppOps 项目配置：`.appops/stype.json`
- 当前官网展示版本：`1.3.22`（2026-09-29 更新）
- 当前主标语：`语言即世界`
- 当前下载链接：`/downloads/stable/1.3.22/Stype_1.3.22_aarch64.dmg`

以后官网文案、下载链接、404、小幅视觉修正都应先改实战包里的 `site-light` 源码，再通过 AppOps 发布。不要再用默认模板覆盖这个官网。

## 文档架构定位

这条记录放在主 app 项目的 `docs/zh-CN/`，因为它连接了三件事：

1. AppOps 发布配置和版本制品在主 app 项目内。
2. 官网源码在独立实战包内。
3. 线上域名、下载清单、DMG 和 404 路由在 VPS 上。

后续记录建议按这个分工维护：

| 内容 | 更新位置 |
|---|---|
| 官网当前发布事实、发布命令、线上验证 | 本文 |
| 自研软件统一分发源、NAS/VPS 架构 | `docs/zh-CN/2026-07-16-software-distribution-hub.zh-CN.md` |
| Tauri updater 私有源和版本号规则 | `docs/zh-CN/2026-07-16-private-updater-source.zh-CN.md` |
| 局域网旧机器手动部署经验 | `docs/zh-CN/2026-07-16-lan-deploy-handoff.zh-CN.md` |
| 官网创意、视频、页面素材状态 | `~/Desktop/mshare/stype-实战包/README-开箱先读.md` 和 `docs/07-stype-两线作战.zh-CN.md` |

## 当前 AppOps 配置

主配置：

```text
~/Documents/New project/openless/openless-all/app/.appops/stype.json
```

已注册配置：

```text
~/.config/appops/projects/stype.json
```

关键字段：

```text
websiteMode: existing
domain: stype.morewater.top
websiteDir: ~/Desktop/mshare/stype-实战包/stype-video/site-light
websitePublishCommand: scripts/publish-stype-website.sh
websiteVerifyCommands: scripts/verify-stype-website.sh
```

发布脚本会从 `site-light` 复制静态官网，排除草稿、归档组件、Markdown 和旧占位下载目录，并注入 AppOps 生成的 `latest.json` 与 `release.json`。

线上 Nginx 的 404 已配置为站内 `404.html`。Nginx 配置位于 VPS 的 `/etc/nginx/sites-enabled/stype.morewater.top`。

## 当前已同步的官网修改

2026-09-29 已完成并上线：

- 发布 Stype `1.3.22`，新增 morewater ASR，更新原站下载链接、版本、体积与简短更新说明。
- Developer ID、Apple 公证、staple、Gatekeeper、启动检查通过；VPS/NAS 五个制品校验一致。
- AppOps 成功任务 `20260929-105745-1c1373f9`；详见 `2026-09-29-morewater-asr.zh-CN.md`。

2026-07-24 已完成并上线：

- 发布 Stype `1.3.21` macOS Apple Silicon 稳定版。
- Developer ID 签名、Apple 公证、staple、Gatekeeper 和启动冒烟均通过。
- 官网版本、DMG 下载地址与 updater 稳定清单同步到 `1.3.21`。
- VPS、NAS 与本地 AppOps 归档的五个发布制品 SHA-256 一致。

2026-07-16 已完成并上线：

- 用实战包浅色官网替换早期粗糙下载页。
- 版本号同步到 `1.3.4`。
- 两处下载按钮改为真实 DMG：`/downloads/stable/1.3.4/Stype_1.3.4_aarch64.dmg`。
- 首页标题从“说，即是世界”改为“语言即世界”。
- 片尾“说，就是打字”同步改为“语言即世界”。
- 移除线上页面里旧的 `assets/dl` 占位下载路径。
- 404 页面接入 Nginx。
- 移动端标题和按钮做了防挤压处理。

## 发布命令

只更新官网时，不创建新的 app 版本；复用最近一次正式 release 的制品和清单。

```bash
cd ~/Documents/New\ project/openless/openless-all/app
APPOPS="$HOME/.codex/skills/appops/scripts/appops"

$APPOPS website stype --dry-run
$APPOPS website stype
```

发布后可直接跑项目验证脚本：

```bash
bash scripts/verify-stype-website.sh 1.3.22 stype.morewater.top
```

如果 app 本体发新版，先提升 app 版本号并准备好 `site-light/index.html` 里的 `app-version`、下载链接和更新说明，再执行 AppOps release，由其在制品验证和同步完成后发布官网。

## 验证标准

最低验证：

```bash
curl -fsS https://stype.morewater.top/ | grep -F '语言即世界'
curl -fsS https://stype.morewater.top/latest.json | python3 -m json.tool >/dev/null
curl -fsSI https://stype.morewater.top/downloads/stable/1.3.22/Stype_1.3.22_aarch64.dmg
bash scripts/verify-stype-website.sh 1.3.22 stype.morewater.top
```

浏览器验收还需要看桌面和移动端首屏，尤其是：

- 主标题是否显示“语言即世界”。
- 下载按钮是否可见且不挤压。
- 视频和 logo 是否加载。
- 404 是否进入站内页面。

## 边界和风险

- 官网发布不等于 app 发版；app 制品仍以 AppOps release 记录和 `~/.local/share/appops/releases/stype/stable/<version>/` 为准。
- 目前官网同域承载下载路径 `https://stype.morewater.top/downloads/stable/...`。长期中性分发域和 NAS/LAN 加速源仍按统一分发源文档推进。
- `latest.json` / `release.json` 来自最近正式 app release；如果历史 release 里残留旧网站模式字段，以当前 `.appops/stype.json` 的 `websiteMode: existing` 为准。
- 不要把 DNS secret、SSH 私钥、Tauri updater 私钥或 Apple 凭据写入本文或实战包文档。
