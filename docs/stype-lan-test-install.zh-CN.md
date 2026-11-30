# Stype 局域网测试版安装方案

目标：在同一局域网内，把当前本机已验证的 Stype 测试版快速安装到另一台 Mac 上，尽量复用现有打包、签名和权限重绑流程。

## 结论

推荐路径是“本机生成局域网测试包 -> 本机开临时 HTTP 服务 -> 测试电脑下载安装脚本”。它比直接拷贝 `.app` 更稳，因为安装脚本会做三件关键事：

1. 清理 quarantine 扩展属性。
2. 覆盖安装到 `/Applications/Stype.app`。
3. 重置麦克风和辅助功能 TCC，让测试电脑重新绑定当前包，避免“已勾选但仍 Denied”。

安装完成后，Stype 是测试电脑本机的独立 App；构建电脑可以关机，局域网服务也可以关闭。后续运行只依赖测试电脑自己的 macOS 权限、Keychain 配置和你选择的 ASR/LLM Provider。

当前 LAN 包还会附带一个独立的 `test-profile/` 资料包，用来同步构建电脑上的 Stype 测试状态：

- 默认包含 `preferences.json`、`style-packs.json`、`history.json`、`vocab-presets.json` 等非 Keychain 文件。
- 默认不包含 Provider Key，避免把密钥明文塞进安装包。
- 如需小范围内测开箱可用，可以用口令生成加密 Keychain 种子。

## 在构建电脑上

进入 Stype 前端目录：

```bash
cd "~/Documents/New project/openless/openless-all/app"
```

如果刚改过代码，先重新构建 release binary：

```bash
npm run build
cargo build --manifest-path src-tauri/Cargo.toml --release
```

生成局域网测试包：

```bash
npm run package:macos-lan
```

生成位置：

```text
openless-all/app/src-tauri/target/release/lan/latest
```

同时会生成一个完整安装文件夹压缩包：

```text
openless-all/app/src-tauri/target/release/lan/Stype-<version>-<arch>-lan-test.zip
```

这个 zip 可以通过 AirDrop、U 盘、SMB 共享或聊天工具发给测试电脑。解压后运行里面的 `install-stype.command` 即可，不需要再连接构建电脑。

启动局域网临时下载服务：

```bash
npm run share:macos-lan
```

然后在测试电脑上访问：

```text
http://构建电脑IP:8765/
```

### 可选：生成带加密 Keychain 种子的 LAN 包

只建议用于你能控制参与者的小范围内测。Key 不会写进 App 二进制，而是放在 `test-profile/keychain-entries.tsv.enc`，需要口令才能导入：

```bash
STYPE_LAN_INCLUDE_SECRETS=1 \
STYPE_LAN_SEED_PASSPHRASE='只通过私下渠道告诉测试者的强口令' \
npm run package:macos-lan
```

注意：口令不要写进文档、群聊或仓库。公开分发时不要带这个文件，让每台电脑在设置页自行配置 Provider。

## 在测试电脑上

方式 A：下载完整安装文件夹 zip。

1. 下载并解压 `Stype-<version>-<arch>-lan-test.zip`。
2. 进入解压后的文件夹。
3. 双击 `install-stype.command`。

方式 B：只下载必要文件。

下载同一文件夹里的两个文件：

- `Stype-<version>-<arch>-lan-test.app.zip`
- `install-stype.command`

双击 `install-stype.command`。如果系统不允许双击运行，就打开终端：

```bash
cd 下载文件所在文件夹
sh install-stype.command
```

安装完成后：

1. 打开“系统设置 -> 隐私与安全性 -> 辅助功能”。
2. 给 `Stype` 打开开关。
3. 如果列表里没有 `Stype`，把 Finder 中显示的 `/Applications/Stype.app` 拖进去。
4. 完全退出 Stype，再重新打开一次。

### 同步测试资料

如果你希望测试电脑拿到构建电脑当前的专家包、设置和历史记录，在安装 App 后继续：

1. 打开下载目录里的 `test-profile/`。
2. 双击 `install-stype-test-profile.command`。
3. 如果这个资料包带了加密 Keychain 种子，按提示输入口令。
4. 脚本会先备份测试电脑原来的 `~/Library/Application Support/OpenLess` 关键文件，再覆盖同步。

同步完成后打开 Stype Doctor，确认：

- 历史记录可读取。
- 专家包/场景识别设置与构建电脑一致。
- LLM/ASR Provider 显示已配置；如果不带 Keychain 种子，这一步需要手动填 Key。

测试电脑后续使用 Stype 不需要连接构建电脑。需要注意的是，Provider API Key 不会被打进安装包；测试电脑需要在 Stype 设置里自己配置 ASR/LLM Key，或者先用 Raw/本地可用模式做基础链路测试。

### Provider 配置注意

每台测试电脑的 Keychain 都是独立的，不会自动继承构建电脑已经保存过的 ASR/LLM Key。第一次配置或导入后建议按这个顺序检查：

1. ASR 语音（火山引擎）：
   - 新版控制台：填写语音 API Key + Resource ID。
   - 旧版控制台：填写 APP ID + Access Token + Resource ID。
   - `ark-...` 开头的是 Ark/LLM Key，不能填到 ASR 里。
2. Resource ID 优先从 Stype 设置里的预设下拉选择，常用默认值是 `volc.bigasr.sauc.duration`。
3. LLM 润色（Ark）再填写 Ark API Key、Endpoint 和模型，例如 `doubao-1-5-lite-32k-250115`。
4. 配完后分别点连接检查。ASR 如果返回 401，优先核对 APP ID、Access Token、Resource ID 是否属于同一个语音资源。

## 签名策略

当前本机测试包默认是 ad-hoc 签名：

```text
Signature=adhoc
TeamIdentifier=not set
```

这适合局域网小范围测试，但不适合公开分发。它的边界是：

- 每台电脑都要单独授予麦克风和辅助功能权限。
- 每次替换安装包后，辅助功能授权可能需要重新绑定。
- 浏览器下载后可能触发 Gatekeeper/quarantine，安装脚本会做清理。
- 当前从 Apple Silicon 电脑生成的是 `aarch64` 包，只适合 Apple Silicon Mac。Intel Mac 需要在 Intel Mac 或对应交叉编译环境生成 `x86_64` 包。

如果已经有 Apple Developer ID Application 证书，可以复用同一个签名身份重新签当前测试包：

```bash
APPLE_SIGNING_IDENTITY="Developer ID Application: 你的团队名 (TEAMID)" npm run package:macos-lan
```

注意：不能把旧包上的签名“复制”到新二进制上。二进制或资源变化后，必须用同一个证书重新签名。

正式对外分发还需要 Developer ID notarization。局域网测试可以先不做公证，但如果要让非技术用户直接下载打开，应该走正式签名和公证流程。

## 验收

构建电脑上检查测试包：

```bash
codesign --verify --deep --strict --verbose=2 src-tauri/target/release/local-bundle/macos/Stype.app
shasum -a 256 src-tauri/target/release/lan/latest/*.zip
```

测试电脑上检查安装结果：

```bash
codesign --verify --deep --strict --verbose=2 /Applications/Stype.app
```

应用内验收：

1. Stype Doctor 显示麦克风和辅助功能可用。
2. 在 TextEdit 或备忘录里按右 `Option`，能开始和结束一次语音输入。
3. 如果提示辅助功能异常，先完全退出 Stype，再重新打开；仍异常时删除辅助功能列表里的 Stype，重新拖入 `/Applications/Stype.app`。
