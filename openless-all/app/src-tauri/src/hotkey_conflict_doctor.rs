//! Local Hotkey Conflict Radar & 1-Click Takeover Doctor (`hotkey_conflict_doctor.rs`).
//!
//! Pure leaf module depending ONLY on `crate::types`.
//! Inspects active OS shortcuts, running desktop AI / launcher apps (e.g. Claude Desktop's
//! global `Double-Tap Option` Quick Entry shortcut, macOS System Dictation, macOS `Fn` Globe
//! action), and Stype's own internal shortcuts so the user's 4-in-1 Omni-Key (`Single-Tap` /
//! `Hold` / `Double-Tap` / `+Shift`) never gets hijacked silently.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::types::{
    HotkeyConflictGesture, HotkeyConflictItem, HotkeyConflictReport, HotkeyConflictSeverity,
    HotkeyTrigger, ShortcutBinding, UserPreferences,
};

pub fn inspect_hotkey_conflicts(prefs: &UserPreferences) -> HotkeyConflictReport {
    let active_trigger = prefs.hotkey.trigger;
    let mut items = inspect_trigger_conflicts(active_trigger, prefs);

    // Recommend alternative modifier triggers that have ZERO unresolved conflicts on this host.
    let candidate_triggers = [
        HotkeyTrigger::RightCommand,
        HotkeyTrigger::RightControl,
        HotkeyTrigger::RightOption,
        HotkeyTrigger::Fn,
        HotkeyTrigger::LeftControl,
        HotkeyTrigger::LeftOption,
    ];
    let mut recommended_clean_triggers = Vec::new();
    for cand in candidate_triggers {
        if cand == active_trigger {
            continue;
        }
        let cand_conflicts = inspect_trigger_conflicts(cand, prefs);
        let has_unresolved = cand_conflicts
            .iter()
            .any(|c| c.severity != HotkeyConflictSeverity::Resolved);
        if !has_unresolved {
            recommended_clean_triggers.push(cand);
        }
    }

    // Sort unresolved high-severity conflicts first.
    items.sort_by_key(|item| match item.severity {
        HotkeyConflictSeverity::High => 0,
        HotkeyConflictSeverity::Medium => 1,
        HotkeyConflictSeverity::Resolved => 2,
    });

    let has_active_conflict = items
        .iter()
        .any(|item| item.severity != HotkeyConflictSeverity::Resolved);

    HotkeyConflictReport {
        active_trigger,
        active_mode: prefs.hotkey.mode,
        exclusive_takeover_enabled: prefs.exclusive_hotkey_takeover,
        has_active_conflict,
        conflicts: items,
        recommended_clean_triggers,
    }
}

fn inspect_trigger_conflicts(
    trigger: HotkeyTrigger,
    prefs: &UserPreferences,
) -> Vec<HotkeyConflictItem> {
    let mut out = Vec::new();

    #[cfg(target_os = "macos")]
    {
        inspect_macos_host_conflicts(trigger, prefs, &mut out);
    }

    inspect_internal_stype_conflicts(trigger, prefs, &mut out);
    out
}

