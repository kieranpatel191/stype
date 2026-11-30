# Stype UI 重设计落地工程方案(Soft Current)

日期:2026-07-05(2026-07-06 更新实施状态)
状态:**Phase 0-4 已全部实施完成**,视觉定稿 L(Soft Current)。
视觉真相源:`openless-all/design/stype-pro-ui/variant-l-soft-current.html`(及迭代过程 A-K 各版)

## 实施完成记录(2026-07-06)

| 阶段 | 提交 | 验证 |
|---|---|---|
| Phase 0 token 地基+主题切换 | `64fe367` | build+i18n 门禁 |
| Phase 1+2 设置面板+主窗口 | `8ba4f6c` | 双主题 vite+playwright 截图 |
| Phase 3 其余七页 | `fac0793` | build+截图抽查 |
| Phase 4 托盘自绘面板 | `82827ee` | cargo test --lib 405 passed+面板截图 |
| 字体本地打包(18 woff2/870KB) | 见后续提交 | build |

与原计划的偏差:
1. 主题偏好走 localStorage(`lib/theme.ts`,与 fontScale 同惯例),没有进 Rust UserPreferences——遵循个性化分区既有模式,跨窗口同源共享。
2. Phase 4 用标准窗口 API(focus:false + 只 show 不 set_focus + 失焦隐藏),**没有引入 tauri-nspanel git 依赖**。已知边界:面板弹出瞬间不抢焦点,但点击面板内控件时 macOS 会激活本 App(与点击主窗口同语义,仍优于旧的左键直开主窗口)。彻底 nonactivating 方案已调研:`ahkohd/tauri-nspanel` branch v2.1 兼容 tauri 2.11,Cap/Screenpipe 生产在用,留作升级项。
3. 托盘左键行为偏好字段为 `tray_left_click_opens_panel`(默认 true),开关在设置·高级;右键始终原生菜单。
4. 经典主题的 Inter 仍走 Google Fonts 在线通道(存量行为不动);Soft Current 三款字体已本地打包。

待办(真人验收,不能由工程测试替代):
- 真人 smoke:托盘面板开着时在 TextEdit 听写,确认插入不被破坏;主题切换;各页视觉过目。
- phase23 gate 旧 hash 刷新(此前遗留)。

## 0. 已对齐的产品决策

| 决策 | 结论 |
|---|---|
| 视觉方向 | Soft Current:I 版无线软纸底盘 × K 版琥珀灵魂(声纹贯穿/键帽/slogan) |
| 旧版保留 | 皮肤层做双主题(经典 Classic / 新版 Soft Current),用户可在「个性化」切换 |
| 界面结构 | 只保留一套新结构,两主题共用;不维护双组件树 |
| 托盘 | 自绘面板(新)与原生菜单(旧)共存,偏好设置二选一;原生菜单永远保留为兜底 |
| 改造范围 | 设置面板 + 托盘自绘面板 + 主窗口全部 8 页;胶囊/浮窗本轮不动(后续可选) |
| Slogan | 「语言即世界」/ "Language is the world.",大字英文+中文小字,进入主窗口问候区与托盘签名 |
| Logo | 沿用现有 icons(墨色笔画+青色声纹),不重绘 |

## 1. 设计 token 契约(从 L 稿抽取)

新 token 全部落在 `src/styles/tokens.css`,双主题以 `:root[data-theme="classic"]` / `:root[data-theme="soft-current"]` 区分,默认 soft-current,经典值取自现版。

Soft Current 核心值:

