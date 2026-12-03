use super::*;

// ─────────────────────────── 自定义组合键 ───────────────────────────

/// 测试一个组合键是否可以注册（验证格式，不实际注册）。
#[tauri::command]
pub fn validate_shortcut_binding(binding: ShortcutBinding) -> Result<(), String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_dictation_hotkey(
    coord: CoordinatorState<'_>,
    binding: ShortcutBinding,
) -> Result<(), String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_bare_shift_dictation_shortcut(&binding)?;
    let mut prefs = coord.prefs().get();
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_dictation_qa_hotkey_overlap(&binding, qa_hotkey)?;
    }
    reject_dictation_translation_hotkey_overlap(&binding, &prefs.translation_hotkey)?;
    reject_dictation_switch_style_hotkey_overlap(&binding, &prefs.switch_style_hotkey)?;
    reject_dictation_open_app_hotkey_overlap(&binding, &prefs.open_app_hotkey)?;
    reject_dictation_scene_recognition_hotkey_overlap(&binding, &prefs.scene_recognition_hotkey)?;
    reject_dictation_output_length_shorter_hotkey_overlap(
        &binding,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_dictation_output_length_longer_hotkey_overlap(
        &binding,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_dictation_paste_last_result_hotkey_overlap(&binding, &prefs.paste_last_result_hotkey)?;
    reject_hotkey_overlap(
        &binding,
        &prefs.accept_scene_suggestion_hotkey,
        "听写快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        &binding,
        &prefs.raw_mode_hotkey,
        "听写快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        &binding,
        &prefs.output_length_level_hotkeys,
        "听写快捷键",
    )?;
    prefs.dictation_hotkey = binding;
    sync_dictation_hotkey_legacy_fields(&mut prefs);
    coord.prefs().set(prefs).map_err(|e| e.to_string())?;
    coord.update_hotkey_binding();
    coord.update_combo_hotkey_binding();
    Ok(())
}

#[tauri::command]
pub fn set_translation_hotkey(
    coord: CoordinatorState<'_>,
    binding: ShortcutBinding,
) -> Result<(), String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    let previous = coord.prefs().get();
    reject_dictation_translation_hotkey_overlap(&previous.dictation_hotkey, &binding)?;
    if let Some(qa_hotkey) = previous.qa_hotkey.as_ref() {
        reject_qa_translation_hotkey_overlap(qa_hotkey, &binding)?;
    }
    reject_translation_switch_style_hotkey_overlap(&binding, &previous.switch_style_hotkey)?;
    reject_translation_open_app_hotkey_overlap(&binding, &previous.open_app_hotkey)?;
    reject_translation_scene_recognition_hotkey_overlap(
        &binding,
        &previous.scene_recognition_hotkey,
    )?;
    reject_translation_output_length_shorter_hotkey_overlap(
        &binding,
        &previous.output_length_shorter_hotkey,
    )?;
    reject_translation_output_length_longer_hotkey_overlap(
        &binding,
        &previous.output_length_longer_hotkey,
    )?;
    reject_translation_paste_last_result_hotkey_overlap(
        &binding,
        &previous.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &binding,
        &previous.accept_scene_suggestion_hotkey,
        "翻译快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        &binding,
        &previous.raw_mode_hotkey,
        "翻译快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        &binding,
        &previous.output_length_level_hotkeys,
        "翻译快捷键",
    )?;
    let mut prefs = previous.clone();
    prefs.translation_hotkey = binding;
    coord.prefs().set(prefs).map_err(|e| e.to_string())?;
    if let Err(e) = coord.try_update_translation_hotkey_binding() {
        if let Err(rollback_err) = coord.prefs().set(previous) {
            log::warn!("[commands] 回滚翻译快捷键失败: {rollback_err}");
        }
        coord.update_translation_hotkey_binding();
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
pub fn set_switch_style_hotkey(
    coord: CoordinatorState<'_>,
    binding: ShortcutBinding,
) -> Result<(), String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let mut prefs = coord.prefs().get();
    reject_dictation_switch_style_hotkey_overlap(&prefs.dictation_hotkey, &binding)?;
    reject_translation_switch_style_hotkey_overlap(&prefs.translation_hotkey, &binding)?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_qa_switch_style_hotkey_overlap(qa_hotkey, &binding)?;
    }
    reject_switch_style_open_app_hotkey_overlap(&binding, &prefs.open_app_hotkey)?;
    reject_switch_style_scene_recognition_hotkey_overlap(
        &binding,
        &prefs.scene_recognition_hotkey,
    )?;
    reject_switch_style_output_length_shorter_hotkey_overlap(
        &binding,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_switch_style_output_length_longer_hotkey_overlap(
        &binding,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_switch_style_paste_last_result_hotkey_overlap(
        &binding,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &binding,
        &prefs.accept_scene_suggestion_hotkey,
        "切换风格快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        &binding,
        &prefs.raw_mode_hotkey,
        "切换风格快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        &binding,
        &prefs.output_length_level_hotkeys,
        "切换风格快捷键",
    )?;
    prefs.switch_style_hotkey = binding;
    coord.prefs().set(prefs).map_err(|e| e.to_string())?;
    coord.update_switch_style_hotkey_binding();
    Ok(())
}

#[tauri::command]
pub fn set_open_app_hotkey(
    coord: CoordinatorState<'_>,
    binding: ShortcutBinding,
) -> Result<(), String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let mut prefs = coord.prefs().get();
    reject_dictation_open_app_hotkey_overlap(&prefs.dictation_hotkey, &binding)?;
    reject_translation_open_app_hotkey_overlap(&prefs.translation_hotkey, &binding)?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_qa_open_app_hotkey_overlap(qa_hotkey, &binding)?;
    }
    reject_switch_style_open_app_hotkey_overlap(&prefs.switch_style_hotkey, &binding)?;
    reject_open_app_scene_recognition_hotkey_overlap(&binding, &prefs.scene_recognition_hotkey)?;
    reject_open_app_output_length_shorter_hotkey_overlap(
        &binding,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_open_app_output_length_longer_hotkey_overlap(
        &binding,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_open_app_paste_last_result_hotkey_overlap(&binding, &prefs.paste_last_result_hotkey)?;
    reject_hotkey_overlap(
        &binding,
        &prefs.accept_scene_suggestion_hotkey,
        "打开应用快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        &binding,
        &prefs.raw_mode_hotkey,
        "打开应用快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        &binding,
        &prefs.output_length_level_hotkeys,
        "打开应用快捷键",
    )?;
    prefs.open_app_hotkey = binding;
    coord.prefs().set(prefs).map_err(|e| e.to_string())?;
    coord.update_open_app_hotkey_binding();
    Ok(())
}

#[tauri::command]
pub fn set_scene_recognition_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_scene_recognition_hotkey_collisions(&binding, prefs)
                .map_err(|e| anyhow::anyhow!(e))?;
            prefs.scene_recognition_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_scene_recognition_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_output_length_level_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    level: u8,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let level = normalize_output_length_hotkey_level(level)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_output_length_level_hotkey_collisions(level, &binding, prefs)
                .map_err(|e| anyhow::anyhow!(e))?;
            let idx = output_length_hotkey_index(level);
            if prefs.output_length_level_hotkeys.len() != 7 {
                prefs.output_length_level_hotkeys =
                    default_output_length_level_hotkeys_for_command();
            }
            prefs.output_length_level_hotkeys[idx] = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_output_length_level_hotkey_binding(level);
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_paste_last_result_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_paste_last_result_hotkey_collisions(&binding, prefs)
                .map_err(|e| anyhow::anyhow!(e))?;
            prefs.paste_last_result_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_paste_last_result_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_accept_scene_suggestion_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_accept_scene_suggestion_hotkey_collisions(&binding, prefs)
                .map_err(|e| anyhow::anyhow!(e))?;
            prefs.accept_scene_suggestion_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_accept_scene_suggestion_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

/// 朗读快捷键。碰撞检查走 persist 时的全局 reject_hotkey_collisions,
/// 此处只做基本校验(与其它 action setter 的最小集合一致)。
/// 标注窗读截图底图:返回 base64(文件在 tmp,几百 KB~2MB,base64 足够)。
#[tauri::command]
pub fn screenshot_read_png(path: String) -> Result<String, String> {
    // 只允许读本 app 落在 temp 目录的截图,防任意文件读取。
    let p = std::path::PathBuf::from(&path);
    if !p.starts_with(std::env::temp_dir()) || !path.contains("openless-shot-") {
        return Err("非法截图路径".to_string());
    }
    let bytes = std::fs::read(&p).map_err(|e| format!("读截图失败: {e}"))?;
    use base64::Engine as _;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// 标注完成:PNG(base64)写系统剪贴板。
#[tauri::command]
pub fn screenshot_copy_annotated(
    coord: CoordinatorState<'_>,
    png_base64: String,
) -> Result<(), String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png_base64.as_bytes())
        .map_err(|e| format!("PNG 解码失败: {e}"))?;
    crate::screenshot::copy_png_to_clipboard(&bytes)?;
    // 配置了保存目录时,标注成品同样落盘(失败不打断,剪贴板已成功)。
    crate::screenshot::save_png_to_dir(&bytes, &coord.prefs().get().screenshot_save_dir);
    Ok(())
}

#[tauri::command]
pub fn screenshot_annotate_ready(app: AppHandle) {
    crate::show_prepared_annotate_window(&app);
}

macro_rules! screenshot_hotkey_setter {
    ($name:ident, $field:ident) => {
        #[tauri::command]
        pub fn $name(
            coord: CoordinatorState<'_>,
            app: AppHandle,
            binding: ShortcutBinding,
        ) -> Result<UserPreferences, String> {
            crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
            reject_modifier_only_action_shortcut(&binding)?;
            let prefs = coord
                .prefs()
                .update(|prefs| {
                    prefs.$field = binding.clone();
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
            coord.update_screenshot_hotkey_bindings();
            emit_prefs_changed(&app, &prefs);
            Ok(prefs)
        }
    };
}

/// 截图自动保存目录(空串 = 关闭落盘)。
#[tauri::command]
pub fn set_screenshot_save_dir(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    dir: String,
) -> Result<UserPreferences, String> {
    let trimmed = dir.trim();
    if !trimmed.is_empty() && !std::path::Path::new(trimmed).is_dir() {
        return Err("目录不存在或不可用".to_string());
    }
    let value = trimmed.to_string();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.screenshot_save_dir = value.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

screenshot_hotkey_setter!(set_screenshot_area_hotkey, screenshot_area_hotkey);
screenshot_hotkey_setter!(set_screenshot_full_hotkey, screenshot_full_hotkey);

#[tauri::command]
pub fn set_read_aloud_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.read_aloud_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_read_aloud_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_raw_mode_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_raw_mode_hotkey_collisions(&binding, prefs).map_err(|e| anyhow::anyhow!(e))?;
            prefs.raw_mode_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_raw_mode_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_ai_command_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: ShortcutBinding,
) -> Result<UserPreferences, String> {
    crate::shortcut_binding::validate_binding(&binding).map_err(|e| e.to_string())?;
    reject_modifier_only_action_shortcut(&binding)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            reject_hotkey_overlap(
                &prefs.dictation_hotkey,
                &binding,
                "AI 指令快捷键不能和听写快捷键相同",
            )
            .map_err(|e| anyhow::anyhow!(e))?;
            if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
                reject_hotkey_overlap(
                    qa_hotkey,
                    &binding,
                    "AI 指令快捷键不能和划词问答快捷键相同",
                )
                .map_err(|e| anyhow::anyhow!(e))?;
            }
            reject_hotkey_overlap(
                &prefs.read_aloud_hotkey,
                &binding,
                "AI 指令快捷键不能和朗读快捷键相同",
            )
            .map_err(|e| anyhow::anyhow!(e))?;
            reject_hotkey_overlap(
                &prefs.raw_mode_hotkey,
                &binding,
                "AI 指令快捷键不能和原文模式快捷键相同",
            )
            .map_err(|e| anyhow::anyhow!(e))?;
            prefs.ai_command_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_ai_command_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

pub(super) fn reject_modifier_only_action_shortcut(binding: &ShortcutBinding) -> Result<(), String> {
    if binding.modifiers.is_empty()
        && (binding.primary.eq_ignore_ascii_case("shift")
            || crate::shortcut_binding::legacy_modifier_trigger(binding).is_some())
    {
        return Err("该快捷键需要使用组合键或非修饰主键".into());
    }
    Ok(())
}

#[tauri::command]
pub fn validate_combo_hotkey(binding: ComboBinding) -> Result<(), String> {
    let shortcut = ShortcutBinding {
        primary: binding.primary,
        modifiers: binding.modifiers,
    };
    reject_bare_shift_dictation_shortcut(&shortcut)?;
    crate::combo_hotkey::validate_binding(&shortcut).map_err(|e| e.to_string())
}

/// 设置自定义录音组合键并热更新 monitor。
#[tauri::command]
pub fn set_combo_hotkey(coord: CoordinatorState<'_>, binding: ComboBinding) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    let shortcut = ShortcutBinding {
        primary: binding.primary.clone(),
        modifiers: binding.modifiers.clone(),
    };
    reject_bare_shift_dictation_shortcut(&shortcut)?;
    crate::combo_hotkey::validate_binding(&shortcut).map_err(|e| e.to_string())?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_dictation_qa_hotkey_overlap(&shortcut, qa_hotkey)?;
    }
    reject_dictation_translation_hotkey_overlap(&shortcut, &prefs.translation_hotkey)?;
    reject_dictation_switch_style_hotkey_overlap(&shortcut, &prefs.switch_style_hotkey)?;
    reject_dictation_open_app_hotkey_overlap(&shortcut, &prefs.open_app_hotkey)?;
    reject_dictation_scene_recognition_hotkey_overlap(&shortcut, &prefs.scene_recognition_hotkey)?;
    reject_dictation_output_length_shorter_hotkey_overlap(
        &shortcut,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_dictation_output_length_longer_hotkey_overlap(
        &shortcut,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_dictation_paste_last_result_hotkey_overlap(&shortcut, &prefs.paste_last_result_hotkey)?;
    reject_output_length_level_hotkeys_overlap(
        &shortcut,
        &prefs.output_length_level_hotkeys,
        "听写快捷键",
    )?;
    prefs.custom_combo_hotkey = Some(binding);
    prefs.dictation_hotkey = shortcut;
    sync_dictation_hotkey_legacy_fields(&mut prefs);
    coord.prefs().set(prefs).map_err(|e| e.to_string())?;
    coord.update_hotkey_binding();
    coord.update_combo_hotkey_binding();
    Ok(())
}

pub(super) fn reject_bare_shift_dictation_shortcut(binding: &ShortcutBinding) -> Result<(), String> {
    if binding.modifiers.is_empty() && binding.primary.eq_ignore_ascii_case("shift") {
        return Err("Shift 单键目前只能用于翻译快捷键".into());
    }
    Ok(())
}

pub(super) fn sync_dictation_hotkey_legacy_fields(prefs: &mut UserPreferences) {
    if let Some(trigger) = crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey)
    {
        prefs.hotkey.trigger = trigger;
        prefs.custom_combo_hotkey = None;
        return;
    }
    prefs.hotkey.trigger = crate::types::HotkeyTrigger::Custom;
    prefs.custom_combo_hotkey = if prefs.dictation_hotkey.primary.trim().is_empty() {
        None
    } else {
        Some(ComboBinding {
            primary: prefs.dictation_hotkey.primary.clone(),
            modifiers: prefs.dictation_hotkey.modifiers.clone(),
        })
    };
}

pub(super) fn reject_dictation_qa_hotkey_overlap(
    dictation: &ShortcutBinding,
    qa: &ShortcutBinding,
) -> Result<(), String> {
    if shortcut_bindings_overlap(dictation, qa) {
        return Err("QA 快捷键不能和听写快捷键相同".into());
    }
    Ok(())
}

pub(super) fn reject_hotkey_overlap(
    left: &ShortcutBinding,
    right: &ShortcutBinding,
    message: impl Into<String>,
) -> Result<(), String> {
    if shortcut_bindings_overlap(left, right) {
        return Err(message.into());
    }
    Ok(())
}

pub(super) fn normalize_output_length_hotkey_level(level: u8) -> Result<u8, String> {
    if (1..=7).contains(&level) {
        Ok(level)
    } else {
        Err("输出长短档位必须在 1-7 之间".into())
    }
}

pub(super) fn output_length_hotkey_index(level: u8) -> usize {
    level.clamp(1, 7) as usize - 1
}

pub(super) fn default_output_length_level_hotkeys_for_command() -> Vec<ShortcutBinding> {
    (1..=7)
        .map(|level| ShortcutBinding {
            primary: level.to_string(),
            modifiers: default_app_shortcut_modifiers_for_command(),
        })
        .collect()
}

pub(super) fn default_app_shortcut_modifiers_for_command() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        vec!["cmd".into(), "shift".into()]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec!["ctrl".into(), "shift".into()]
    }
}

