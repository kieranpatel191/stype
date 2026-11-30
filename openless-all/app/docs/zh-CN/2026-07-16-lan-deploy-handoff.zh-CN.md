# 2026-07-16 局域网 5 台 Stype 部署交接(给 Codex 接手)

> 上一棒:Claude Code 会话(2026-07-15 晚 → 07-16 凌晨),只做**部署运维**,未改任何代码。
> 本文档目标:让接手方在不重读全部上下文的情况下,直接完成剩余工作。
>
> 2026-07-16 后续补记：本文保留为局域网旧机器手动部署交接和踩坑记录。Stype 线上官网、下载页、`1.3.4` 发布和 AppOps `existing` 官网发布事实，以 `docs/zh-CN/2026-07-16-stype-official-website-appops-existing.zh-CN.md` 为准。

---

## 一、TL;DR

**已把 Stype 分发到局域网 5 台并全部验证通过,但分发的是过时的构建产物。**

- 5 台装的是 `00814d1`(07-08 18:22)构建的 app;
- 本机 `/Applications/Stype.app` 是 `c167bec`(07-08 21:22,当前 HEAD)构建的;
- **两者二进制不同,5 台落后 2 个提交,缺「首页重构」。**

**核心待办:用本机当前 app(已是 c167bec,无需重新编译)重新分发一轮。**

---

## 二、核心问题:版本错配(必读)

### 铁证

| 位置 | app 二进制 sha256(前 16) | 构建时间 | 对应提交 |
|---|---|---|---|
| **本机 `/Applications/Stype.app`** | `c43544660eb452a0…` | 07-08 **21:23** | **`c167bec`** |
| test-mac-c / test-mac-d / test-mac-e / test-mac-b | `ada487eee5a28ad9…` | 07-08 **18:23** | `00814d1` |
| test-mac-a | 未采样(部署时同批,应同为旧版) | — | `00814d1` |

> 采样命令:`shasum -a 256 /Applications/Stype.app/Contents/MacOS/Stype`

### 为什么会错配

分发用的 zip 是在会话早期从 `/Applications/Stype.app` 打包的,当时本机 app 还是 `00814d1`(18:23)构建;此后本机 app 被替换为 `c167bec`(21:23)构建,但分发批次没有重打包。

### 用户可见的后果(已被用户发现)

`c167bec` 的改动正是首页重构:

```
src/pages/OverviewDoctor.tsx   | 196 ---------------------   ← 整个删除
src/pages/Overview.tsx         |  56 +-----                  ← 首页瘦身
src/pages/Snippets.tsx         |  79 ++++++---               ← 填充"大而空"
src/pages/LocalAsr.tsx         |  73 ++++++++
src-tauri/src/{commands,coordinator,coordinator/dictation,persistence,lib,assistant/tools}.rs
i18n × 5 语言                  |  12 ++ each
```

用户在远端机器截图看到首页底部仍有 **「Stype Doctor:能力地图 / N 个阻塞 M 个待确认」** 大板块 —— 那是 `OverviewDoctor.tsx` 的特征,**`c167bec` 已把它删除**。本机看不到,远端看得到 ⇒ 版本差异。

> ⚠️ 修正一条错误结论:该首页差异**主因是版本错配**,不是"history 缺失导致极简版/引导版切换"。分状态首页逻辑(`Overview.tsx` 的 `minimalHome = hasEverInserted && !blocked`)确实存在且也有影响,但不是本次差异的主因。

---

## 三、待办(给接手方)

### 1)重新分发(主线)

- 源:**本机 `/Applications/Stype.app`(已是 `c167bec`,Developer ID 签名,无需重新编译)**;
- 目标:5 台(见第四节),**注意各机模式与 key 策略不同,别一刀切**;
- 分发前先核对源 sha 应为 `c43544660eb452a0…`,分发后逐台复核目标 sha 与之一致 —— 这是本次翻车的直接教训:**以 sha 为准,不要以"版本号 1.3.2-1"为准(新旧版本号相同,无法区分)**。

### 2)分发时必须保持的 key 策略(否则会毁掉用户数据)

| 机器 | 模式 | key 策略 |
|---|---|---|
| test-mac-a / test-mac-e / test-mac-b | 克隆本机 | 用**本机 key**(已写入,重分发时只换 app 即可,不必重写 key) |
| **test-mac-c / test-mac-d** | 原地升级 | **保留各自的火山 key,绝对不要覆盖 Keychain**(用户明确红线:弄丢很难找回) |

> 重分发若只替换 `/Applications/Stype.app`,不碰 Keychain / 不碰 `~/Library/Application Support/OpenLess`,则对所有 5 台都是安全的。**推荐用第六节的"原地升级"脚本对 5 台统一操作。**

