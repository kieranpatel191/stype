# Stype 最新版登记与局域网同步报告

**日期:** 2026-07-04  
**版本:** `1.3.2-1`  
**架构:** macOS Apple Silicon / `aarch64`

## 结论

当前 Stype 最新版已登记为 `1.3.2-1` macOS Apple Silicon 正式公证版，取用入口为：

`~/Desktop/app/stype最新版`

本机、`test-mac-e`、`test-mac-b` 已同步到同一 App hash 和同一套 provider 模型配置。当前验证覆盖签名、公证、hash、远端安装和 provider 网络连通；未覆盖真人语音输入内容正确性。

## Latest Source

| 项 | 值 |
|---|---|
| 源目录 | `~/Desktop/发布app/stype` |
| latest 目录 | `~/Desktop/app/stype最新版` |
| 推荐安装文件 | `Stype-1.3.2-1-aarch64-20260626-DeveloperID-Notarized.dmg` |
| 远端同步文件 | `Stype-1.3.2-1-aarch64-20260626-DeveloperID-Notarized.app.zip` |
| 签名身份 | `Developer ID Application: feng yang (42M7GZT4B7)` |
| Bundle ID | `com.openless.app` |

## SHA256

| 文件 | SHA256 |
|---|---|
| `Stype-1.3.2-1-aarch64-20260626-DeveloperID-Notarized.app.zip` | `6e4e1d2196a10c21de947f44cda5472c1c5fb9c79e39976cf767f0beca175dd1` |
| `Stype-1.3.2-1-aarch64-20260626-DeveloperID-Notarized.dmg` | `e1c6fd11672d941abbbe6de3632e8b07fca9032e4f9b6f67f895a94cd498df14` |
| `Stype.app/Contents/MacOS/Stype` | `cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73` |

## Provider Model

| 类型 | 目标 |
|---|---|
| ASR | `Seed-ASR2.0` |
| LLM | `Doubao-Seed-2.0-mini` |
| Ark 实际可调用模型 ID | `doubao-seed-2-0-mini-260428` |

凭据只保存在各机器本机 Keychain 或由 Stype 从 legacy 文件迁移进 Keychain；本文档不记录 API Key、Access Token 或 Secret Key。

## LAN Sync

| 机器 | Stype 版本 | App hash | provider smoke |
|---|---|---|---|
| 本机 | `1.3.2-1` | `cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73` | LLM 200；ASR 101 |
| `test-mac-e` | `1.3.2-1` | `cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73` | LLM 200；ASR 101 |
| `test-mac-b` / SSH alias `mingmini` | `1.3.2-1` | `cea3539f0db940cdd05aa9097d8d62b7f6490e023fe134f0e572c422bb871a73` | LLM 200；ASR 101 |

## 验证过的内容

- latest 目录已复制到 `~/Desktop/app/stype最新版`。
- latest 目录内 app.zip、DMG、App 二进制 SHA256 与源目录一致。
- `Stype.app` 通过 `codesign --verify --deep --strict --verbose=2`。
- `Stype.app` 通过 `xcrun stapler validate`。
- latest 包文档确认 App ZIP 和 DMG 的 notary 状态均为 `Accepted`。
- 本机、`test-mac-e`、`test-mac-b` provider 网络 smoke 均通过。

## 未完成边界

- 未在三台机器上逐台做真人语音输入 smoke。
- 未登记 Intel x86_64 或 Universal 产物。
- 未把当前大工作树整理成提交；本报告只记录 latest 和配置同步状态。
