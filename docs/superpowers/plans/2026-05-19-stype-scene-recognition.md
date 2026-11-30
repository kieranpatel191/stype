# Stype 场景识别工程执行计划

## 架构边界

- `UserPreferences.sceneRecognition` 保存全局开关和规则；`activeStylePackId` 继续表示用户手动选择的当前风格包。
- `scene_recognition.rs` 是纯本地路由器，只接收偏好、当前 App、ASR 文本、可用风格包列表，返回审计快照。
- 听写链路只在 ASR 转写完成、调用 LLM 前做一次毫秒级路由；Off 模式直接短路。
- Suggest 模式只写审计结果；Auto 模式在高置信命中时选择本次 session 的有效风格包。
- Result Card / History 展示审计，不参与决策。

## 实施步骤

1. 规格与计划落盘
   - 新增 goal 和 plan 文档。
   - 验证：文档包含 Done When、Non-Goals、Acceptance。

2. 后端类型与路由器
   - 新增 `SceneRecognitionMode`、`SceneRecognitionRuleMode`、`SceneRecognitionRule`、`SceneRecognitionPrefs`、`SceneRecognitionRouteSnapshot`。
   - 新增 `src-tauri/src/scene_recognition.rs`，实现本地确定性打分。
   - 验证：单元测试覆盖 Off/Suggest/Auto/低置信/禁用包/不改 active style。

3. 听写链路接入
   - 在 `end_session` 里，个人词条修正后、LLM polish 前做路由。
   - Auto 命中时只替换本次 `pack` 变量，不写 prefs。
   - Session 与 Result Card 保存 `sceneRecognitionRoute` 与 `usedSceneRecognition`。
   - 验证：Rust 测试 + 类型编译。

4. 托盘与热键
   - 托盘增加“场景识别 > 关闭 / 建议 / 自动”，位置在“选择麦克风”和“退出 Stype”之间。
   - 新增 `sceneRecognitionHotkey`，循环 Off → Suggest → Auto → Off。
   - 所有快捷键冲突检测纳入场景识别热键。
   - 验证：构建通过，命令与菜单事件均可编译。

5. 前端配置与审计展示
   - TS 类型、mock settings、IPC 函数补齐。
   - Style 页面为当前风格包提供轻量规则配置入口。
   - Result Card 展示“场景识别”来源 chip 与命中原因。
   - 验证：`npm run build` 与 i18n visible copy 检查通过。

6. 认证门禁
   - 新增 eval fixture 与检查脚本，固化默认规则和行为边界。
   - 验证：`npm run check:scene-recognition-router` 通过。

## 风险控制

- 速度风险：路由器只做字符串归一化、包含匹配和整数打分；默认 Off 零额外路径。
- 误触发风险：触发词必需命中，App 只加分不单独触发；排除词一票否决。
- 兼容风险：规则独立存储，不修改风格包 schema 的核心语义；已删除/禁用包自动跳过。
- 用户控制风险：默认关闭；用户可随时在托盘菜单切换，后续可在设置里绑定热键。