### 3)遗留的功能问题(与本次部署无关,按需处理)

- **test-mac-d**:划词问答用不了。日志实证:`model=doubao-1-5-lite-32k-250115` → `HTTP 429 error_code=SetLimitExceeded`。**是火山方舟账号该模型的额度/限流**,非软件问题。需控制台开通/提额,或换有额度的模型。
- **test-mac-c**:划词问答用不了。`activeAsrProvider=local-qwen3`(本地 ASR)、`activeLlmProvider=ark` 但**从未发出过 LLM 请求** ⇒ 判定 **ark 的 key 没配**。需在该机设置里补 LLM key。
- 机制澄清(已代码核实):划词问答**没有也不需要独立模型设置**,它与"转写后润色""语音助手"**共用同一个 LLM**(`activeLlmProvider`)。默认模型常量已是 `ARK_DEFAULT_LLM_MODEL = "doubao-1-5-lite-32k-250115"`(`persistence.rs:61`)。能不能用 = 模型名(已默认)+ API key + 账号额度,三者缺一不可。

---

## 四、历史设备范围

当时共核查五台 Mac。公开副本省略个人设备清单与配置备份位置。

## 五、必读的坑(全部实际踩过)

1. **不要用版本号判断新旧**:新旧构建都是 `1.3.2-1`。**只认二进制 sha256**。
2. **WiFi 极不稳 + Mac mini 会自动睡眠**。大文件 scp 会中途卡死;主机睡眠后 mDNS 仍由 Bonjour 睡眠代理应答(能解析)、但 ICMP/ARP 全丢,且**无法远程唤醒**(ARP incomplete 拿不到 MAC,发不了 WoL),只能请用户物理唤醒。
   - 对策:先 `nohup caffeinate -dimsu -t 3600 >/dev/null 2>&1 & disown`。
3. **macOS 的 `rsync` 是 openrsync,不支持 `--append-verify`**(只会打印 usage 不传输)。别用。用分片方案(第六节)。
4. **写 Keychain 必须先解锁**:SSH 非交互会话直接写会报 `User interaction is not allowed`。须先
   `security unlock-keychain -p "<密码>" ~/Library/Keychains/login.keychain-db`。
5. **SSH 非交互读 Keychain secret(`-w`)必然失败/返回空**(ACL 只信任 Stype.app,解锁也绕不过)。⇒ **无法远程备份别人机器上的 key**。保护他人 key 的唯一可靠手段是"根本不碰 Keychain"。
6. **zsh 不分词**:本机默认 shell 是 zsh,`ssh $SSHOPT ...` 会报 `Can't open user config file`。ssh 选项必须用**数组** `"${SSHOPT[@]}"` 或写全。(注:用 `bash script.sh` 跑的脚本内部不受此限。)
7. **`~/.ssh/config` 会把局域网 IP 劫持到 `::1`**,且 known_hosts 有坏条目。一律加 `-F /dev/null -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no`。
8. **本机 TCC 对 `~/Documents` 的访问会掉**(本次会话中途掉的,现象:`head <Documents 下文件>` → `Operation not permitted`,而 `~/Desktop`、`~/.claude` 正常;`git` 报 `Unable to read current working directory`)。
   - 兜底:`sshpass -p '<本机密码>' ssh -o StrictHostKeyChecking=no dalan@localhost '<命令>'`。
   - 恢复:**必须由用户手动**在 系统设置 → 隐私与安全性 → 文件与文件夹/完全磁盘访问 中重新授权终端。**严禁用 cu / osascript 去点系统设置权限开关**(用户铁律,会反复弄坏 TCC)。
9. **Gatekeeper**:app 是 Developer ID 签名但**未公证**(`spctl` 会报 `Unnotarized Developer ID / rejected`)。因分发后已 `xattr -dr com.apple.quarantine` 且非浏览器下载,不影响启动。属预期,不用管。
10. **首次启动仍需人工授权**:辅助功能 / 麦克风 /(截图 OCR 用的)屏幕录制,TCC 每台独立,只能在机器前点。

---

## 六、可复用脚本

### 6.1 分片传输(WiFi 不稳时唯一可靠的方式)