| 类别 | Token(示意) | 值 |
|---|---|---|
| 纸阶 | `--ol-canvas / --ol-surface / --ol-panel` | `#F4F1E9 / #FAF8F1 / #FFFFFC` |
| 墨阶 | `--ol-ink` 及 ink-2..5 | `#2A2721` 起按透明度分级 |
| 琥珀-图形/交互 | `--ol-accent` | `#D97428` |
| 琥珀-文字 | `--ol-accent-text` | `#B45A10`(浅底 AA) |
| 状态 | ok/warn/err | 沿用语义,值按纸底重调 |
| 圆角 | `--ol-radius-panel / --ol-radius-ctl` | `14px / 8px` |
| 边框 | — | 无线原则:组件不用 border,层次靠纸阶+柔影 |
| 柔影 | `--ol-shadow-soft` | 大半径、`rgba(42,39,33,0.03–0.06)` |
| 字体 | display / ui / mono | Newsreader italic(仅签名时刻)/ Archivo + PingFang SC / JetBrains Mono |

规则(评审时按此卡):
1. 凡可交互=琥珀响应,凡静态=墨;琥珀覆盖率整屏 4-6%。
2. serif italic 只出现在签名时刻(问候语/slogan),不进普通 UI。
3. mono 只用于快捷键与数字。
4. RightOption 是全应用唯一琥珀实心键帽;其余键帽为纸浮雕(无描边)。
5. 声纹波形是唯一贯穿性图形母题,统一由 `Waveform` 组件生成,禁止各页自画。
6. ≥40px 大字必须英文,中文做小字理解层。

字体打包:Archivo / Newsreader / JetBrains Mono 均为 OFL 许可,**改为本地打包**(woff2 放 `src/assets/fonts/`),替换现在 tokens.css 里的 Google Fonts `@import`(桌面 App 不应依赖在线字体;顺带可收紧 CSP)。

## 2. 分阶段实施

原则:每阶段独立可验证、可回滚;一阶段一组提交;每阶段完成后覆盖安装前先备份 App(惯例延续)。

### Phase 0 · 地基:双主题 token 体系与样式收敛(前置,必须最先做)

- 重写 `tokens.css` 为语义化双主题结构;经典主题值 = 现版值,保证切回经典时视觉与今天基本一致。
- **内联样式收敛**:全仓审计 `src/**/*.tsx` 中硬编码的颜色/圆角/阴影/字体(`grep -nE '#[0-9a-fA-F]{3,8}|rgba?\(' src` 建清单),改为引用 `var(--ol-*)`。这是最大的机械工作量,也是主题切换生效的前提。
- 偏好接线:`types.rs` `UserPreferences` 增加 `appearance_theme`(默认 `soft-current`,可选 `classic`)→ `commands.rs` get/set IPC → `src/lib/ipc.ts` 包装 → 前端启动时挂 `data-theme`。
- 「个性化」分区加外观选择器(两张缩略卡片:经典/新版),i18n 五语言补 key。

验收:`npm run build`;切换主题即时生效;经典主题下与现版截图对比无明显回归;`check:i18n-visible-copy` 通过。

### Phase 1 · 设置面板(用户痛点最强,先见效)

- `SettingsModal.tsx` + `Settings.tsx` + `settings/*.tsx` 按 L 稿重排:左导航软纸选中态(无描边纸色块)、无线分区、行式设置项(名称+说明+控件,去卡片嵌套)。
- 新公共组件:`KbdCap`(纸浮雕键帽,含琥珀特权款与录制态)、`SettingRow`、`SectionTitle`。ShortcutRecorder 换用 KbdCap 渲染。
- 快捷键分区按 L 稿版式(主听写行琥珀键帽置右,其余 kbd 组合)。

验收:build + i18n 检查;截图对照 L 稿 02 区;快捷键录制/冲突检查功能回归(`cargo test commands::tests` 相关用例)。

### Phase 2 · 主窗口框架 + 首页

- `FloatingShell.tsx`:侧栏(logo+产品名+8 项导航,软纸选中态),整体三层纸背景,去玻璃拟态。
- 新组件 `Waveform`(SVG 声纹,统一 pitch/圆头/hot-dim 规则,琥珀 hot / 墨 30% dim)。
- `Overview.tsx` 按 L 稿:问候语(serif italic)+「语言即世界」行、状态行(ASR/LLM/辅助功能)、今日统计大数字、最近听写列表(声纹前缀+插入状态徽章)、底部快捷键速查条(KbdCap 复用)。