#[cfg(target_os = "macos")]
fn inspect_macos_host_conflicts(
    trigger: HotkeyTrigger,
    prefs: &UserPreferences,
    out: &mut Vec<HotkeyConflictItem>,
) {
    // 1. Claude Desktop (`Claude.app`) default Quick Entry shortcut: Double-Tap Option (`⌥⌥`).
    if matches!(
        trigger,
        HotkeyTrigger::RightOption | HotkeyTrigger::LeftOption | HotkeyTrigger::RightAlt
    ) {
        let claude_installed = Path::new("/Applications/Claude.app").exists();
        let claude_running = is_macos_process_running("Claude");
        if claude_installed || claude_running {
            let claude_cfg_disabled = is_claude_quick_entry_disabled();
            let taken_over = prefs.exclusive_hotkey_takeover;
            let resolved = taken_over;
            out.push(HotkeyConflictItem {
                id: "claude_double_option".to_string(),
                app_name: if claude_running {
                    "Claude Desktop (运行中)".to_string()
                } else {
                    "Claude Desktop".to_string()
                },
                shortcut_label: "连按两下 Option (⌥⌥)".to_string(),
                gesture: HotkeyConflictGesture::DoubleTap,
                severity: if resolved {
                    HotkeyConflictSeverity::Resolved
                } else {
                    HotkeyConflictSeverity::High
                },
                detail: if resolved {
                    if claude_cfg_disabled {
                        "已由 Stype 独占接管双按 Option，且已关闭 Claude 快捷提问窗配置。".to_string()
                    } else {
                        "已开启 Stype 内核级双按事件拦截，双按 Option 不再唤醒 Claude 窗口。".to_string()
                    }
                } else {
                    "Claude Desktop 默认监听「连按两下 Option」唤起快捷对话窗，会截胡 Stype 四合一中的「双按进入 ✦ AI 指令 / 划词改写」。".to_string()
                },
                can_takeover: true,
                taken_over,
                settings_pane: None,
            });
        }
    }

    // 2. macOS System Dictation (`AppleSymbolicHotKeys` #164).
    if matches!(
        trigger,
        HotkeyTrigger::Fn | HotkeyTrigger::RightControl | HotkeyTrigger::LeftControl
    ) && is_macos_system_dictation_hotkey_enabled()
    {
        let taken_over = prefs.exclusive_hotkey_takeover;
        out.push(HotkeyConflictItem {
            id: "macos_system_dictation".to_string(),
            app_name: "macOS 系统听写".to_string(),
            shortcut_label: "连按两下系统听写键".to_string(),
            gesture: HotkeyConflictGesture::DoubleTap,
            severity: if taken_over {
                HotkeyConflictSeverity::Resolved
            } else {
                HotkeyConflictSeverity::High
            },
            detail: if taken_over {
                "已由 Stype 内核级事件拦截接管双按触发。".to_string()
            } else {
                "系统键盘设置中启用了 macOS 原生听写快捷键，双按时可能弹出系统麦克风气泡。".to_string()
            },
            can_takeover: true,
            taken_over,
            settings_pane: Some("keyboard".to_string()),
        });
    }

    // 3. macOS Globe / Fn key single-press action (`AppleFnUsageType` != 0).
    if trigger == HotkeyTrigger::Fn {
        if let Some(usage) = read_macos_fn_usage_type() {
            if usage != 0 {
                let action_desc = match usage {
                    1 => "切换输入法",
                    2 => "打开表情与符号面板",
                    3 => "启动系统听写",
                    _ => "触发系统地球键动作",
                };
                out.push(HotkeyConflictItem {
                    id: "macos_fn_globe".to_string(),
                    app_name: "macOS 地球键 (Fn)".to_string(),
                    shortcut_label: format!("单按 Fn → {action_desc}"),
                    gesture: HotkeyConflictGesture::SingleTap,
                    severity: HotkeyConflictSeverity::Medium,
                    detail: format!(
                        "macOS 当前将单按 Fn 设为「{action_desc}」，建议改用右 Command / 右 Option，或在系统键盘设置中将按下🌐键设为「不执行任何操作」。"
                    ),
                    can_takeover: false,
                    taken_over: false,
                    settings_pane: Some("keyboard".to_string()),
                });
            }
        }
    }
}