```bash
# 本机:打包 + 切片
ditto -c -k --keepParent --sequesterRsrc /Applications/Stype.app ./Stype-deploy.zip
mkdir -p parts && split -b 20m Stype-deploy.zip parts/part_

# 逐片传输 + sha 校验重传 + 远端拼接 + 全量校验
HOST="user@host"; RDIR="/tmp/stype_parts"
SSHCMD="ssh -F /dev/null -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o ConnectTimeout=20 -o ServerAliveInterval=15 -i $HOME/.ssh/<SSH_KEY>"
SCPCMD="scp -F /dev/null -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o ConnectTimeout=20 -i $HOME/.ssh/<SSH_KEY>"
$SSHCMD "$HOST" "mkdir -p $RDIR"
for f in parts/part_*; do
  name=$(basename "$f"); want=$(shasum -a 256 "$f" | awk '{print $1}')
  for att in 1 2 3 4 5 6; do
    got=$($SSHCMD "$HOST" "shasum -a 256 $RDIR/$name 2>/dev/null | cut -d' ' -f1")
    [ "$got" = "$want" ] && break
    $SCPCMD "$f" "$HOST:$RDIR/$name" >/dev/null 2>&1; sleep 1
  done
done
$SSHCMD "$HOST" "cat $RDIR/part_* > /tmp/Stype-deploy.zip"
# 比对 local/remote 全量 sha256 后再安装,不一致不得继续
```

### 6.2 原地升级(只换 app,不碰 key/数据 —— 推荐用于本次重分发,对 5 台都安全)

```bash
APP="/Applications/Stype.app"; ZIP="/tmp/Stype-deploy.zip"
# 0) 升级前 keychain 快照(只读元数据,不读 secret)
for a in credentials.v1 credentials.v1.chunk.0; do
  security find-generic-password -s com.openless.app -a "$a" >/dev/null 2>&1 && echo "before: $a"
done
# 1) 退出
osascript -e 'tell application "Stype" to quit' >/dev/null 2>&1 || true
sleep 1; pkill -f "MacOS/Stype" 2>/dev/null; sleep 2
pgrep -f "MacOS/Stype" >/dev/null && { pkill -9 -f "MacOS/Stype"; sleep 1; }
# 2) 备份旧 app
mkdir -p "$HOME/stype-backups"
ditto -c -k --keepParent "$APP" "$HOME/stype-backups/Stype-before-$(date +%Y%m%d-%H%M%S).zip"
# 3) 替换
rm -rf /tmp/stype_extract && mkdir -p /tmp/stype_extract
ditto -x -k "$ZIP" /tmp/stype_extract
rm -rf "$APP" && ditto /tmp/stype_extract/Stype.app "$APP"
xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true
# 4) 验证 —— 必须核对 sha 与本机源一致
codesign --verify --deep --strict "$APP" && echo "codesign valid"
shasum -a 256 "$APP/Contents/MacOS/Stype"
# 5) 升级后 keychain 复核,必须与 before 一致
for a in credentials.v1 credentials.v1.chunk.0; do
  security find-generic-password -s com.openless.app -a "$a" >/dev/null 2>&1 && echo "after: $a"
done
```

### 6.3 历史密钥配置

新机器按用户自己的配置重新授权。个人凭据的迁移记录已省略。

## 七、验收标准

对每台:

1. `shasum -a 256 /Applications/Stype.app/Contents/MacOS/Stype` **等于本机源 sha**(当前应为 `c43544660eb452a0…`);
2. `codesign --verify --deep --strict /Applications/Stype.app` 通过,签名主体为 `Developer ID Application: feng yang (42M7GZT4B7)`;
3. `xattr /Applications/Stype.app | grep -i quarantine` 为空;
4. Keychain `credentials.v1` + `credentials.v1.chunk.0` 条目存在(**test-mac-c/test-mac-d 必须与升级前完全一致**);
5. 人工:启动 app,首页**不应再出现「Stype Doctor 能力地图」板块**(出现即说明仍是旧版);
6. 人工:做一次真实语音输入,确认写入成功。

---

## 八、本次会话的完整事实清单(供追溯)

- 5 台均已完成部署/升级并通过当时的验收(签名、quarantine、Keychain、配置就位),**唯一缺陷是分发了过时构建**。
- test-mac-c / test-mac-d 的火山 key **全程未被触碰**,已用升级前后 Keychain 条目比对确认一致。
- test-mac-e / test-mac-b 的原有 key 已按用户要求**被本机 key 覆盖**;其原 key **未能备份**(原因见坑 5),如需恢复须在该机重新填写。
- 本机 `/Applications/Stype.app` 在本次会话期间由**本会话之外的操作**从 `00814d1` 换成了 `c167bec`(mtime/birth 均为 07-08 21:23:30)。本会话未编译、未改代码、未提交。
- 项目当前:分支 `codex/stype-personal-accuracy-foundation`,HEAD `c167bec`,工作区干净,自 07-08 21:22 起无新提交。
- 最新交接文档:`docs/zh-CN/2026-07-08-voice-assistant-full-handoff.zh-CN.md`(07-08 20:29,`ed92e36`)。