pub(super) fn reject_output_length_level_hotkeys_overlap(
    binding: &ShortcutBinding,
    level_hotkeys: &[ShortcutBinding],
    owner_label: &str,
) -> Result<(), String> {
    for (idx, level_binding) in level_hotkeys.iter().enumerate() {
        if shortcut_bindings_overlap(binding, level_binding) {
            return Err(format!(
                "{owner_label}不能和输出长短 {}/7 档快捷键相同",
                idx + 1
            ));
        }
    }
    Ok(())
}

pub(super) fn reject_output_length_level_hotkeys_collisions(
    level_hotkeys: &[ShortcutBinding],
    prefs: &UserPreferences,
) -> Result<(), String> {
    for (idx, binding) in level_hotkeys.iter().take(7).enumerate() {
        let level = (idx + 1) as u8;
        reject_output_length_level_hotkey_collisions(level, binding, prefs)?;
    }
    Ok(())
}

pub(super) fn reject_output_length_level_hotkey_collisions(
    level: u8,
    binding: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    let level = normalize_output_length_hotkey_level(level)?;
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和听写快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和翻译快捷键相同"),
    )?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_hotkey_overlap(
            qa_hotkey,
            binding,
            format!("输出长短 {level}/7 档快捷键不能和 QA 快捷键相同"),
        )?;
    }
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和切换风格快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和打开应用快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和场景识别快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和粘贴上次结果快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.accept_scene_suggestion_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和采纳专家包建议快捷键相同"),
    )?;
    reject_hotkey_overlap(
        &prefs.raw_mode_hotkey,
        binding,
        format!("输出长短 {level}/7 档快捷键不能和原文模式快捷键相同"),
    )?;
    for (idx, existing) in prefs.output_length_level_hotkeys.iter().enumerate() {
        let existing_level = (idx + 1) as u8;
        if existing_level == level {
            continue;
        }
        reject_hotkey_overlap(
            existing,
            binding,
            format!("输出长短 {level}/7 档快捷键不能和输出长短 {existing_level}/7 档快捷键相同"),
        )?;
    }
    Ok(())
}