fn inspect_internal_stype_conflicts(
    trigger: HotkeyTrigger,
    prefs: &UserPreferences,
    out: &mut Vec<HotkeyConflictItem>,
) {
    let primary_name = trigger_primary_name(trigger);
    if primary_name.is_empty() {
        return;
    }

    let internal_bindings: &[(&str, &str, Option<&ShortcutBinding>)] = &[
        ("stype_qa", "Stype 划词问答热键", prefs.qa_hotkey.as_ref()),
        (
            "stype_ai_command",
            "Stype AI 指令热键",
            Some(&prefs.ai_command_hotkey),
        ),
        (
            "stype_assistant",
            "Stype 语音助手热键",
            prefs.assistant_hotkey.as_ref(),
        ),
        (
            "stype_translate",
            "Stype 翻译热键",
            Some(&prefs.translation_hotkey),
        ),
    ];

    for (id, label, maybe_binding) in internal_bindings {
        let Some(binding) = maybe_binding else {
            continue;
        };
        if binding.modifiers.is_empty()
            && binding.primary.trim().eq_ignore_ascii_case(primary_name)
        {
            out.push(HotkeyConflictItem {
                id: (*id).to_string(),
                app_name: (*label).to_string(),
                shortcut_label: binding.primary.clone(),
                gesture: HotkeyConflictGesture::SingleTap,
                severity: HotkeyConflictSeverity::High,
                detail: format!(
                    "{label}与四合一主热键使用了同一个单键（{}），会在按键时互相争抢。",
                    binding.primary
                ),
                can_takeover: false,
                taken_over: false,
                settings_pane: None,
            });
        }
    }
}

fn trigger_primary_name(trigger: HotkeyTrigger) -> &'static str {
    match trigger {
        HotkeyTrigger::RightOption | HotkeyTrigger::RightAlt => "RightOption",
        HotkeyTrigger::LeftOption => "LeftOption",
        HotkeyTrigger::RightControl => "RightControl",
        HotkeyTrigger::LeftControl => "LeftControl",
        HotkeyTrigger::RightCommand => "RightCommand",
        HotkeyTrigger::Fn => "Fn",
        HotkeyTrigger::MouseMiddle => "MouseMiddle",
        HotkeyTrigger::MouseBack => "Mouse4",
        HotkeyTrigger::MouseForward => "Mouse5",
        HotkeyTrigger::Custom => "",
    }
}

pub fn apply_conflict_takeover_on_host(conflict_id: &str) -> Result<String, String> {
    if conflict_id == "claude_double_option" {
        if let Some(cfg_path) = claude_desktop_config_path() {
            if cfg_path.exists() {
                set_claude_quick_entry_shortcut_at(&cfg_path, Some("off"))?;
                return Ok(
                    "已接管双按热键（内核级拦截已生效，且已将 Claude Desktop 快捷提问窗设为关闭）"
                        .to_string(),
                );
            }
        }
    }
    Ok("已开启 Stype 内核级双按独占拦截，双按将优先触发 Stype ✦ AI 指令".to_string())
}

pub fn restore_conflict_takeover_on_host(conflict_id: &str) -> Result<String, String> {
    if conflict_id == "claude_double_option" {
        if let Some(cfg_path) = claude_desktop_config_path() {
            if cfg_path.exists() {
                set_claude_quick_entry_shortcut_at(&cfg_path, None)?;
            }
        }
    }
    Ok("已解除独占接管，恢复外部应用原热键响应".to_string())
}

fn claude_desktop_config_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").ok()?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Claude")
                .join("claude_desktop_config.json"),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA").ok()?;
        Some(
            PathBuf::from(appdata)
                .join("Claude")
                .join("claude_desktop_config.json"),
        )
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        None
    }
}

