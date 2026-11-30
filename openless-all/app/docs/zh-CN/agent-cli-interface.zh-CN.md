# Stype 外部接口（CLI + 设置文件）— 给接手的 Agent

> 最后校准：2026-07-06（对齐 speech/read-aloud 大轮次后的架构）。
> 代码真相源：`src-tauri/src/cli.rs`（intent 解析）、`src-tauri/src/lib.rs::dispatch_cli_intent`
> （分发）、`src-tauri/src/commands.rs::reload_settings_from_disk`（设置热重载）。
> 本文描述的字段以 `src-tauri/src/types.rs::UserPreferences` 为准，文档滞后时以代码为准。

## 1. 一句话心智模型

Stype 的所有可调设置都在**一个 JSON 文件**里；agent 编辑它，然后用 **CLI 叫运行中的
应用热重载**——不用重启、不用碰 UI。动作类操作（开始听写、开浮窗）走 CLI flag。

## 2. CLI 动作（single-instance 转发，随起随退）

```bash
BIN="/Applications/Stype.app/Contents/MacOS/Stype"
"$BIN" --toggle-dictation   # 等价按一次主听写键:Idle→开始 / Listening→结束
"$BIN" --toggle-qa          # 等价按一次 QA 键:开/关划词问答浮窗
"$BIN" --cancel-dictation   # 等价 Esc:取消当前听写(别名 --cancel)
"$BIN" --reload-prefs       # ★ 从磁盘重读 preferences.json 并应用(别名 --reload-settings)
```

机制：应用已在运行时，`tauri-plugin-single-instance` 把 argv 转给主实例后新进程即退；
应用没在运行时，这些 flag 会把应用带起来再执行。未知 flag 静默忽略（不会崩）。

## 3. 编辑设置的标准工作流（agent 照抄）

```bash
PREFS="$HOME/Library/Application Support/OpenLess/preferences.json"

# ① 改字段(示例:朗读语速 1.4x)
python3 - <<'EOF'
import json, os
p = os.path.expanduser('~/Library/Application Support/OpenLess/preferences.json')
d = json.load(open(p))
d['ttsSpeed'] = 1.4
json.dump(d, open(p, 'w'), ensure_ascii=False, indent=2)
EOF

# ② 热重载(运行中的应用即时生效,含热键监听刷新+前端广播)
"/Applications/Stype.app/Contents/MacOS/Stype" --reload-prefs

# ③ 验证:日志出现 "[cli] preferences reloaded from disk and applied"
tail -5 ~/Library/Logs/OpenLess/openless.log
```

注意：
- **必须走 --reload-prefs**，不要改完文件就完事——运行中的应用持有内存态，
  下次它保存设置会把你的盘上改动覆盖掉。
- 热重载走与设置 UI 相同的校验链（快捷键碰撞检查等）；**校验失败时改动不落地**、
  内存态保持原样，日志有 `[cli] reload-prefs failed: …`。
- 应用没在运行时可直接改文件，下次启动生效（无需 reload）。

## 4. preferences.json 字段速查（camelCase，常用项）

### 快捷键类（结构见下）
| 字段 | 含义 | 默认 |
|---|---|---|
| `hotkey` | 主听写键 `{trigger, mode, keys}` | `rightOption` / `toggle` |
| `qaHotkey` | 划词问答 `{primary, modifiers}` | ⌘2 |
| `readAloudHotkey` | 语音朗读 | ⌘3 |
| `translationHotkey` | 翻译听写 | Shift（内建单击标记） |
| `rawModeHotkey` / `pasteLastResultHotkey` / `acceptSceneSuggestionHotkey` | 原文后悔药 / 重贴上次 / 采纳建议 | ⌘⇧0 / — / ⌘⇧↩ |
| `outputLengthLevelHotkeys` | 长度档位（7 个绑定的数组） | ⌘⇧1..7 |

组合键结构：`{"primary": "2", "modifiers": ["cmd"]}`；modifiers 取值
`cmd/ctrl/alt/shift`。主听写键结构不同：`{"trigger": "rightOption", "mode": "toggle"|"hold", "keys": null}`。

### 语音/朗读类（本轮新增）
| 字段 | 含义 | 取值 |
|---|---|---|
| `ttsProvider` | 朗读音色来源（只管朗读；发音恒走豆包→本地→say） | `local`（内置 MeloTTS，默认）/ `volcengine` |
| `ttsVoice` | 豆包 speaker 名 | 默认 `zh_female_cancan_mars_bigtts` |
| `ttsSpeed` | 朗读语速 | 0.5–2.0 |

### 行为/输出类
`defaultMode`（raw/light/structured/formal）、`activeStylePackId`、`outputLanguagePreference`、
`chineseScriptPreference`、`translationTargetLanguage`、`polishContextWindowMinutes`、
`qaSaveHistory`、`historyRetentionDays`、`showCapsule`、`muteDuringRecording`、
`streamingInsert`、`launchAtLogin`、`startMinimized`、`trayLeftClickOpensPanel`、
`microphoneDeviceName`、`sceneRecognition`、`updateChannel`。

完整清单与类型：`src-tauri/src/types.rs::UserPreferences`（serde camelCase）。

## 5. 其他数据文件（同目录 `~/Library/Application Support/OpenLess/`）

| 文件 | 内容 | 外部编辑 |
|---|---|---|
| `preferences.json` | 全部设置 | ✅ 走 §3 工作流 |
| `dictionary.json` | 识别词库+纠正规则 | ⚠️ 可改但无热重载,改后重启应用;别重命名文件 |
| `history.json` | 听写历史(200 条上限) | 只读为宜 |
| 凭证 | **不在文件里**,在 macOS Keychain(service `com.openless.app`) | ❌ 走应用设置 UI 配置 |

## 6. 已知边界

- `--reload-prefs` 不重载 `dictionary.json` / 专家包，只管 preferences。
- CLI 无输出通道（argv 被转发给 GUI 进程），结果一律看日志
  `~/Library/Logs/OpenLess/openless.log`（`[cli]` 前缀）。
- Windows/Linux 数据目录不同（`%APPDATA%\OpenLess` / `$XDG_DATA_HOME/OpenLess`），
  CLI intent 同样可用；本文示例按 macOS 写。