pub(super) fn reject_hotkey_collisions(prefs: &UserPreferences) -> Result<(), String> {
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_qa_hotkey_collisions(qa_hotkey, prefs)?;
    }
    if let Some(assistant_hotkey) = prefs.assistant_hotkey.as_ref() {
        reject_assistant_hotkey_collisions(assistant_hotkey, prefs)?;
    }
    reject_dictation_translation_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.translation_hotkey,
    )?;
    reject_dictation_switch_style_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.switch_style_hotkey,
    )?;
    reject_dictation_open_app_hotkey_overlap(&prefs.dictation_hotkey, &prefs.open_app_hotkey)?;
    reject_dictation_scene_recognition_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.scene_recognition_hotkey,
    )?;
    reject_dictation_output_length_shorter_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_dictation_output_length_longer_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_dictation_paste_last_result_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和听写快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和听写快捷键相同",
    )?;
    reject_translation_switch_style_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.switch_style_hotkey,
    )?;
    reject_translation_open_app_hotkey_overlap(&prefs.translation_hotkey, &prefs.open_app_hotkey)?;
    reject_translation_scene_recognition_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.scene_recognition_hotkey,
    )?;
    reject_translation_output_length_shorter_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_translation_output_length_longer_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_translation_paste_last_result_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和翻译快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和翻译快捷键相同",
    )?;
    reject_switch_style_open_app_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.open_app_hotkey,
    )?;
    reject_switch_style_scene_recognition_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.scene_recognition_hotkey,
    )?;
    reject_switch_style_output_length_shorter_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_switch_style_output_length_longer_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_switch_style_paste_last_result_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和切换风格快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和切换风格快捷键相同",
    )?;
    reject_open_app_scene_recognition_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.scene_recognition_hotkey,
    )?;
    reject_open_app_output_length_shorter_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_open_app_output_length_longer_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_open_app_paste_last_result_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和打开应用快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和打开应用快捷键相同",
    )?;
    reject_scene_recognition_output_length_shorter_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_scene_recognition_output_length_longer_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_output_length_shorter_longer_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_scene_recognition_paste_last_result_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和场景识别快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和场景识别快捷键相同",
    )?;
    reject_output_length_shorter_paste_last_result_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_output_length_longer_paste_last_result_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和输出更短快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和输出更长快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和输出更短快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和输出更长快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和粘贴上次结果快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和粘贴上次结果快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.accept_scene_suggestion_hotkey,
        &prefs.raw_mode_hotkey,
        "采纳专家包建议快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_collisions(&prefs.output_length_level_hotkeys, prefs)?;
    Ok(())
}

