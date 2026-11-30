use super::*;

// ─────────────────────────── QA (划词语音问答, issue #118) ───────────────────────────

/// 给前端 Settings 页渲染当前 QA 快捷键 label（如 `"Cmd+1"`）。
/// 未启用时返回空串。
#[tauri::command]
pub fn get_qa_hotkey_label(coord: CoordinatorState<'_>) -> String {
    coord.qa_hotkey_label()
}

/// 设置 QA 快捷键并热更新 monitor。
/// 传入 `None` 形式的字段不在这里支持——前端用 `binding == null` 时调下面的
/// "disable" 写法（写 prefs.qa_hotkey = None）即可。
#[tauri::command]
pub fn set_qa_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: Option<ShortcutBinding>,
) -> Result<UserPreferences, String> {
    if let Some(binding) = binding.as_ref() {
        crate::shortcut_binding::validate_binding(binding).map_err(|e| e.to_string())?;
        if binding.modifiers.is_empty() && binding.primary.eq_ignore_ascii_case("shift") {
            return Err("Shift 单键目前只能用于翻译快捷键".into());
        }
    }
    let next_binding = binding.clone();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            if let Some(binding) = next_binding.as_ref() {
                reject_qa_hotkey_collisions(binding, prefs).map_err(|e| anyhow::anyhow!(e))?;
            }
            prefs.qa_hotkey = next_binding;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_qa_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

/// 语音朗读页:朗读任意文本(与 ⌘3 同一引擎/路由;已在读则先停旧的)。
#[tauri::command]
pub fn read_aloud_text(coord: CoordinatorState<'_>, text: String) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("朗读内容为空".to_string());
    }
    if crate::speech::is_reading() {
        crate::speech::stop_reading();
    }
    let prefs = coord.prefs().get();
    tauri::async_runtime::spawn(async move {
        crate::speech::start_reading(text, &prefs.tts_provider, &prefs.tts_voice, prefs.tts_speed)
            .await;
    });
    Ok(())
}

#[tauri::command]
pub fn read_aloud_stop() {
    crate::speech::stop_reading();
}

/// 朗读链路状态:页面用来做通道可视化与播放态轮询。
#[tauri::command]
pub fn read_aloud_status() -> serde_json::Value {
    serde_json::json!({
        "reading": crate::speech::is_reading(),
        "phase": crate::speech::read_phase(),
        "engine": crate::speech::engine_state(),
        "localModelReady": crate::speech::local_model_ready(),
    })
}

/// 朗读文本(划词问答「发音」):按设置选音色来源,失败时依次降级本地模型与系统音色。
#[tauri::command]
pub async fn qa_speak_text(coord: CoordinatorState<'_>, text: String) -> Result<(), String> {
    let prefs = coord.prefs().get();
    crate::speech::speak(&text, &prefs.tts_provider, &prefs.tts_voice).await
}

#[tauri::command]
pub fn qa_stop_speaking() {
    crate::speech::stop();
}

// ─────────────────────────── Assistant Phase 1 ───────────────────────────

pub(super) fn assistant_store() -> Result<AssistantStore, String> {
    AssistantStore::new().map_err(|e| e.to_string())
}

pub(super) fn assistant_memory_store() -> Result<AssistantMemoryStore, String> {
    AssistantMemoryStore::new().map_err(|e| e.to_string())
}

