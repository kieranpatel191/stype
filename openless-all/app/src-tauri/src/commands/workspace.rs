use super::*;

// ─────────────────────────── history ───────────────────────────

#[tauri::command]
pub fn list_history(coord: CoordinatorState<'_>) -> Result<Vec<DictationSession>, String> {
    coord.history().list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search_history_entries(
    coord: CoordinatorState<'_>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<DictationSession>, String> {
    coord
        .history()
        .search(&query, limit.unwrap_or(200))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_session_trace(
    session_id: String,
) -> Result<Option<stype_domain::SessionTraceDag>, String> {
    crate::persistence::load_session_trace(&session_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_v2_storage_health() -> Option<stype_storage::StorageHealthStats> {
    crate::persistence::get_v2_storage_health()
}

#[tauri::command]
pub fn sync_v2_storage_now(
    coord: CoordinatorState<'_>,
) -> Option<stype_storage::StorageHealthStats> {
    crate::persistence::force_sync_v2_storage(coord.history(), coord.vocab())
}

#[tauri::command]
pub fn get_audio_vault_summary() -> crate::types::AudioVaultSummary {
    crate::persistence::get_audio_vault_summary()
}

#[tauri::command]
pub fn clear_audio_vault() -> Result<usize, String> {
    crate::persistence::clear_audio_vault_recordings().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn inspect_workspace_symbol_radar(
    coord: CoordinatorState<'_>,
) -> stype_lexicon::WorkspaceRadarInspection {
    coord.inspect_workspace_symbol_radar()
}

#[tauri::command]
pub fn test_phonetic_lexicon(
    coord: CoordinatorState<'_>,
    sample_text: String,
) -> crate::types::PhoneticLexiconTestResult {
    coord.test_phonetic_lexicon(sample_text)
}

#[tauri::command]
pub fn probe_mcp_server_status() -> Result<crate::types::McpServerSelfTestResult, String> {
    let dir = crate::persistence::data_dir().map_err(|e| e.to_string())?;
    Ok(crate::mcp_server::run_self_test(&dir))
}

#[tauri::command]
pub fn list_running_host_apps() -> Vec<crate::types::RunningHostApp> {
    let mut out: Vec<crate::types::RunningHostApp> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for (name, bundle_id) in crate::coordinator::list_macos_running_gui_apps() {
            let matcher = if !bundle_id.is_empty() {
                bundle_id.to_ascii_lowercase()
            } else {
                name.to_ascii_lowercase()
            };
            out.push(crate::types::RunningHostApp {
                name,
                bundle_id,
                matcher,
                is_preset: false,
            });
        }
    }
    const PRESETS: &[(&str, &str)] = &[
        ("微信", "com.tencent.xinwechat"),
        ("飞书", "com.electron.lark"),
        ("Slack", "com.tinyspeck.slackmacgap"),
        ("1Password", "com.1password"),
        ("Bitwarden", "com.bitwarden"),
        ("Cursor", "com.todesktop.230313mzl4w4u92"),
        ("Claude", "com.anthropic.claudefordesktop"),
        ("Antigravity", "com.google.antigravity"),
        ("Telegram", "ru.keepcoder.telegram"),
        ("备忘录", "com.apple.notes"),
    ];
    for &(label, matcher) in PRESETS {
        if !out
            .iter()
            .any(|item| item.matcher == matcher || item.name.eq_ignore_ascii_case(label))
        {
            out.push(crate::types::RunningHostApp {
                name: label.to_string(),
                bundle_id: matcher.to_string(),
                matcher: matcher.to_string(),
                is_preset: true,
            });
        }
    }
    out
}

#[tauri::command]
pub fn delete_history_entry(coord: CoordinatorState<'_>, id: String) -> Result<(), String> {
    coord.history().delete(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_history_entries(
    coord: CoordinatorState<'_>,
    ids: Vec<String>,
) -> Result<usize, String> {
    coord.history().delete_many(&ids).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_history_entries(
    coord: CoordinatorState<'_>,
    ids: Vec<String>,
    variant: String,
    target_path: String,
) -> Result<usize, String> {
    if ids.is_empty() {
        return Err("no history entries selected".into());
    }
    let variant = parse_history_export_variant(&variant)?;
    let sessions = coord.history().list().map_err(|e| e.to_string())?;
    let selected: Vec<_> = sessions
        .into_iter()
        .filter(|session| ids.iter().any(|id| id == &session.id))
        .collect();
    if selected.is_empty() {
        return Err("selected history entries were not found".into());
    }
    let content = format_history_export(&selected, variant);
    let path = std::path::Path::new(&target_path);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| format!("create export dir: {error}"))?;
    }
    std::fs::write(path, content).map_err(|error| format!("write export file: {error}"))?;
    Ok(selected.len())
}

#[tauri::command]
pub fn clear_history(coord: CoordinatorState<'_>) -> Result<(), String> {
    coord.history().clear().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_history_final_text(
    coord: CoordinatorState<'_>,
    id: String,
    final_text: String,
) -> Result<UpdateHistoryFinalTextResult, String> {
    coord
        .update_history_final_text(&id, &final_text)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn analyze_style_edit_diff(
    before: String,
    after: String,
    app_name: Option<String>,
) -> Vec<StyleEditLearningCandidate> {
    crate::style_diff_learner::analyze_user_edit_diff(&before, &after, app_name.as_deref())
}

#[tauri::command]
pub fn list_pending_style_learning(
    coord: CoordinatorState<'_>,
) -> Vec<crate::types::ObservedPostInsertEdit> {
    coord.list_pending_style_learning()
}

#[tauri::command]
pub fn dismiss_pending_style_learning(coord: CoordinatorState<'_>, id: String) -> bool {
    coord.dismiss_pending_style_learning(&id)
}

#[tauri::command]
pub fn clear_pending_style_learning(coord: CoordinatorState<'_>) {
    coord.clear_pending_style_learning();
}

#[tauri::command]
pub fn list_app_catalog() -> Vec<crate::types::AppCatalogCategory> {
    crate::app_catalog::builtin_app_catalog()
}

#[tauri::command]
pub fn insert_text(coord: CoordinatorState<'_>, text: String) -> Result<InsertStatus, String> {
    coord.insert_reusable_text(text)
}

#[tauri::command]
pub fn insert_snippet(coord: CoordinatorState<'_>, id: String) -> Result<InsertStatus, String> {
    coord.insert_snippet(id)
}

#[tauri::command]
pub fn confirm_pending_snippet(
    coord: CoordinatorState<'_>,
    id: String,
) -> Result<InsertStatus, String> {
    coord.confirm_pending_snippet(id)
}

#[tauri::command]
pub fn dismiss_pending_snippet(coord: CoordinatorState<'_>, id: String) -> Result<(), String> {
    coord.dismiss_pending_snippet(id)
}

#[tauri::command]
pub fn insert_history_entry(
    coord: CoordinatorState<'_>,
    id: String,
) -> Result<InsertStatus, String> {
    coord.insert_history_entry(id)
}

#[tauri::command]
pub fn paste_last_result(coord: CoordinatorState<'_>) -> Result<InsertStatus, String> {
    coord.paste_last_result()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryExportVariant {
    Raw,
    Agent,
    Both,
}

pub(super) fn parse_history_export_variant(value: &str) -> Result<HistoryExportVariant, String> {
    match value {
        "raw" => Ok(HistoryExportVariant::Raw),
        "agent" | "final" => Ok(HistoryExportVariant::Agent),
        "both" => Ok(HistoryExportVariant::Both),
        other => Err(format!("unknown history export variant: {other}")),
    }
}

pub(super) fn format_history_export(
    sessions: &[crate::types::DictationSession],
    variant: HistoryExportVariant,
) -> String {
    let mut out = String::new();
    out.push_str("# Stype History Export\n\n");
    out.push_str(&format!("Exported at: {}\n", Utc::now().to_rfc3339()));
    out.push_str(&format!("Entries: {}\n\n", sessions.len()));
    for (index, session) in sessions.iter().enumerate() {
        out.push_str(&format!("## {}. {}\n\n", index + 1, session.created_at));
        out.push_str(&format!("Mode: {:?}\n", session.mode));
        if let Some(style_pack) = session.style_pack.as_ref() {
            out.push_str(&format!("Style Pack: {}\n", style_pack.name));
            out.push_str(&format!("Style Pack ID: {}\n", style_pack.id));
        }
        if let Some(route) = session.scene_recognition_route.as_ref() {
            out.push_str(&format!(
                "Scene Recognition: {}\n",
                if route.applied {
                    "applied"
                } else {
                    "suggested"
                }
            ));
            out.push_str(&format!(
                "Scene Recognition Pack: {}\n",
                route.selected_style_pack_name
            ));
            out.push_str(&format!(
                "Scene Recognition Pack ID: {}\n",
                route.selected_style_pack_id
            ));
            out.push_str(&format!(
                "Scene Recognition Confidence: {}%\n",
                route.confidence
            ));
            if !route.reasons.is_empty() {
                out.push_str(&format!(
                    "Scene Recognition Reasons: {}\n",
                    route.reasons.join(" / ")
                ));
            }
        }
        if let Some(app_name) = session
            .app_name
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            out.push_str(&format!("App: {app_name}\n"));
        }
        out.push('\n');
        match variant {
            HistoryExportVariant::Raw => {
                out.push_str("### 原文\n\n");
                out.push_str(non_empty_history_text(&session.raw_transcript));
            }
            HistoryExportVariant::Agent => {
                out.push_str("### Agent 版本\n\n");
                out.push_str(non_empty_history_text(&session.final_text));
            }
            HistoryExportVariant::Both => {
                out.push_str("### 原文\n\n");
                out.push_str(non_empty_history_text(&session.raw_transcript));
                out.push_str("\n\n### Agent 版本\n\n");
                out.push_str(non_empty_history_text(&session.final_text));
            }
        }
        out.push_str("\n\n---\n\n");
    }
    out
}

pub(super) fn non_empty_history_text(text: &str) -> &str {
    if text.trim().is_empty() {
        "（空）"
    } else {
        text
    }
}

#[tauri::command]
pub async fn read_audio_recording(session_id: String) -> Result<Vec<u8>, String> {
    if !is_valid_session_id(&session_id) {
        return Err("invalid session id".into());
    }
    let path =
        crate::persistence::recording_path_for_session(&session_id).map_err(|e| e.to_string())?;
    if !path.exists() {
        return Err("recording not found".into());
    }
    tokio::fs::read(&path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "recording not found".into()
        } else {
            format!("read wav failed: {error}")
        }
    })
}

#[tauri::command]
pub fn has_audio_recording(session_id: String) -> bool {
    if !is_valid_session_id(&session_id) {
        return false;
    }
    crate::persistence::has_session_audio_recording(&session_id)
}

#[tauri::command]
pub async fn retranscribe_history_entry(
    coord: CoordinatorState<'_>,
    session_id: String,
) -> Result<DictationSession, String> {
    if !is_valid_session_id(&session_id) {
        return Err("invalid session id".into());
    }
    coord.retranscribe_history_entry(session_id).await
}

pub(super) fn is_valid_session_id(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    value.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

// ─────────────────────────── snippets ───────────────────────────

#[tauri::command]
pub fn list_snippets(coord: CoordinatorState<'_>) -> Result<Vec<Snippet>, String> {
    coord.snippets().list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_snippet(
    coord: CoordinatorState<'_>,
    name: String,
    trigger_phrases: Vec<String>,
    body: String,
    app_matchers: Vec<String>,
    requires_confirmation: bool,
) -> Result<Snippet, String> {
    coord
        .snippets()
        .create(
            name,
            trigger_phrases,
            body,
            app_matchers,
            requires_confirmation,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_snippet(coord: CoordinatorState<'_>, snippet: Snippet) -> Result<Snippet, String> {
    coord.snippets().save(snippet).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_snippet(coord: CoordinatorState<'_>, id: String) -> Result<(), String> {
    coord.snippets().remove(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_snippet_enabled(
    coord: CoordinatorState<'_>,
    id: String,
    enabled: bool,
) -> Result<Snippet, String> {
    coord
        .snippets()
        .set_enabled(&id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn match_snippet_trigger(
    coord: CoordinatorState<'_>,
    input: String,
    front_app: Option<String>,
) -> Result<Option<SnippetMatch>, String> {
    coord
        .snippets()
        .match_trigger(&input, front_app.as_deref())
        .map_err(|e| e.to_string())
}

// ─────────────────────────── style memory ───────────────────────────

#[tauri::command]
pub fn get_style_memory(coord: CoordinatorState<'_>) -> Result<StyleMemoryProfile, String> {
    coord.style_memory().get().map_err(|e| e.to_string())
}

/// 语音叮嘱 → LLM 整理成候选条目;只整理不落库,前端确认后经 save_style_memory /
/// add_correction_rule 写入。
#[tauri::command]
pub async fn organize_style_memory_instruction(
    coord: CoordinatorState<'_>,
    instruction: String,
) -> Result<Vec<crate::types::StyleMemoryCandidate>, String> {
    coord
        .organize_style_memory_instruction(instruction)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_style_memory(
    coord: CoordinatorState<'_>,
    profile: StyleMemoryProfile,
) -> Result<StyleMemoryProfile, String> {
    coord
        .style_memory()
        .save(profile)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_style_memory(coord: CoordinatorState<'_>) -> Result<StyleMemoryProfile, String> {
    coord.style_memory().clear().map_err(|e| e.to_string())
}

// ─────────────────────────── vocab ───────────────────────────

#[tauri::command]
pub fn list_vocab(coord: CoordinatorState<'_>) -> Result<Vec<DictionaryEntry>, String> {
    coord.vocab().list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_vocab(
    coord: CoordinatorState<'_>,
    phrase: String,
    note: Option<String>,
    pronunciation_aliases: Option<Vec<String>>,
    wrong_transcripts: Option<Vec<String>>,
    app_matchers: Option<Vec<String>>,
    priority: Option<TermPriority>,
) -> Result<DictionaryEntry, String> {
    let priority = priority.unwrap_or_default();
    validate_personal_term_priority(&phrase, &priority).map_err(|_| {
        "短中文词不建议设为高优先级，请改为普通优先级或使用更完整的词。".to_string()
    })?;
    coord
        .vocab()
        .add(
            phrase,
            note,
            pronunciation_aliases.unwrap_or_default(),
            wrong_transcripts.unwrap_or_default(),
            app_matchers.unwrap_or_default(),
            priority,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_vocab(coord: CoordinatorState<'_>, id: String) -> Result<(), String> {
    coord.vocab().remove(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_vocab_enabled(
    coord: CoordinatorState<'_>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    coord
        .vocab()
        .set_enabled(&id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_vocab_from_file(
    coord: CoordinatorState<'_>,
    path: String,
) -> Result<crate::types::VocabBatchImportResult, String> {
    let file_path = std::path::Path::new(&path);
    let bytes = std::fs::read(file_path).map_err(|e| format!("读取词库文件失败: {e}"))?;
    let hint = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path);
    let summary = stype_lexicon::parse_lexicon_bytes(hint, &bytes)
        .map_err(|e| format!("解析词库失败: {e}"))?;
    let incoming: Vec<crate::types::DictionaryEntry> = summary
        .items
        .into_iter()
        .map(|item| crate::types::DictionaryEntry {
            id: uuid::Uuid::new_v4().to_string(),
            phrase: item.phrase,
            note: item.note,
            enabled: true,
            hits: 0,
            created_at: chrono::Utc::now().to_rfc3339(),
            pronunciation_aliases: item.pronunciation_aliases,
            wrong_transcripts: Vec::new(),
            app_matchers: Vec::new(),
            priority: crate::types::TermPriority::Normal,
        })
        .collect();
    let (added_count, skipped_duplicates) = coord
        .vocab()
        .import_batch(incoming)
        .map_err(|e| e.to_string())?;
    Ok(crate::types::VocabBatchImportResult {
        detected_format: summary.detected_format,
        parsed_count: summary.parsed_count,
        added_count,
        skipped_duplicates,
    })
}

#[tauri::command]
pub fn export_vocab_to_file(
    coord: CoordinatorState<'_>,
    path: String,
    format: Option<String>,
) -> Result<usize, String> {
    let entries = coord.vocab().list().map_err(|e| e.to_string())?;
    let count = entries.len();
    let fmt = format.unwrap_or_else(|| "rime".into()).to_ascii_lowercase();
    let content = if fmt == "csv" {
        let mut csv = String::from("phrase,pronunciation_aliases,note\n");
        for entry in &entries {
            let aliases = entry.pronunciation_aliases.join(";");
            let note = entry.note.as_deref().unwrap_or_default().replace(',', " ");
            csv.push_str(&format!("{},{},{}\n", entry.phrase, aliases, note));
        }
        csv
    } else {
        let pairs: Vec<(String, Vec<String>)> = entries
            .into_iter()
            .map(|e| (e.phrase, e.pronunciation_aliases))
            .collect();
        stype_lexicon::export_rime_dict_yaml("stype_custom", &pairs)
    };
    std::fs::write(&path, content).map_err(|e| format!("导出词库失败: {e}"))?;
    Ok(count)
}

#[tauri::command]
pub fn scan_local_lexicon_sources() -> Vec<stype_lexicon::DiscoveredLexiconSource> {
    stype_lexicon::discover_local_lexicon_sources()
}

#[tauri::command]
pub fn import_discovered_lexicon_source(
    coord: CoordinatorState<'_>,
    source_id: String,
) -> Result<crate::types::VocabBatchImportResult, String> {
    let (detected_format, items) =
        stype_lexicon::load_discovered_lexicon_items(&source_id).map_err(|e| e.to_string())?;
    let parsed_count = items.len();
    let incoming: Vec<crate::types::DictionaryEntry> = items
        .into_iter()
        .map(|item| crate::types::DictionaryEntry {
            id: uuid::Uuid::new_v4().to_string(),
            phrase: item.phrase,
            note: item.note,
            enabled: true,
            hits: 0,
            created_at: chrono::Utc::now().to_rfc3339(),
            pronunciation_aliases: item.pronunciation_aliases,
            wrong_transcripts: Vec::new(),
            app_matchers: Vec::new(),
            priority: crate::types::TermPriority::Normal,
        })
        .collect();
    let (added_count, skipped_duplicates) = coord
        .vocab()
        .import_batch(incoming)
        .map_err(|e| e.to_string())?;
    Ok(crate::types::VocabBatchImportResult {
        detected_format,
        parsed_count,
        added_count,
        skipped_duplicates,
    })
}

#[tauri::command]
pub async fn capsule_apply_surgical_edit(coord: CoordinatorState<'_>) -> Result<String, String> {
    coord.capsule_apply_surgical_edit().await
}

#[tauri::command]
pub fn capsule_discard_surgical_edit(coord: CoordinatorState<'_>) {
    coord.capsule_discard_surgical_edit();
}

#[tauri::command]
pub async fn capsule_refine_surgical_edit(coord: CoordinatorState<'_>) -> Result<(), String> {
    coord.capsule_refine_surgical_edit().await
}

#[tauri::command]
pub async fn capsule_offline_rescue_retry(coord: CoordinatorState<'_>) -> Result<String, String> {
    coord.capsule_offline_rescue_retry().await
}

#[tauri::command]
pub fn capsule_revert_xray_to_raw(coord: CoordinatorState<'_>) -> Result<String, String> {
    coord.capsule_revert_xray_to_raw()
}

#[tauri::command]
pub fn capsule_accept_learned_edit(
    coord: CoordinatorState<'_>,
    edit_id: String,
) -> Result<String, String> {
    coord.capsule_accept_learned_edit(edit_id)
}

#[tauri::command]
pub fn compute_truth_lock_diff(
    raw_text: String,
    final_text: String,
    locked_terms: Option<Vec<String>>,
    is_translation: Option<bool>,
) -> stype_domain::TruthLockAuditResult {
    stype_intent::audit_truth_lock_and_diff(
        &raw_text,
        &final_text,
        &locked_terms.unwrap_or_default(),
        is_translation.unwrap_or(false),
    )
}

#[tauri::command]
pub async fn execute_inline_voice_command(
    coord: CoordinatorState<'_>,
    instruction: String,
    selected_text: Option<String>,
) -> Result<crate::types::InlineCommandExecutionResult, String> {
    coord
        .execute_inline_voice_command(instruction, selected_text)
        .await
}

#[tauri::command]
pub fn list_correction_rules(coord: CoordinatorState<'_>) -> Result<Vec<CorrectionRule>, String> {
    coord.correction_rules().list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_correction_rule(
    coord: CoordinatorState<'_>,
    pattern: String,
    replacement: String,
) -> Result<CorrectionRule, String> {
    coord
        .correction_rules()
        .add(pattern, replacement)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_correction_rule(coord: CoordinatorState<'_>, id: String) -> Result<(), String> {
    coord
        .correction_rules()
        .remove(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_correction_rule_enabled(
    coord: CoordinatorState<'_>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    coord
        .correction_rules()
        .set_enabled(&id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_vocab_presets() -> Result<VocabPresetStore, String> {
    crate::persistence::list_vocab_presets().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_vocab_presets(store: VocabPresetStore) -> Result<(), String> {
    crate::persistence::save_vocab_presets(&store).map_err(|e| e.to_string())
}

// ─────────────────────────── dictation lifecycle ───────────────────────────

#[tauri::command]
pub async fn start_dictation(coord: CoordinatorState<'_>) -> Result<(), String> {
    coord.start_dictation().await
}

#[tauri::command]
pub async fn stop_dictation(coord: CoordinatorState<'_>) -> Result<(), String> {
    coord.stop_dictation().await
}

#[tauri::command]
pub fn cancel_dictation(coord: CoordinatorState<'_>) {
    coord.cancel_dictation();
}

#[tauri::command]
pub async fn handle_window_hotkey_event(
    coord: CoordinatorState<'_>,
    event_type: String,
    key: String,
    code: String,
    repeat: bool,
) -> Result<(), String> {
    coord
        .handle_window_hotkey_event(event_type, key, code, repeat)
        .await
}

#[cfg(debug_assertions)]
#[tauri::command]
pub async fn inject_hotkey_click_for_dev(coord: CoordinatorState<'_>) -> Result<(), String> {
    coord.inject_hotkey_click_for_dev().await
}

#[tauri::command]
pub async fn repolish(
    coord: CoordinatorState<'_>,
    raw_text: String,
    mode: PolishMode,
) -> Result<String, String> {
    log::info!(
        "[style-pack] command repolish requested legacy_mode={:?} raw_chars={}",
        mode,
        raw_text.chars().count()
    );
    coord.repolish(raw_text, mode).await
}

#[tauri::command]
pub async fn repolish_with_style_pack(
    coord: CoordinatorState<'_>,
    raw_text: String,
    mode: PolishMode,
    style_pack_id: Option<String>,
    strategy: RepolishStrategy,
) -> Result<String, String> {
    log::info!(
        "[style-pack] command repolish_with_style_pack requested strategy={:?} legacy_mode={:?} style_pack_id={:?} raw_chars={}",
        strategy,
        mode,
        style_pack_id.as_deref(),
        raw_text.chars().count()
    );
    coord
        .repolish_with_style_pack(raw_text, mode, style_pack_id, strategy)
        .await
}

// ─────────────────────────── style packs ───────────────────────────

#[tauri::command]
pub fn list_style_packs(coord: CoordinatorState<'_>) -> Result<Vec<StylePack>, String> {
    let prefs = coord.prefs().get();
    coord
        .style_packs()
        .list_with_active(&prefs.active_style_pack_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_style_pack_from_template(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    template: StylePack,
) -> Result<StylePack, String> {
    log::info!(
        "[style-pack] command create_from_template name={} base_mode={:?}",
        template.name,
        template.base_mode
    );
    let created = coord
        .style_packs()
        .create_from_template(template)
        .map_err(|e| e.to_string())?;
    let prefs = coord.prefs().get();
    let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    Ok(created)
}

#[tauri::command]
pub fn save_style_pack(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    style_pack: StylePack,
) -> Result<StylePack, String> {
    log::info!(
        "[style-pack] command save id={} kind={:?} base_mode={:?}",
        style_pack.id,
        style_pack.kind,
        style_pack.base_mode
    );
    let saved = coord
        .style_packs()
        .upsert(style_pack)
        .map_err(|e| e.to_string())?;
    if saved.kind == StylePackKind::Builtin {
        let prefs = coord.prefs().get();
        let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    }
    Ok(saved)
}

#[tauri::command]
pub fn preview_style_pack_runtime(
    coord: CoordinatorState<'_>,
    style_pack: StylePack,
) -> Result<StylePackRuntimeDiagnostics, String> {
    log::info!(
        "[style-pack] command preview_runtime id={} base_mode={:?} prompt_chars={}",
        style_pack.id,
        style_pack.base_mode,
        style_pack.prompt.chars().count()
    );
    Ok(coord.preview_style_pack_runtime(&style_pack))
}

#[tauri::command]
pub fn set_active_style_pack(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    id: String,
) -> Result<StylePack, String> {
    activate_style_pack_by_id(&coord, &app, &id)
}

#[tauri::command]
pub fn set_style_pack_enabled(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<Vec<StylePack>, String> {
    log::info!(
        "[style-pack] command set_enabled requested id={} enabled={}",
        id,
        enabled
    );
    coord
        .style_packs()
        .set_enabled(&id, enabled)
        .map_err(|e| e.to_string())?;
    let mut prefs = coord.prefs().get();
    if !enabled && prefs.active_style_pack_id == id {
        prefs.active_style_pack_id = default_active_style_pack_id();
    }
    let prefs = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    coord
        .style_packs()
        .list_with_active(&prefs.active_style_pack_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reset_builtin_style_pack(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    id: String,
) -> Result<StylePack, String> {
    log::info!("[style-pack] command reset_builtin requested id={id}");
    let saved = coord
        .style_packs()
        .reset_builtin(&id)
        .map_err(|e| e.to_string())?;
    let prefs = coord.prefs().get();
    let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    Ok(saved)
}

#[tauri::command]
pub fn delete_style_pack(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    id: String,
) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    log::info!("[style-pack] command delete requested id={id}");
    let removed = coord.style_packs().remove(&id).map_err(|e| e.to_string())?;
    if removed.kind == StylePackKind::Builtin
        && !prefs
            .removed_builtin_style_pack_ids
            .iter()
            .any(|removed_id| removed_id == &id)
    {
        prefs.removed_builtin_style_pack_ids.push(id.clone());
    }
    if prefs.active_style_pack_id == id {
        prefs.active_style_pack_id.clear();
    }
    let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    Ok(())
}

#[tauri::command]
pub fn restore_default_builtin_style_packs(
    coord: CoordinatorState<'_>,
    app: AppHandle,
) -> Result<usize, String> {
    log::info!("[style-pack] command restore default builtins requested");
    let restored = coord
        .style_packs()
        .restore_default_builtins()
        .map_err(|e| e.to_string())?;
    let mut prefs = coord.prefs().get();
    prefs.removed_builtin_style_pack_ids.clear();
    let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    Ok(restored.len())
}

#[tauri::command]
pub fn import_style_pack_from_zip(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    zip_path: String,
) -> Result<StylePack, String> {
    log::info!("[style-pack] command import requested zip_path={zip_path}");
    let imported = coord
        .style_packs()
        .import_from_zip_archive(std::path::Path::new(&zip_path))
        .map_err(|e| e.to_string())?;
    if let Some(rule) = imported.scene_rule {
        let rule = normalize_scene_recognition_rule(rule)?;
        let prefs = coord
            .prefs()
            .update(|prefs| {
                upsert_scene_recognition_rule_in_prefs(prefs, rule);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        emit_prefs_changed(&app, &prefs);
    }
    Ok(imported.pack)
}

#[tauri::command]
pub fn export_style_pack_to_zip(
    coord: CoordinatorState<'_>,
    id: String,
    target_path: String,
) -> Result<String, String> {
    log::info!(
        "[style-pack] command export requested id={} target_path={}",
        id,
        target_path
    );
    let scene_rule = coord
        .prefs()
        .get()
        .scene_recognition
        .rules
        .into_iter()
        .find(|rule| rule.style_pack_id == id);
    coord
        .style_packs()
        .export_to_zip_with_scene_rule(&id, std::path::Path::new(&target_path), scene_rule)
        .map_err(|e| e.to_string())?;
    Ok(target_path)
}

// ─────────────────────────── style toggles (compat) ───────────────────────────

#[tauri::command]
pub fn set_default_polish_mode(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    mode: PolishMode,
) -> Result<(), String> {
    activate_builtin_style_mode(&coord, &app, mode)
}

#[tauri::command]
pub fn set_style_enabled(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    mode: PolishMode,
    enabled: bool,
) -> Result<(), String> {
    let pack_id = builtin_style_pack_id(mode).to_string();
    log::info!(
        "[style-pack] compat set_style_enabled mode={:?} pack_id={} enabled={}",
        mode,
        pack_id,
        enabled
    );
    coord
        .style_packs()
        .set_enabled(&pack_id, enabled)
        .map_err(|e| e.to_string())?;
    let mut prefs = coord.prefs().get();
    if !enabled && prefs.active_style_pack_id == pack_id {
        prefs.active_style_pack_id = default_active_style_pack_id();
    }
    let _ = sync_style_pack_prefs_and_persist(&*coord, &app, prefs)?;
    Ok(())
}

// ─────────────────────────── 系统权限 ───────────────────────────

#[tauri::command]
pub fn check_accessibility_permission() -> PermissionStatus {
    permissions::check_accessibility()
}

#[tauri::command]
pub fn request_accessibility_permission() -> PermissionStatus {
    permissions::request_accessibility()
}

#[tauri::command]
pub fn check_microphone_permission() -> PermissionStatus {
    permissions::check_microphone()
}

#[tauri::command]
pub fn request_microphone_permission(app: AppHandle) -> PermissionStatus {
    crate::request_microphone_from_foreground(&app)
}

/// 跳到 macOS 系统设置的指定隐私面板。pane: "accessibility" | "microphone".
#[tauri::command]
pub fn open_system_settings(pane: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let url = match pane.as_str() {
            "accessibility" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            "microphone" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            }
            _ => "x-apple.systempreferences:com.apple.preference.security?Privacy",
        };
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "windows")]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        fn wide_null(value: &str) -> Vec<u16> {
            value.encode_utf16().chain(std::iter::once(0)).collect()
        }

        let uri = match pane.as_str() {
            "microphone" => "ms-settings:privacy-microphone",
            "sound" => "ms-settings:sound",
            "accessibility" => "ms-settings:easeofaccess",
            _ => "ms-settings:",
        };

        let operation = wide_null("open");
        let target = wide_null(uri);
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(operation.as_ptr()),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };

        if result.0 as isize <= 32 {
            Err(format!("ShellExecuteW failed: {}", result.0 as isize))
        } else {
            Ok(())
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = pane;
        Err("open_system_settings is only supported on macOS and Windows".to_string())
    }
}

#[tauri::command]
pub fn reveal_stype_app_in_finder() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let app_path = exe
            .ancestors()
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            .ok_or_else(|| format!("未找到 .app bundle: {}", exe.display()))?;
        std::process::Command::new("open")
            .arg("-R")
            .arg(app_path)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", exe.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe
            .parent()
            .ok_or_else(|| format!("未找到应用目录: {}", exe.display()))?;
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// 触发 macOS 系统弹"是否允许 OpenLess 访问麦克风"对话框。
/// 与 Swift `MicrophonePermission.request()` 同语义：只信系统权限回调，
/// 不用 cpal stream 成功与否伪造授权状态。
#[tauri::command]
pub fn trigger_microphone_prompt(app: AppHandle) -> Result<(), String> {
    let status = crate::request_microphone_from_foreground(&app);
    if matches!(
        status,
        PermissionStatus::Granted | PermissionStatus::NotApplicable
    ) {
        Ok(())
    } else {
        Err(format!("microphone permission is {status:?}"))
    }
}