pub(super) fn reject_qa_hotkey_collisions(
    qa_hotkey: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_dictation_qa_hotkey_overlap(&prefs.dictation_hotkey, qa_hotkey)?;
    reject_qa_translation_hotkey_overlap(qa_hotkey, &prefs.translation_hotkey)?;
    reject_qa_switch_style_hotkey_overlap(qa_hotkey, &prefs.switch_style_hotkey)?;
    reject_qa_open_app_hotkey_overlap(qa_hotkey, &prefs.open_app_hotkey)?;
    reject_qa_scene_recognition_hotkey_overlap(qa_hotkey, &prefs.scene_recognition_hotkey)?;
    reject_qa_output_length_shorter_hotkey_overlap(qa_hotkey, &prefs.output_length_shorter_hotkey)?;
    reject_qa_output_length_longer_hotkey_overlap(qa_hotkey, &prefs.output_length_longer_hotkey)?;
    reject_qa_paste_last_result_hotkey_overlap(qa_hotkey, &prefs.paste_last_result_hotkey)?;
    reject_hotkey_overlap(
        qa_hotkey,
        &prefs.accept_scene_suggestion_hotkey,
        "采纳专家包建议快捷键不能和 QA 快捷键相同",
    )?;
    reject_hotkey_overlap(
        qa_hotkey,
        &prefs.raw_mode_hotkey,
        "原文模式快捷键不能和 QA 快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        qa_hotkey,
        &prefs.output_length_level_hotkeys,
        "QA 快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_assistant_hotkey_collisions(
    assistant_hotkey: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        assistant_hotkey,
        "助手快捷键不能和听写快捷键相同",
    )?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_hotkey_overlap(
            qa_hotkey,
            assistant_hotkey,
            "助手快捷键不能和 QA 快捷键相同",
        )?;
    }
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        assistant_hotkey,
        "助手快捷键不能和翻译快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        assistant_hotkey,
        "助手快捷键不能和切换风格快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        assistant_hotkey,
        "助手快捷键不能和打开应用快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        assistant_hotkey,
        "助手快捷键不能和场景识别快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        assistant_hotkey,
        "助手快捷键不能和粘贴上次结果快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.accept_scene_suggestion_hotkey,
        assistant_hotkey,
        "助手快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.raw_mode_hotkey,
        assistant_hotkey,
        "助手快捷键不能和原文模式快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.read_aloud_hotkey,
        assistant_hotkey,
        "助手快捷键不能和朗读快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.screenshot_area_hotkey,
        assistant_hotkey,
        "助手快捷键不能和区域截图快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.screenshot_full_hotkey,
        assistant_hotkey,
        "助手快捷键不能和全屏截图快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        assistant_hotkey,
        &prefs.output_length_level_hotkeys,
        "助手快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_scene_recognition_hotkey_collisions(
    scene_recognition: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_dictation_scene_recognition_hotkey_overlap(&prefs.dictation_hotkey, scene_recognition)?;
    reject_translation_scene_recognition_hotkey_overlap(
        &prefs.translation_hotkey,
        scene_recognition,
    )?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_qa_scene_recognition_hotkey_overlap(qa_hotkey, scene_recognition)?;
    }
    reject_switch_style_scene_recognition_hotkey_overlap(
        &prefs.switch_style_hotkey,
        scene_recognition,
    )?;
    reject_open_app_scene_recognition_hotkey_overlap(&prefs.open_app_hotkey, scene_recognition)?;
    reject_scene_recognition_output_length_shorter_hotkey_overlap(
        scene_recognition,
        &prefs.output_length_shorter_hotkey,
    )?;
    reject_scene_recognition_output_length_longer_hotkey_overlap(
        scene_recognition,
        &prefs.output_length_longer_hotkey,
    )?;
    reject_scene_recognition_paste_last_result_hotkey_overlap(
        scene_recognition,
        &prefs.paste_last_result_hotkey,
    )?;
    reject_hotkey_overlap(
        scene_recognition,
        &prefs.accept_scene_suggestion_hotkey,
        "场景识别快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        scene_recognition,
        &prefs.raw_mode_hotkey,
        "场景识别快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        scene_recognition,
        &prefs.output_length_level_hotkeys,
        "场景识别快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_paste_last_result_hotkey_collisions(
    paste_last: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_dictation_paste_last_result_hotkey_overlap(&prefs.dictation_hotkey, paste_last)?;
    reject_translation_paste_last_result_hotkey_overlap(&prefs.translation_hotkey, paste_last)?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_qa_paste_last_result_hotkey_overlap(qa_hotkey, paste_last)?;
    }
    reject_switch_style_paste_last_result_hotkey_overlap(&prefs.switch_style_hotkey, paste_last)?;
    reject_open_app_paste_last_result_hotkey_overlap(&prefs.open_app_hotkey, paste_last)?;
    reject_scene_recognition_paste_last_result_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        paste_last,
    )?;
    reject_output_length_shorter_paste_last_result_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        paste_last,
    )?;
    reject_output_length_longer_paste_last_result_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        paste_last,
    )?;
    reject_hotkey_overlap(
        paste_last,
        &prefs.accept_scene_suggestion_hotkey,
        "粘贴上次结果快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_hotkey_overlap(
        paste_last,
        &prefs.raw_mode_hotkey,
        "粘贴上次结果快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        paste_last,
        &prefs.output_length_level_hotkeys,
        "粘贴上次结果快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_accept_scene_suggestion_hotkey_collisions(
    accept: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        accept,
        "采纳专家包建议快捷键不能和听写快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        accept,
        "采纳专家包建议快捷键不能和翻译快捷键相同",
    )?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_hotkey_overlap(
            qa_hotkey,
            accept,
            "采纳专家包建议快捷键不能和 QA 快捷键相同",
        )?;
    }
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        accept,
        "采纳专家包建议快捷键不能和切换风格快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        accept,
        "采纳专家包建议快捷键不能和打开应用快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        accept,
        "采纳专家包建议快捷键不能和场景识别快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        accept,
        "采纳专家包建议快捷键不能和输出更短快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        accept,
        "采纳专家包建议快捷键不能和输出更长快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        accept,
        "采纳专家包建议快捷键不能和粘贴上次结果快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.raw_mode_hotkey,
        accept,
        "采纳专家包建议快捷键不能和原文模式快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        accept,
        &prefs.output_length_level_hotkeys,
        "采纳专家包建议快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_raw_mode_hotkey_collisions(
    raw_mode: &ShortcutBinding,
    prefs: &UserPreferences,
) -> Result<(), String> {
    reject_hotkey_overlap(
        &prefs.dictation_hotkey,
        raw_mode,
        "原文模式快捷键不能和听写快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.translation_hotkey,
        raw_mode,
        "原文模式快捷键不能和翻译快捷键相同",
    )?;
    if let Some(qa_hotkey) = prefs.qa_hotkey.as_ref() {
        reject_hotkey_overlap(qa_hotkey, raw_mode, "原文模式快捷键不能和 QA 快捷键相同")?;
    }
    reject_hotkey_overlap(
        &prefs.switch_style_hotkey,
        raw_mode,
        "原文模式快捷键不能和切换风格快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.open_app_hotkey,
        raw_mode,
        "原文模式快捷键不能和打开应用快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.scene_recognition_hotkey,
        raw_mode,
        "原文模式快捷键不能和场景识别快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_shorter_hotkey,
        raw_mode,
        "原文模式快捷键不能和输出更短快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.output_length_longer_hotkey,
        raw_mode,
        "原文模式快捷键不能和输出更长快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.paste_last_result_hotkey,
        raw_mode,
        "原文模式快捷键不能和粘贴上次结果快捷键相同",
    )?;
    reject_hotkey_overlap(
        &prefs.accept_scene_suggestion_hotkey,
        raw_mode,
        "原文模式快捷键不能和采纳专家包建议快捷键相同",
    )?;
    reject_output_length_level_hotkeys_overlap(
        raw_mode,
        &prefs.output_length_level_hotkeys,
        "原文模式快捷键",
    )?;
    Ok(())
}