pub(super) fn assistant_skill_store() -> Result<AssistantSkillStore, String> {
    AssistantSkillStore::new().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn assistant_send(
    app: AppHandle,
    coord: CoordinatorState<'_>,
    runtime: State<'_, AssistantRuntime>,
    session_id: Option<String>,
    message: String,
    images: Option<Vec<String>>,
) -> Result<AssistantSession, String> {
    let prefs = coord.prefs().get();
    let engine = AssistantEngine::new(ToolRegistry::new());
    let store = assistant_store()?;
    let memory = assistant_memory_store()?;
    let skills = assistant_skill_store()?;
    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    runtime.set_cancel_flag(Some(Arc::clone(&cancel_flag)));
    let result = engine
        .send(
            &app,
            &store,
            &memory,
            &skills,
            &runtime.confirm_broker,
            &prefs,
            session_id,
            message,
            images.unwrap_or_default(),
            cancel_flag,
        )
        .await
        .map_err(|e| e.to_string());
    runtime.set_cancel_flag(None);
    result
}

#[tauri::command]
pub fn assistant_confirm_reply(
    runtime: State<'_, AssistantRuntime>,
    id: String,
    allow: bool,
) -> bool {
    runtime.confirm_broker.reply(&id, allow)
}

#[tauri::command]
pub fn assistant_list_sessions() -> Result<Vec<AssistantSessionIndexEntry>, String> {
    assistant_store()?.list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_get_session(id: String) -> Result<Option<AssistantSession>, String> {
    assistant_store()?.get(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_delete_session(id: String) -> Result<bool, String> {
    assistant_store()?.delete(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_delete_sessions(ids: Vec<String>) -> Result<usize, String> {
    assistant_store()?
        .delete_many(&ids)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_rename_session(
    id: String,
    title: String,
) -> Result<Option<AssistantSession>, String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("title is empty".to_string());
    }
    assistant_store()?
        .rename(&id, trimmed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_set_session_pinned(
    id: String,
    pinned: bool,
) -> Result<Option<AssistantSession>, String> {
    assistant_store()?
        .set_pinned(&id, pinned)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_session_markdown(id: String) -> Result<Option<String>, String> {
    Ok(assistant_store()?
        .get(&id)
        .map_err(|e| e.to_string())?
        .map(|session| format_assistant_session_markdown(&session)))
}

#[tauri::command]
pub fn assistant_export_session_markdown(
    id: String,
    target_path: String,
) -> Result<String, String> {
    let session = assistant_store()?
        .get(&id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "session not found".to_string())?;
    let path = Path::new(&target_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create export dir: {error}"))?;
    }
    fs::write(path, format_assistant_session_markdown(&session))
        .map_err(|error| format!("write export file: {error}"))?;
    Ok(target_path)
}

#[tauri::command]
pub fn assistant_new_session() -> Result<AssistantSession, String> {
    let store = assistant_store()?;
    let memory = assistant_memory_store()?;
    let skills = assistant_skill_store()?;
    let system_prompt = memory
        .build_system_prompt_snapshot(
            &skills.list().map_err(|e| e.to_string())?,
            &ToolRegistry::new().schemas(),
        )
        .map_err(|e| e.to_string())?;
    store.create(system_prompt).map_err(|e| e.to_string())
}

pub(super) fn format_assistant_session_markdown(session: &AssistantSession) -> String {
    let title = if session.title.trim().is_empty() {
        "未命名会话"
    } else {
        session.title.trim()
    };
    let mut out = format!(
        "# {title}\n\n- Session: `{}`\n- Created: {}\n- Updated: {}\n",
        session.id, session.created_at, session.updated_at
    );
    if !session.summary.trim().is_empty() {
        out.push_str(&format!("- Summary: {}\n", session.summary.trim()));
    }
    out.push('\n');
    for message in &session.messages {
        match message.role.as_str() {
            "user" => {
                out.push_str("## 用户\n\n");
                out.push_str(message.content.trim());
                out.push_str("\n\n");
            }
            "assistant" if !message.content.trim().is_empty() => {
                out.push_str("## 助手\n\n");
                out.push_str(message.content.trim());
                out.push_str("\n\n");
            }
            "assistant" if !message.tool_calls.is_empty() => {
                out.push_str("## 工具调用\n\n");
                for call in &message.tool_calls {
                    out.push_str(&format!("- `{}`\n", call.name));
                }
                out.push('\n');
            }
            "tool" => {
                out.push_str("### 工具结果\n\n```json\n");
                out.push_str(message.content.trim());
                out.push_str("\n```\n\n");
            }
            _ => {}
        }
    }
    out.trim_end().to_string() + "\n"
}

#[tauri::command]
pub fn assistant_read_memory_files() -> Result<AssistantMemoryFiles, String> {
    assistant_memory_store()?
        .read_files()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_write_persona(content: String) -> Result<String, String> {
    assistant_memory_store()?
        .write_persona(&content)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_write_memory_file(
    target: MemoryTarget,
    content: String,
) -> Result<String, String> {
    assistant_memory_store()?
        .write_memory_file(target, &content)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_apply_memory(input: MemoryToolInput) -> Result<String, String> {
    assistant_memory_store()?
        .apply(input)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_list_skills() -> Result<Vec<AssistantSkillSummary>, String> {
    // 管理 UI 需看**全部** skill(含禁用的,才能重新启用);engine 拼 system prompt
    // 走 list()(只启用的),两条路径分开。
    let all = assistant_skill_store()?
        .list_all()
        .map_err(|e| e.to_string())?;
    Ok(all
        .into_iter()
        .map(|s| AssistantSkillSummary {
            name: s.name,
            description: s.description,
            enabled: s.enabled,
        })
        .collect())
}

/// 在 Finder / 文件管理器中打开助手 skills 目录。
#[tauri::command]
pub fn assistant_reveal_skills_dir() -> Result<(), String> {
    let store = assistant_skill_store()?;
    let dir = store.root();
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(dir)
            .status()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(dir)
            .status()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = dir;
    }
    Ok(())
}

#[tauri::command]
pub fn assistant_view_skill(name: String) -> Result<AssistantSkill, String> {
    assistant_skill_store()?
        .view(&name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_write_skill(name: String, content: String) -> Result<AssistantSkill, String> {
    assistant_skill_store()?
        .save(&name, &content)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_assistant_hotkey(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    binding: Option<ShortcutBinding>,
) -> Result<UserPreferences, String> {
    if let Some(binding) = binding.as_ref() {
        crate::shortcut_binding::validate_binding(binding).map_err(|e| e.to_string())?;
        reject_modifier_only_action_shortcut(binding)?;
    }
    let prefs = coord
        .prefs()
        .update(|prefs| {
            if let Some(binding) = binding.as_ref() {
                reject_assistant_hotkey_collisions(binding, prefs)
                    .map_err(|e| anyhow::anyhow!(e))?;
            }
            prefs.assistant_hotkey = binding.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    coord.update_assistant_hotkey_binding();
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_hotkey_mode(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    mode: HotkeyMode,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_hotkey_mode = mode;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub async fn assistant_submit_text_question(
    coord: CoordinatorState<'_>,
    message: String,
    force_new: Option<bool>,
) -> Result<(), String> {
    coord
        .submit_assistant_text_question(message, force_new.unwrap_or(false))
        .await
}

#[tauri::command]
pub fn assistant_window_dismiss(coord: CoordinatorState<'_>) {
    coord.assistant_window_dismiss();
}

#[tauri::command]
pub fn assistant_cancel_current(coord: CoordinatorState<'_>) {
    coord.assistant_cancel_current();
}

#[tauri::command]
pub fn assistant_new_panel_session(coord: CoordinatorState<'_>) {
    coord.assistant_new_panel_session();
}

#[tauri::command]
pub fn assistant_panel_snapshot(
    coord: CoordinatorState<'_>,
) -> crate::coordinator::AssistantPanelSnapshot {
    coord.assistant_panel_snapshot()
}

#[tauri::command]
pub fn assistant_insert_current_answer(
    coord: CoordinatorState<'_>,
) -> Result<InsertStatus, String> {
    coord.assistant_insert_current_answer()
}

#[tauri::command]
pub fn set_assistant_model_id(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    model_id: String,
) -> Result<UserPreferences, String> {
    let value = model_id.trim().to_string();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_model_id = value.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_custom_base_url(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    base_url: String,
) -> Result<UserPreferences, String> {
    let value = base_url.trim().to_string();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_custom_base_url = value.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_api_key(window: Window, api_key: String) -> Result<(), String> {
    ensure_main_window(&window)?;
    let value = api_key.trim();
    if value.is_empty() {
        CredentialsVault::remove(CredentialAccount::AssistantApiKey).map_err(|e| e.to_string())
    } else {
        CredentialsVault::set(CredentialAccount::AssistantApiKey, value).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn set_assistant_expert_model_id(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    model_id: String,
) -> Result<UserPreferences, String> {
    let value = model_id.trim().to_string();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_expert_model_id = value.clone();
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_expert_mode(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    enabled: bool,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_expert_mode = enabled;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_aux_model_id(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    model_id: String,
) -> Result<UserPreferences, String> {
    let value = model_id.trim().to_string();
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_aux_model_id = if value.is_empty() {
                "doubao-seed-1.6-flash".to_string()
            } else {
                value.clone()
            };
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_auto_speak(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    enabled: bool,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_auto_speak = enabled;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_reset_minutes(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    minutes: u32,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_reset_minutes = minutes;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_assistant_cloud_tts(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    enabled: bool,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.assistant_cloud_tts = enabled;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

/// 文字指令直接提问(快捷动作/追问 chips/关联词下钻)。
#[tauri::command]
pub async fn qa_submit_text_question(
    coord: CoordinatorState<'_>,
    question: String,
) -> Result<(), String> {
    coord.submit_qa_text_question(question).await
}

/// 用户点 ✕ / 按 Esc 关 QA 浮窗。
#[tauri::command]
pub fn qa_window_dismiss(coord: CoordinatorState<'_>) {
    coord.qa_window_dismiss();
}

/// 用户点 📌 / 取消 📌。pinned=true 时浮窗不会自动隐藏。
#[tauri::command]
pub fn qa_window_pin(coord: CoordinatorState<'_>, pinned: bool) {
    coord.qa_window_pin(pinned);
}

#[tauri::command]
pub fn qa_replace_rewrite_preview(coord: CoordinatorState<'_>) -> Result<InsertStatus, String> {
    coord.qa_replace_rewrite_preview()
}