验收:build;真机截图对照 L 稿 03 区;听写一次确认 Overview 数据流正常。

### Phase 3 · 其余页面统一

History / Snippets / Vocab / Style / StyleMemory / Translation / SelectionAsk 逐页套用组件体系(SettingRow/KbdCap/Waveform/纸阶层次),一页一提交。History 与 Snippets 优先(使用频率高)。

验收:每页 build+截图;全部完成后跑一轮既有 lib 测试与 `check:scene-recognition-router`(防误触后端契约)。

### Phase 4 · 托盘自绘面板(唯一涉及 Rust 窗口层的阶段,放最后)

- `tauri.conf.json` 新增 `tray-panel` 窗口:无边框、透明、不可缩放、`visible:false`、跳过任务栏;macOS 上配成 **nonactivating panel**(不抢键盘焦点,不激活 App——不能破坏"目标 App 焦点不丢"的插入链路红线)。
- 定位:托盘 icon click 事件取 icon rect,面板对齐图标下方;失焦(blur)即隐藏。
- 前端新入口页 `TrayPanel.tsx`,内容照 L 稿 01 区:状态行、输出风格单选、专家包列表、场景识别三态、麦克风、底部行(打开主窗口/设置/退出)+ serif 签名。全部复用现有 IPC(风格/专家包/场景识别/麦克风已有命令,托盘菜单同款逻辑)。
- 偏好 `tray_click_behavior`:`panel`(默认)/ `native-menu`;右键始终原生菜单(兜底与逃生口)。`lib.rs` 托盘事件按偏好分发,`build_tray_menu` 原样保留。

验收(必须真人 smoke):面板开着时在 TextEdit 听写,焦点不被抢、插入正常;面板各控件与原生菜单等价;`panel` ↔ `native-menu` 切换即时生效;`cargo test --lib` 全绿。

### 后续可选(本轮不做)

- 胶囊/浮窗按 Soft Current 统一(L 稿已含录音胶囊样张可直接参考)。
- 暗色第三主题(token 架构已就绪,加一套值即可)。

## 3. 工程红线(全程有效)

- 不改 bundle id `com.openless.app`;不动 Keychain 服务名。
- 听写路径严禁 `NSApp.activate`;托盘面板必须 nonactivating。
- 不引入 `RightOption+数字` 默认快捷键。
- i18n:zh-CN 为源,en/ja/ko/zh-TW 同步,过 `check:i18n-visible-copy`。
- 每次覆盖 `/Applications/Stype.app` 前备份到 `stype-app-backups/`。
- API Key 不进文档/日志;声纹组件不得记录口述正文。

## 4. 风险与对策

| 风险 | 对策 |
|---|---|
| 内联样式收敛遗漏 → 经典主题切换后花屏 | Phase 0 出硬编码清单逐项勾;经典主题截图对比作为验收门 |
| 托盘 panel 抢焦点破坏插入 | nonactivating panel + 真人 smoke 作为 Phase 4 硬验收;出问题可切回 native-menu |
| 字体本地打包体积 | 只打包用到的字重(约 4-6 个 woff2,<1.5MB) |
| 重构期间与未推送提交冲突 | 先完成 git push(等 gh 登录)再动 Phase 0 |

## 5. 关联

- 视觉稿:`openless-all/design/stype-pro-ui/`(A-L 全过程,L 为定稿)
- 交接体系:`docs/zh-CN/2026-07-05-stype-cross-machine-handoff-index.md`
- 现状结构:`src/styles/tokens.css`、`src/components/FloatingShell.tsx`、`src/pages/Settings.tsx`、`src-tauri/src/lib.rs`(build_tray_menu)