pub(super) fn reject_dictation_translation_hotkey_overlap(
    dictation: &ShortcutBinding,
    translation: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(dictation, translation, "翻译快捷键不能和听写快捷键相同")
}

pub(super) fn reject_dictation_switch_style_hotkey_overlap(
    dictation: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        switch_style,
        "切换风格快捷键不能和听写快捷键相同",
    )
}

pub(super) fn reject_dictation_open_app_hotkey_overlap(
    dictation: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(dictation, open_app, "打开应用快捷键不能和听写快捷键相同")
}

pub(super) fn reject_dictation_scene_recognition_hotkey_overlap(
    dictation: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        scene_recognition,
        "场景识别快捷键不能和听写快捷键相同",
    )
}

pub(super) fn reject_dictation_output_length_shorter_hotkey_overlap(
    dictation: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        output_shorter,
        "输出更短快捷键不能和听写快捷键相同",
    )
}

pub(super) fn reject_dictation_output_length_longer_hotkey_overlap(
    dictation: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        output_longer,
        "输出更长快捷键不能和听写快捷键相同",
    )
}

pub(super) fn reject_dictation_paste_last_result_hotkey_overlap(
    dictation: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        paste_last,
        "粘贴上次结果快捷键不能和听写快捷键相同",
    )
}

