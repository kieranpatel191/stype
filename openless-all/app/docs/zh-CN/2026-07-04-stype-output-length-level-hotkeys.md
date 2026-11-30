# Stype 输出长短数字档位快捷键更新记录

日期：2026-07-04

## 目标

把原来的“输出更短 / 输出更长”相对调节，替换成 `1-7` 档直接指定。用户按一个快捷键就能明确指定下一次专家包输出长短，不需要记自己连续按了几次加减。

## 已落地行为

- 新增 `输出长短 1/7` 到 `输出长短 7/7` 七个全局快捷键。
- 默认快捷键为 `Cmd+Shift+1` 到 `Cmd+Shift+7`。
- 设置页只显示 1-7 档数字快捷键，不再显示“输出更短 / 输出更长”。
- 应用启动时只注册 1-7 档监听，不再注册旧的“更短 / 更长”监听。
- Tauri command surface 只保留 `set_output_length_level_hotkey`，不再暴露旧的 `set_output_length_shorter_hotkey` / `set_output_length_longer_hotkey`。
- 旧 `outputLengthShorterHotkey` / `outputLengthLongerHotkey` 字段仍保留在偏好模型中，只用于老配置兼容读取，不作为运行入口。

## 运行逻辑

- 数字档位只影响下一次专家包输出，用完自动清空。
- 如果当前专家包默认是 4 档，按 `Cmd+Shift+6` 后，下一次生成会临时按 6 档执行。
- 如果当前是非专家包模式，数字档位不会强行改写普通润色 / 原文模式的行为。
- 该能力发生在 LLM 润色 prompt 层，不影响 ASR、自动专家包识别、专家包路由、本地错别字词库或个人词库纠错。

## 验证

- `cargo fmt`：通过。
- `npm run check:i18n-visible-copy`：通过。
- `npm run build`：通过。
- `cargo test commands::tests::output_length --lib`：通过。
- `cargo test --lib`：400 个测试通过。
- `cargo build --release`：通过。
- `npm run package:macos-local`：通过。
- `npm run check:installed-bundle -- --require-match`：通过。

安装校验：

- 本地包：`~/Documents/New project/openless/openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`
- 已安装包：`/Applications/Stype.app`
- 二进制 SHA256：`f83918a8080ebca6a839d20533cf3df1103043e9efd1938a74ad3be1c29c4102`
- 运行进程：`/Applications/Stype.app/Contents/MacOS/Stype`

回滚备份：

- `~/Desktop/APP/stype-before-output-length-level-hotkeys-20260704-212315/Stype.app`
