//! 极简 CLI 参数解析 — 用于支持桌面环境快捷键调起 OpenLess 触发听写 / QA。
//!
//! 这条路径的来历：Linux Wayland 协议层面禁止"应用监听全局键盘"（除了焦点窗口），
//! 因此 rdev 在 Wayland 上必然失效（issue #420）。本仓库不为 Wayland 引入门户
//! GlobalShortcuts（GNOME 尚未原生落地，引入会增加合成器分裂的维护负担——见
//! `docs/issue-420-wayland-hotkey-research.md` 3.1 节），改走桌面环境快捷键 →
//! `openless --toggle-dictation` → tauri-plugin-single-instance 转发的 CLI 路径。
//! macOS / Windows 上仍走原生 hotkey 监听器，CLI 是补充而非替代。
//!
//! 解析约束：
//! - **不依赖 clap**。CLI surface 极小（4 个 flag、无子命令），引入 clap 既增加二进制体积
//!   也带来「未知参数即 panic exit」的风险——GUI app 必须吃下未知参数照常起来，否则
//!   .desktop launcher 或发行版包装传 dragged-in 文件路径就直接崩。
//! - **未知参数静默忽略**。第一个能识别的 flag 即返回；其他参数（路径 / 自动注入的
//!   launcher 标志）不报错。
//! - **同一份解析复用**首次启动 + single-instance 回调两个入口，行为完全一致。

/// 桌面环境快捷键能给 OpenLess 触发的动作集合。
///
/// 与 modifier-only / combo 热键对齐 — 只覆盖「单次触发」语义，不含 push-to-talk
/// （桌面 OS 级快捷键大多只在 key-press 触发，不传 key-release，无法支持「按住说话」）。
// AssistantAsk 带 String 载荷，故整体不能 Copy(Clone 足够：intent 只按值用一次)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliIntent {
    /// 等价于按一次主听写热键：Idle → 开始；Listening → 结束。
    ToggleDictation,
    /// 等价于按一次 ✦ AI 指令热键：Idle → 启动 AI 指令模式；录音中 → 升级为 AI 指令或结束并生成。
    ToggleAiCommand,
    /// 等价于按一次 QA 热键：toggle QA 浮窗显隐。
    ToggleQa,
    /// 等价于按一次助手热键：toggle 语音助手浮窗显隐。
    /// 供无 Carbon 热键的环境(如 agent 脚本/自动化测试)召唤助手。
    ToggleAssistant,
    /// 唤起助手浮窗并直接以文字提问(问题文本来自 --assistant-ask 的下一个参数)。
    /// 让外部 agent / 脚本能 headless 地问助手,回答走正常引擎并落盘会话。
    AssistantAsk(String),
    /// 等价于按 Esc：取消当前听写 session。
    CancelDictation,
    /// 从磁盘重读 preferences.json 并应用（含热键刷新 + 前端广播）。
    /// 供外部工具/agent 直接编辑设置文件后热生效，见 docs/zh-CN/agent-cli-interface。
    ReloadPrefs,
    /// Stype Voice MCP 免手语音问答专用隔离采样（绝不写入目标光标/剪贴板，停顿 1.15s 自动收尾）。
    McpVoiceReply {
        output_path: String,
        timeout_secs: u32,
    },
}