pub(super) fn reject_qa_translation_hotkey_overlap(
    qa: &ShortcutBinding,
    translation: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, translation, "翻译快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_switch_style_hotkey_overlap(
    qa: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, switch_style, "切换风格快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_open_app_hotkey_overlap(
    qa: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, open_app, "打开应用快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_scene_recognition_hotkey_overlap(
    qa: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, scene_recognition, "场景识别快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_output_length_shorter_hotkey_overlap(
    qa: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, output_shorter, "输出更短快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_output_length_longer_hotkey_overlap(
    qa: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, output_longer, "输出更长快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_qa_paste_last_result_hotkey_overlap(
    qa: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, paste_last, "粘贴上次结果快捷键不能和 QA 快捷键相同")
}

pub(super) fn reject_translation_switch_style_hotkey_overlap(
    translation: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        switch_style,
        "切换风格快捷键不能和翻译快捷键相同",
    )
}

pub(super) fn reject_translation_open_app_hotkey_overlap(
    translation: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(translation, open_app, "打开应用快捷键不能和翻译快捷键相同")
}

pub(super) fn reject_translation_scene_recognition_hotkey_overlap(
    translation: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        scene_recognition,
        "场景识别快捷键不能和翻译快捷键相同",
    )
}

pub(super) fn reject_translation_output_length_shorter_hotkey_overlap(
    translation: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        output_shorter,
        "输出更短快捷键不能和翻译快捷键相同",
    )
}