fn set_claude_quick_entry_shortcut_at(
    cfg_path: &Path,
    shortcut_value: Option<&str>,
) -> Result<(), String> {
    let raw = fs::read_to_string(cfg_path).map_err(|e| format!("读取 Claude 配置失败: {e}"))?;
    let mut root: Value =
        serde_json::from_str(&raw).map_err(|e| format!("解析 Claude 配置 JSON 失败: {e}"))?;
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "Claude 配置根节点不是 JSON 对象".to_string())?;

    let backup_path = cfg_path.with_extension("json.stype-bak");
    if !backup_path.exists() {
        let _ = fs::write(&backup_path, &raw);
    }

    let prefs_entry = obj
        .entry("preferences".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if let Some(prefs_obj) = prefs_entry.as_object_mut() {
        match shortcut_value {
            Some(val) => {
                prefs_obj.insert(
                    "quickEntryShortcut".to_string(),
                    Value::String(val.to_string()),
                );
            }
            None => {
                prefs_obj.remove("quickEntryShortcut");
            }
        }
    }

    let serialized = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("序列化 Claude 配置失败: {e}"))?;
    let tmp_path = cfg_path.with_extension("json.stype-tmp");
    fs::write(&tmp_path, serialized).map_err(|e| format!("写入临时配置失败: {e}"))?;
    fs::rename(&tmp_path, cfg_path).map_err(|e| format!("原子替换 Claude 配置失败: {e}"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn is_claude_quick_entry_disabled() -> bool {
    let Some(path) = claude_desktop_config_path() else {
        return false;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    matches!(
        val.get("preferences")
            .and_then(|p| p.get("quickEntryShortcut"))
            .and_then(Value::as_str),
        Some("off" | "disabled" | "none" | "")
    )
}

#[cfg(target_os = "macos")]
fn is_macos_process_running(exact_name: &str) -> bool {
    std::process::Command::new("/usr/bin/pgrep")
        .arg("-x")
        .arg(exact_name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn is_macos_system_dictation_hotkey_enabled() -> bool {
    let Ok(home) = std::env::var("HOME") else {
        return false;
    };
    let plist_path = PathBuf::from(home)
        .join("Library")
        .join("Preferences")
        .join("com.apple.symbolichotkeys.plist");
    let Some(json) = read_plist_as_json(&plist_path) else {
        return false;
    };
    json.get("AppleSymbolicHotKeys")
        .and_then(|h| h.get("164"))
        .and_then(|entry| entry.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn read_macos_fn_usage_type() -> Option<i64> {
    let home = std::env::var("HOME").ok()?;
    let plist_path = PathBuf::from(home)
        .join("Library")
        .join("Preferences")
        .join("com.apple.HIToolbox.plist");
    let json = read_plist_as_json(&plist_path)?;
    json.get("AppleFnUsageType").and_then(Value::as_i64)
}

#[cfg(target_os = "macos")]
fn read_plist_as_json(path: &Path) -> Option<Value> {
    if !path.exists() {
        return None;
    }
    let output = std::process::Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_config_takeover_preserves_existing_fields_and_restores_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "stype_conflict_doc_test_{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("claude_desktop_config.json");
        fs::write(
            &cfg,
            r#"{"coworkUserFilesPath":"/tmp/a","preferences":{"sidebarMode":"epitaxy"}}"#,
        )
        .unwrap();

        set_claude_quick_entry_shortcut_at(&cfg, Some("off")).unwrap();
        let updated: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(updated["coworkUserFilesPath"], "/tmp/a");
        assert_eq!(updated["preferences"]["sidebarMode"], "epitaxy");
        assert_eq!(updated["preferences"]["quickEntryShortcut"], "off");
        assert!(cfg.with_extension("json.stype-bak").exists());

        set_claude_quick_entry_shortcut_at(&cfg, None).unwrap();
        let restored: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(restored["preferences"].get("quickEntryShortcut").is_none());
        assert_eq!(restored["preferences"]["sidebarMode"], "epitaxy");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn internal_shortcut_collision_is_detected() {
        let mut prefs = UserPreferences::default();
        prefs.hotkey.trigger = HotkeyTrigger::RightOption;
        prefs.qa_hotkey = Some(ShortcutBinding {
            primary: "RightOption".into(),
            modifiers: Vec::new(),
        });
        let conflicts = inspect_trigger_conflicts(HotkeyTrigger::RightOption, &prefs);
        assert!(conflicts.iter().any(|c| c.id == "stype_qa"));
    }
}
