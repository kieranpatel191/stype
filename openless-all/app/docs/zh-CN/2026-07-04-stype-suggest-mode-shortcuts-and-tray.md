# Stype 建议模式快捷键与托盘专家包更新记录

日期：2026-07-04

## 目标

1. 专家包建议模式下，提示可切入推荐专家包，并提供快捷键直接采纳。
2. 托盘菜单“选择专家包”补齐 `原文`、`轻度润色`、`清晰结构`、`正式表达`，并清楚标记当前选择。
3. 增加“原文后悔药”系统快捷键，在任意专家包模式后可快速切回原文并重新输出。

## 已落地行为

- 新增 `采纳专家包建议` 快捷键：默认 `Cmd+Shift+Enter`。
- 新增 `原文后悔药` 快捷键：默认 `Cmd+Shift+0`。
- 建议模式弹出的场景识别提示会带上采纳快捷键，例如提示用户可用 `Cmd+Shift+Enter` 切入推荐专家包。
- 采纳建议时只读取最近一条“建议但未自动应用”的历史记录，避免误采纳很早之前的推荐。
- 采纳后会切换到推荐专家包，复用该条输入的原始转写文本，重新执行本地词库/纠错和专家包润色，再输出到当前窗口。
- 原文后悔药会切到 `builtin.raw`，复用最近一条有原始转写的历史记录，重新应用本地词库/纠错后输出。
- 托盘“选择专家包”现在先显示内置模式，再显示专家包；当前选中的模式使用 check mark 标记。

## 快捷键取舍

用户示例是 `右 Alt+0`。当前机器的录音快捷键是 `RightOption`，如果直接把 `RightOption+0` 做成全局后悔药，会和“按住右 Option 开始录音”的链路抢键。为了不影响主录音速度和稳定性，本次采用更稳的默认值：

- 采纳建议：`Cmd+Shift+Enter`
- 原文后悔药：`Cmd+Shift+0`

后续如果要坚持 `RightOption+0`，建议先把录音触发改为组合键，或增加延迟判定，否则会出现录音和后悔药互相触发的风险。

## 明确边界

- 当前输出复用现有插入链路：如果目标 App 里已经选中上一段输出，会替换选区；如果没有选区，则在当前光标处插入。
- 本次没有做“无选区自动删除上一段输出”，因为跨任意 App 自动删文本风险较高，容易误删用户正在编辑的内容。要做这个能力，需要单独实现可回滚的插入范围追踪。

## 验证

- `cargo fmt`：通过。
- `npm run check:i18n-visible-copy`：通过。
- `cargo test scene_recognition --lib`：24 个测试通过。
- `cargo test commands::tests:: --lib`：54 个测试通过。
- `npm run build`：通过。
- `cargo test --lib`：399 个测试通过。
- `cargo build --release`：通过，只有既有 warning。
- `npm run package:macos-local`：通过。
- `npm run check:installed-bundle -- --require-match`：通过。

安装校验：

- 本地包：`~/Documents/New project/openless/openless-all/app/src-tauri/target/release/local-bundle/macos/Stype.app`
- 已安装包：`/Applications/Stype.app`
- 二进制 SHA256：`0d282fe05e4a6fc02b3bd8e0cb16fe776fece6fcd262457b8e3c30c00a1e9078`
- 运行进程：`/Applications/Stype.app/Contents/MacOS/Stype`

回滚备份：

- `~/Desktop/APP/stype-before-suggestion-shortcuts-20260704-210612/Stype.app`