pub(super) fn reject_translation_output_length_longer_hotkey_overlap(
    translation: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        output_longer,
        "输出更长快捷键不能和翻译快捷键相同",
    )
}

pub(super) fn reject_translation_paste_last_result_hotkey_overlap(
    translation: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        paste_last,
        "粘贴上次结果快捷键不能和翻译快捷键相同",
    )
}

pub(super) fn reject_switch_style_open_app_hotkey_overlap(
    switch_style: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        open_app,
        "打开应用快捷键不能和切换风格快捷键相同",
    )
}

pub(super) fn reject_switch_style_scene_recognition_hotkey_overlap(
    switch_style: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        scene_recognition,
        "场景识别快捷键不能和切换风格快捷键相同",
    )
}

pub(super) fn reject_switch_style_output_length_shorter_hotkey_overlap(
    switch_style: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        output_shorter,
        "输出更短快捷键不能和切换风格快捷键相同",
    )
}

pub(super) fn reject_switch_style_output_length_longer_hotkey_overlap(
    switch_style: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        output_longer,
        "输出更长快捷键不能和切换风格快捷键相同",
    )
}

pub(super) fn reject_switch_style_paste_last_result_hotkey_overlap(
    switch_style: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        paste_last,
        "粘贴上次结果快捷键不能和切换风格快捷键相同",
    )
}

pub(super) fn reject_open_app_scene_recognition_hotkey_overlap(
    open_app: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        scene_recognition,
        "场景识别快捷键不能和打开应用快捷键相同",
    )
}

pub(super) fn reject_open_app_output_length_shorter_hotkey_overlap(
    open_app: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        output_shorter,
        "输出更短快捷键不能和打开应用快捷键相同",
    )
}

pub(super) fn reject_open_app_output_length_longer_hotkey_overlap(
    open_app: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        output_longer,
        "输出更长快捷键不能和打开应用快捷键相同",
    )
}

pub(super) fn reject_open_app_paste_last_result_hotkey_overlap(
    open_app: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        paste_last,
        "粘贴上次结果快捷键不能和打开应用快捷键相同",
    )
}

pub(super) fn reject_scene_recognition_output_length_shorter_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        output_shorter,
        "输出更短快捷键不能和场景识别快捷键相同",
    )
}

pub(super) fn reject_scene_recognition_output_length_longer_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        output_longer,
        "输出更长快捷键不能和场景识别快捷键相同",
    )
}

pub(super) fn reject_scene_recognition_paste_last_result_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        paste_last,
        "粘贴上次结果快捷键不能和场景识别快捷键相同",
    )
}

pub(super) fn reject_output_length_shorter_longer_hotkey_overlap(
    output_shorter: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_shorter,
        output_longer,
        "输出更短快捷键不能和输出更长快捷键相同",
    )
}

pub(super) fn reject_output_length_shorter_paste_last_result_hotkey_overlap(
    output_shorter: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_shorter,
        paste_last,
        "粘贴上次结果快捷键不能和输出更短快捷键相同",
    )
}

pub(super) fn reject_output_length_longer_paste_last_result_hotkey_overlap(
    output_longer: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_longer,
        paste_last,
        "粘贴上次结果快捷键不能和输出更长快捷键相同",
    )
}