/// 扫描 argv 找第一个能识别的 intent。未知参数静默忽略，绝不 panic。
///
/// `args` 通常是 `std::env::args().collect::<Vec<_>>()` 或 single-instance 回调里
/// 传入的 `Vec<String>`；两条路径走同一份解析。
pub fn parse_cli_intent<S: AsRef<str>>(args: &[S]) -> Option<CliIntent> {
    // 跳过 argv[0]（自身路径），逐项匹配。命中第一个就返回 —
    // 多个 flag 时取首个，避免出现"toggle + cancel"这种自相矛盾组合。
    // 用索引遍历(而非 for skip(1))，因为 --assistant-ask 需要读下一个参数作问题文本。
    let mut i = 1;
    while i < args.len() {
        match args[i].as_ref() {
            "--toggle-dictation" => return Some(CliIntent::ToggleDictation),
            "--toggle-ai-command" | "--ai-command" => return Some(CliIntent::ToggleAiCommand),
            "--toggle-qa" => return Some(CliIntent::ToggleQa),
            "--toggle-assistant" => return Some(CliIntent::ToggleAssistant),
            "--assistant-ask" => {
                // 下一个参数是问题文本；缺失或空白则忽略(不 panic，符合"未知参数照常起来")。
                if let Some(raw) = args.get(i + 1) {
                    let question = raw.as_ref().trim();
                    if !question.is_empty() {
                        return Some(CliIntent::AssistantAsk(question.to_string()));
                    }
                }
                return None;
            }
            "--cancel-dictation" | "--cancel" => return Some(CliIntent::CancelDictation),
            "--reload-prefs" | "--reload-settings" => return Some(CliIntent::ReloadPrefs),
            "--mcp-voice-reply" => {
                if let Some(raw_path) = args.get(i + 1) {
                    let path = raw_path.as_ref().trim();
                    if !path.is_empty() {
                        let secs = args
                            .get(i + 2)
                            .and_then(|s| s.as_ref().trim().parse::<u32>().ok())
                            .unwrap_or(25)
                            .clamp(4, 60);
                        return Some(CliIntent::McpVoiceReply {
                            output_path: path.to_string(),
                            timeout_secs: secs,
                        });
                    }
                }
                return None;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_returns_none_for_empty_argv() {
        let args: Vec<&str> = vec![];
        assert_eq!(parse_cli_intent(&args), None);
    }

    #[test]
    fn parse_returns_none_when_only_argv0() {
        // GUI 双击启动 / Tauri 默认启动场景：只有 argv[0]，没有 intent。
        let args = vec!["openless"];
        assert_eq!(parse_cli_intent(&args), None);
    }

    #[test]
    fn parse_recognizes_toggle_dictation() {
        let args = vec!["openless", "--toggle-dictation"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleDictation));
    }

    #[test]
    fn parse_recognizes_toggle_ai_command() {
        let args = vec!["openless", "--toggle-ai-command"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleAiCommand));
        let alias = vec!["openless", "--ai-command"];
        assert_eq!(parse_cli_intent(&alias), Some(CliIntent::ToggleAiCommand));
    }

    #[test]
    fn parse_recognizes_toggle_qa() {
        let args = vec!["openless", "--toggle-qa"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleQa));
    }

    #[test]
    fn parse_recognizes_toggle_assistant() {
        let args = vec!["openless", "--toggle-assistant"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleAssistant));
    }

    #[test]
    fn parse_assistant_ask_captures_question_text() {
        let args = vec!["openless", "--assistant-ask", "北京今天天气"];
        assert_eq!(
            parse_cli_intent(&args),
            Some(CliIntent::AssistantAsk("北京今天天气".to_string()))
        );
    }

    #[test]
    fn parse_assistant_ask_without_text_is_ignored() {
        // 缺问题文本 → 不 panic、不误触发(返回 None)。
        let args = vec!["openless", "--assistant-ask"];
        assert_eq!(parse_cli_intent(&args), None);
        let blank = vec!["openless", "--assistant-ask", "   "];
        assert_eq!(parse_cli_intent(&blank), None);
    }

    #[test]
    fn parse_recognizes_cancel_dictation() {
        let args = vec!["openless", "--cancel-dictation"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::CancelDictation));
    }

    #[test]
    fn parse_accepts_cancel_alias() {
        // --cancel 也接受（research doc 5 节里写成 --cancel；为兼容两种写法都收）。
        let args = vec!["openless", "--cancel"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::CancelDictation));
    }

    #[test]
    fn parse_recognizes_reload_prefs_and_alias() {
        // agent 编辑 preferences.json 后热生效的入口;两种写法都收。
        let args = vec!["openless", "--reload-prefs"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ReloadPrefs));
        let args2 = vec!["openless", "--reload-settings"];
        assert_eq!(parse_cli_intent(&args2), Some(CliIntent::ReloadPrefs));
    }

    #[test]
    fn parse_ignores_unknown_args() {
        // GUI app 必须吃下未知参数照常起来。
        let args = vec!["openless", "--unknown-flag", "/some/path"];
        assert_eq!(parse_cli_intent(&args), None);
    }

    #[test]
    fn parse_returns_first_matching_intent() {
        // 多个 flag 时取首个，确定行为。
        let args = vec!["openless", "--toggle-dictation", "--toggle-qa"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleDictation));
    }

    #[test]
    fn parse_skips_argv0_even_if_it_looks_like_a_flag() {
        // argv[0] 是进程路径，永远跳过。即便构造出诡异的"argv[0]=--toggle-dictation"
        // 也不应被当作 intent —— skip(1) 已保证。
        let args = vec!["--toggle-dictation"];
        assert_eq!(parse_cli_intent(&args), None);
    }

    #[test]
    fn parse_finds_intent_among_unknown_args() {
        let args = vec!["openless", "/path/to/file", "--toggle-dictation", "extra"];
        assert_eq!(parse_cli_intent(&args), Some(CliIntent::ToggleDictation));
    }
}
