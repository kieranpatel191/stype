# test-mac-f 的 Stype 升级记录

日期：2026-10-28

## 目标与版本

- 系统：macOS `26.6.2`，Apple Silicon / `arm64`。
- 从 `1.3.2-1` 升级到当前正式发布版 `1.3.22`。
- 安装位置：`/Applications/Stype.app`。
- `target-mac.example` 在路由器中存在重名，不使用该名称作为唯一入口；原始 `mac.an` 无法解析。

## 验证

- 安装 ZIP SHA-256：`e208cd49b36f1b712770d4c130c75f4b8ab668841eac6f32e35ef92f1f2dc653`。
- 安装后的可执行文件 SHA-256：`d58eed205f0f34a6d9472bd031e9ade5bd5e96b605199c9d7a575d79ffeb954d`。
- `codesign --verify --deep --strict` 通过；Gatekeeper 返回 `accepted / Notarized Developer ID`。
- bundle ID 保持 `com.openless.app`，Team ID 保持 `42M7GZT4B7`。
- 远端日志 `2026-10-28T09:44:04Z` 显示新版启动、原凭据缓存加载、辅助功能权限 Granted、听写/问答/助手快捷键监听安装成功。
- 新版提供 morewater ASR 选项及自定义中转地址；本次未改动目标机器的 ASR/LLM 供应商、Keychain 密钥或用户偏好。
- SSH 验收覆盖安装、签名、启动与凭据加载，不代替目标设备的真人语音输入及第三方模型连通测试。

## 文件与回退

- 备份包含旧版应用和升级前 `OpenLess` 用户数据；没有导出 Keychain 密钥。
- 连接密码没有保存到节点配置、脚本或本记录；没有新增远端 SSH 公钥授权。本次临时复用会话在收尾关闭。