pub(super) fn shortcut_bindings_overlap(left: &ShortcutBinding, right: &ShortcutBinding) -> bool {
    let left_legacy = crate::shortcut_binding::legacy_modifier_trigger(left);
    let right_legacy = crate::shortcut_binding::legacy_modifier_trigger(right);
    match (left_legacy, right_legacy) {
        (Some(left), Some(right)) => left == right,
        (Some(_), None) | (None, Some(_)) => false,
        (None, None) => {
            if crate::shortcut_binding::has_side_specific_modifier(left)
                || crate::shortcut_binding::has_side_specific_modifier(right)
            {
                return shortcut_binding_fingerprint(left) == shortcut_binding_fingerprint(right);
            }
            let Ok(left) = crate::shortcut_binding::parse_global_hotkey(left) else {
                return false;
            };
            let Ok(right) = crate::shortcut_binding::parse_global_hotkey(right) else {
                return false;
            };
            left == right
        }
    }
}

pub(super) fn shortcut_binding_fingerprint(binding: &ShortcutBinding) -> String {
    let mut modifiers = binding
        .modifiers
        .iter()
        .map(|modifier| shortcut_modifier_fingerprint(modifier))
        .collect::<Vec<_>>();
    modifiers.sort();
    modifiers.dedup();
    format!(
        "{}|{}",
        binding.primary.trim().to_ascii_lowercase(),
        modifiers.join("+")
    )
}

pub(super) fn shortcut_modifier_fingerprint(raw: &str) -> String {
    if let Some(side) = crate::shortcut_binding::side_specific_modifier_key(raw) {
        return side.to_string();
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "command" => "cmd".into(),
        "control" => "ctrl".into(),
        "option" | "opt" => "alt".into(),
        "meta" | "win" => "super".into(),
        other => other.into(),
    }
}

// ─────────────────────── Stype 2.0 四合一热键冲突雷达与接管 ───────────────────────

#[tauri::command]
pub fn inspect_hotkey_conflicts(
    coord: CoordinatorState<'_>,
) -> crate::types::HotkeyConflictReport {
    let prefs = coord.prefs().get();
    crate::hotkey_conflict_doctor::inspect_hotkey_conflicts(&prefs)
}

#[tauri::command]
pub fn toggle_dictation_command_mode(coord: CoordinatorState<'_>) -> bool {
    coord.toggle_dictation_command_mode()
}

#[tauri::command]
pub fn resolve_hotkey_conflict(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    action: String,
    conflict_id: Option<String>,
    target_trigger: Option<crate::types::HotkeyTrigger>,
    enable_omni_mode: Option<bool>,
) -> Result<crate::types::HotkeyConflictReport, String> {
    let mut prefs = coord.prefs().get();
    match action.as_str() {
        "takeover" => {
            if let Some(cid) = conflict_id.as_deref() {
                let _ = crate::hotkey_conflict_doctor::apply_conflict_takeover_on_host(cid)?;
            }
            prefs.exclusive_hotkey_takeover = true;
            if enable_omni_mode.unwrap_or(true) {
                prefs.hotkey.mode = HotkeyMode::TapOrHold;
            }
        }
        "restoreTakeover" => {
            if let Some(cid) = conflict_id.as_deref() {
                let _ = crate::hotkey_conflict_doctor::restore_conflict_takeover_on_host(cid)?;
            }
            prefs.exclusive_hotkey_takeover = false;
        }
        "rebind" => {
            let trigger = target_trigger.ok_or_else(|| "缺少目标热键".to_string())?;
            let primary = match trigger {
                crate::types::HotkeyTrigger::RightCommand => "RightCommand",
                crate::types::HotkeyTrigger::RightControl => "RightControl",
                crate::types::HotkeyTrigger::RightOption | crate::types::HotkeyTrigger::RightAlt => {
                    "RightOption"
                }
                crate::types::HotkeyTrigger::LeftOption => "LeftOption",
                crate::types::HotkeyTrigger::LeftControl => "LeftControl",
                crate::types::HotkeyTrigger::Fn => "Fn",
                crate::types::HotkeyTrigger::MouseMiddle => "MouseMiddle",
                crate::types::HotkeyTrigger::MouseBack => "Mouse4",
                crate::types::HotkeyTrigger::MouseForward => "Mouse5",
                crate::types::HotkeyTrigger::Custom => return Err("不支持直接换绑为空自定义键".into()),
            };
            prefs.hotkey.trigger = trigger;
            prefs.dictation_hotkey = ShortcutBinding {
                primary: primary.to_string(),
                modifiers: Vec::new(),
            };
            prefs.custom_combo_hotkey = None;
            if enable_omni_mode.unwrap_or(true) {
                prefs.hotkey.mode = HotkeyMode::TapOrHold;
            }
        }
        "enableOmni4In1" => {
            prefs.hotkey.mode = HotkeyMode::TapOrHold;
        }
        _ => return Err(format!("未知冲突处置动作: {action}")),
    }

    coord.prefs().set(prefs.clone()).map_err(|e| e.to_string())?;
    coord.update_hotkey_binding();
    coord.update_combo_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(crate::hotkey_conflict_doctor::inspect_hotkey_conflicts(&prefs))
}
