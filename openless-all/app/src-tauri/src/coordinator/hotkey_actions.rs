use super::*;

pub(super) fn handle_action_hotkey_pressed(inner: &Arc<Inner>, kind: ActionHotkeyKind) {
    match kind {
        ActionHotkeyKind::SwitchStyle => switch_to_previous_style(inner),
        ActionHotkeyKind::OpenApp => {
            if let Some(app) = inner.app.lock().clone() {
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    crate::show_main_window(&app_for_main);
                });
            }
        }
        ActionHotkeyKind::SceneRecognition => cycle_scene_recognition_mode(inner),
        ActionHotkeyKind::OutputLengthLevel(level) => {
            set_output_length_override_level(inner, level)
        }
        ActionHotkeyKind::PasteLastResult => {
            if let Err(err) = paste_last_result_from_hotkey(inner) {
                log::warn!("[coord] paste last result hotkey failed: {err}");
            }
        }
        ActionHotkeyKind::AcceptSceneSuggestion => {
            let inner = Arc::clone(inner);
            async_runtime::spawn(async move {
                if let Err(err) = accept_latest_scene_suggestion_from_hotkey(&inner).await {
                    log::warn!("[coord] accept scene suggestion hotkey failed: {err}");
                    emit_capsule(&inner, CapsuleState::Error, 0.0, 0, Some(err), None);
                    schedule_capsule_idle(&inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                }
            });
        }
        ActionHotkeyKind::ReadAloud => {
            // toggle 语义:读中再按=停;否则取词(选区→hover→OCR)开读。
            if crate::speech::is_reading() {
                crate::speech::stop_reading();
            } else {
                let inner = Arc::clone(inner);
                async_runtime::spawn(async move {
                    let selection = tokio::task::spawn_blocking(|| {
                        crate::selection::capture_selection()
                            .or_else(crate::selection::capture_text_under_mouse)
                    })
                    .await
                    .ok()
                    .flatten();
                    let Some(sel) = selection else {
                        log::info!("[coord] read-aloud: no text captured");
                        return;
                    };
                    let prefs = inner.prefs.get();
                    crate::speech::start_reading(
                        sel.text,
                        &prefs.tts_provider,
                        &prefs.tts_voice,
                        prefs.tts_speed,
                    )
                    .await;
                });
            }
        }
        ActionHotkeyKind::RawMode => {
            if let Err(err) = restore_latest_raw_from_hotkey(inner) {
                log::warn!("[coord] raw mode hotkey failed: {err}");
                emit_capsule(inner, CapsuleState::Error, 0.0, 0, Some(err), None);
                schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
            }
        }
        ActionHotkeyKind::AiCommand => {
            let inner = Arc::clone(inner);
            async_runtime::spawn(async move {
                let (phase, current_sid) = {
                    let st = inner.state.lock();
                    (st.phase, st.session_id)
                };
                match phase {
                    SessionPhase::Idle => {
                        *inner.ai_command_hotkey_pressed_at.lock() = Some(std::time::Instant::now());
                        inner.command_modifier_pending.store(true, Ordering::SeqCst);
                        log::info!("[coord] ✦ AI Command hotkey pressed (Idle -> begin_session)");
                        let _ = super::dictation::begin_session(&inner).await;
                    }
                    SessionPhase::Starting | SessionPhase::Listening => {
                        if !inner.command_modifier_seen.load(Ordering::SeqCst) {
                            let mut st = inner.state.lock();
                            st.pending_stop = false;
                            drop(st);
                            *inner.ai_command_hotkey_pressed_at.lock() =
                                Some(std::time::Instant::now());
                            inner.command_modifier_seen.store(true, Ordering::SeqCst);
                            inner.hold_gesture_active.store(false, Ordering::SeqCst);
                            super::dictation::backfill_selection_for_command_mode(
                                &inner,
                                current_sid,
                            );
                            log::info!(
                                "[coord] ✦ AI Command hotkey elevated active session {current_sid}"
                            );
                            super::refresh_active_capsule_snapshot(&inner);
                        } else {
                            *inner.ai_command_hotkey_pressed_at.lock() = None;
                            log::info!(
                                "[coord] ✦ AI Command hotkey pressed again -> executing command"
                            );
                            if phase == SessionPhase::Listening {
                                let _ = super::dictation::end_session(&inner).await;
                            } else {
                                super::dictation::request_stop_during_starting(
                                    &inner,
                                    "ai command stop edge",
                                );
                            }
                        }
                    }
                    _ => {}
                }
            });
        }
        // 截图两键:冻屏/截屏放独立线程,不占 async 运行时。
        // 区域截图 = 冻屏蒙层(微信式):整屏瞬间冻结 → 蒙层上原位拖选 →
        // 就地标注 → 双击/Enter 确认才裁剪进剪贴板,Esc 放弃。
        ActionHotkeyKind::ScreenshotArea => {
            let inner = Arc::clone(inner);
            let _ = std::thread::Builder::new()
                .name("openless-shot-area".into())
                .spawn(move || {
                    let Some(path) = crate::screenshot::capture_screen_to_file() else {
                        return; // 冻屏失败(权限)已记日志
                    };
                    let app = inner.app.lock().clone();
                    let Some(app) = app else {
                        log::warn!("[shot] AppHandle 未 bind,无法打开标注窗");
                        return;
                    };
                    let path_str = path.to_string_lossy().to_string();
                    let app_for_main = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        crate::show_annotate_window(&app_for_main, &path_str);
                    });
                });
        }
        ActionHotkeyKind::ScreenshotFull => {
            let save_dir = inner.prefs.get().screenshot_save_dir;
            let _ = std::thread::Builder::new()
                .name("openless-shot-full".into())
                .spawn(move || crate::screenshot::capture_full_to_clipboard(&save_dir));
        }
    }
}

pub(super) fn handle_action_hotkey_released(inner: &Arc<Inner>, kind: ActionHotkeyKind) {
    if kind != ActionHotkeyKind::AiCommand {
        return;
    }
    let Some(pressed_at) = inner.ai_command_hotkey_pressed_at.lock().take() else {
        return;
    };
    // 独立 ✦ AI 指令键同时兼容「轻点免提」与「长按 (≥280ms) 松手即执行」两种肌肉记忆。
    if pressed_at.elapsed() < std::time::Duration::from_millis(280) {
        return;
    }
    let inner = Arc::clone(inner);
    async_runtime::spawn(async move {
        let phase = inner.state.lock().phase;
        log::info!("[coord] ✦ AI Command hotkey hold-release -> executing command (phase={phase:?})");
        match phase {
            SessionPhase::Listening => {
                let _ = super::dictation::end_session(&inner).await;
            }
            SessionPhase::Starting => {
                super::dictation::request_stop_during_starting(
                    &inner,
                    "ai command hold release edge",
                );
            }
            _ => {}
        }
    });
}

pub(super) fn paste_last_result_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
    let status = insert_reusable_text(inner, &latest_reusable_history_text(inner)?)?;
    log::info!("[coord] paste last result hotkey status={status:?}");
    Ok(())
}

pub(super) async fn accept_latest_scene_suggestion_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
    if inner.capsule_morph.lock().pending_surgical.is_some() {
        let coord = crate::coordinator::Coordinator {
            inner: Arc::clone(inner),
        };
        let _ = coord.capsule_apply_surgical_edit().await?;
        log::info!("[coord] Opt+Enter confirmed pending AI morph sheet");
        return Ok(());
    }
    let source = latest_scene_suggestion_session(inner)?;
    let route = source
        .scene_recognition_route
        .clone()
        .ok_or_else(|| "没有可采纳的专家包建议".to_string())?;
    let pack = activate_style_pack_for_hotkey(inner, &route.selected_style_pack_id)?;
    let mut accepted_route = route;
    accepted_route.applied = true;
    accepted_route.suggested = false;
    accepted_route.reasons.push("用户通过快捷键采纳建议".into());
    let status = rewrite_history_session_with_pack(
        inner,
        source,
        pack,
        Some(accepted_route),
        RewriteFocusPolicy::CurrentFocus,
    )
    .await?;
    log::info!("[coord] accept scene suggestion hotkey status={status:?}");
    Ok(())
}

pub(super) fn restore_latest_raw_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
    let source = latest_raw_restorable_session(inner)?;
    let pack = activate_style_pack_for_hotkey(inner, BUILTIN_STYLE_PACK_RAW_ID)?;
    let corrected = corrected_manual_rewrite_input(inner, &source);
    let started_at = std::time::Instant::now();
    let final_text = finalize_polished_text(
        corrected.text,
        false,
        false,
        PolishMode::Raw,
        &None,
        inner.prefs.get().chinese_script_preference,
        &corrected.correction_rules,
        false,
    );
    let status = insert_reusable_text(inner, &final_text)?;
    append_manual_rewrite_history(
        inner,
        &source,
        &pack,
        final_text,
        status,
        corrected.personal_term_correction_count,
        corrected.personal_term_corrections,
        None,
        started_at,
    );
    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        0,
        Some("已切回原文模式".into()),
        None,
    );
    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
    log::info!("[coord] raw mode hotkey status={status:?}");
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum RewriteFocusPolicy {
    CurrentFocus,
    RestoreOriginal(Option<usize>),
}

pub(super) fn source_front_app_label(source: &DictationSession) -> Option<String> {
    match (
        source
            .app_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        source
            .app_bundle_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        (Some(name), Some(bundle_id)) => Some(format!("{name} ({bundle_id})")),
        (Some(name), None) => Some(name.to_string()),
        (None, Some(bundle_id)) => Some(bundle_id.to_string()),
        (None, None) => None,
    }
}

pub(super) async fn rewrite_history_session_with_pack(
    inner: &Arc<Inner>,
    source: DictationSession,
    pack: StylePack,
    scene_route: Option<crate::types::SceneRecognitionRouteSnapshot>,
    focus_policy: RewriteFocusPolicy,
) -> Result<InsertStatus, String> {
    let started_at = std::time::Instant::now();
    emit_capsule(
        inner,
        CapsuleState::Polishing,
        0.0,
        0,
        Some(format!("正在用「{}」重写", pack.name)),
        None,
    );
    let corrected = corrected_manual_rewrite_input(inner, &source);
    let prefs = inner.prefs.get();
    let hotwords = enabled_phrases(inner);
    let style_system_prompt = crate::types::style_pack_runtime_prompt(&pack);
    let raw_uses_llm = pack.base_mode == PolishMode::Raw && raw_style_pack_uses_llm(&pack);
    let front_app = source_front_app_label(&source).or_else(capture_frontmost_app);
    let (polished, polish_error) = polish_or_passthrough(
        &RawTranscript {
            text: corrected.text,
            duration_ms: source.duration_ms.unwrap_or(0),
            asr_first_partial_ms: None,
        },
        pack.base_mode,
        &hotwords,
        &style_system_prompt,
        &prefs.working_languages,
        prefs.chinese_script_preference,
        prefs.output_language_preference,
        prefs.llm_thinking_enabled,
        front_app.as_deref(),
        &[],
    )
    .await;
    let mut final_text = polished;
    let mut personal_term_correction_count = corrected.personal_term_correction_count;
    let mut personal_term_corrections = corrected.personal_term_corrections;
    if let Ok(vocab_entries) = inner.vocab.list() {
        let (app_name, app_bundle_id) = split_front_app_label(front_app.as_deref());
        let (personal_text, final_personal_corrections) = apply_personal_term_corrections_to_text(
            &final_text,
            &vocab_entries,
            app_name.as_deref(),
            app_bundle_id.as_deref(),
        );
        if personal_text != final_text {
            personal_term_correction_count += final_personal_corrections.len();
            personal_term_corrections.extend(final_personal_corrections);
            final_text = personal_text;
        }
    }
    final_text = finalize_polished_text(
        final_text,
        false,
        raw_uses_llm,
        pack.base_mode,
        &polish_error,
        prefs.chinese_script_preference,
        &corrected.correction_rules,
        false,
    );
    let focus_ready_for_paste = match focus_policy {
        RewriteFocusPolicy::CurrentFocus => true,
        RewriteFocusPolicy::RestoreOriginal(target) => restore_focus_target_if_possible(target),
    };
    let status = if focus_ready_for_paste {
        insert_reusable_text(inner, &final_text)?
    } else if prefs.allow_non_tsf_insertion_fallback {
        inner.live_clipboard.lock().note_self_clipboard_write(&final_text);
        inner.inserter.copy_fallback(&final_text)
    } else {
        InsertStatus::Failed
    };
    append_manual_rewrite_history(
        inner,
        &source,
        &pack,
        final_text,
        status,
        personal_term_correction_count,
        personal_term_corrections,
        scene_route,
        started_at,
    );
    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        Some(format!("已切入「{}」", pack.name)),
        None,
    );
    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
    Ok(status)
}

#[derive(Debug)]
pub(super) struct CorrectedManualRewriteInput {
    text: String,
    correction_rules: Vec<crate::types::CorrectionRule>,
    personal_term_correction_count: usize,
    personal_term_corrections: Vec<crate::types::PersonalTermCorrection>,
}

pub(super) fn corrected_manual_rewrite_input(
    inner: &Arc<Inner>,
    source: &DictationSession,
) -> CorrectedManualRewriteInput {
    let (front_app_name, front_app_bundle_id) = source_recorded_app_context(source)
        .unwrap_or_else(|| split_front_app_label(capture_frontmost_app().as_deref()));
    let vocab_entries = inner.vocab.list().unwrap_or_else(|e| {
        log::warn!(
            "[coord] manual rewrite load vocab failed: {e}; continue without personal terms"
        );
        Vec::new()
    });
    let correction_rules = inner.correction_rules.list().unwrap_or_else(|e| {
        log::warn!(
            "[coord] manual rewrite load correction rules failed: {e}; continue without correction"
        );
        Vec::new()
    });
    let (mut text, personal_term_corrections) = apply_personal_term_corrections_to_text(
        &source.raw_transcript,
        &vocab_entries,
        front_app_name.as_deref(),
        front_app_bundle_id.as_deref(),
    );
    if !correction_rules.is_empty() {
        text = crate::correction::apply_correction_rules(&text, &correction_rules);
    }
    CorrectedManualRewriteInput {
        text,
        correction_rules,
        personal_term_correction_count: personal_term_corrections.len(),
        personal_term_corrections,
    }
}

pub(super) fn append_manual_rewrite_history(
    inner: &Arc<Inner>,
    source: &DictationSession,
    pack: &StylePack,
    final_text: String,
    status: InsertStatus,
    personal_term_correction_count: usize,
    personal_term_corrections: Vec<crate::types::PersonalTermCorrection>,
    scene_recognition_route: Option<crate::types::SceneRecognitionRouteSnapshot>,
    started_at: std::time::Instant,
) {
    let (front_app_name, front_app_bundle_id) = source_recorded_app_context(source)
        .unwrap_or_else(|| split_front_app_label(capture_frontmost_app().as_deref()));
    let total_hits = match inner.vocab.record_hits(&final_text) {
        Ok(n) => n,
        Err(e) => {
            log::warn!("[coord] manual rewrite record vocab hits failed: {e}");
            0
        }
    };
    if total_hits > 0 {
        if let Some(app) = inner.app.lock().clone() {
            let _ = app.emit("vocab:updated", total_hits);
        }
    }
    let history_session_id = Uuid::new_v4().to_string();
    let history_created_at = Utc::now().to_rfc3339();
    let elapsed_ms = started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    let latency = DictationLatency {
        insert_done_ms: Some(elapsed_ms),
        total_ms: Some(elapsed_ms),
        ..DictationLatency::default()
    };
    let context_usage = ContextUsageSnapshot {
        used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
        used_personal_terms: personal_term_correction_count > 0,
        used_style_pack: pack.base_mode != PolishMode::Raw || raw_style_pack_uses_llm(pack),
        used_scene_recognition: scene_recognition_route.is_some(),
        ..ContextUsageSnapshot::default()
    };
    let context_evidence = ContextEvidenceSnapshot {
        matched_term_count: total_hits.min(u64::from(u32::MAX)) as u32,
        applied_correction_count: personal_term_correction_count.min(u32::MAX as usize) as u32,
        ..ContextEvidenceSnapshot::default()
    };
    let style_pack_snapshot = StylePackSessionSnapshot::from_pack(pack);
    let session = DictationSession {
        id: history_session_id.clone(),
        created_at: history_created_at.clone(),
        raw_transcript: source.raw_transcript.clone(),
        final_text: final_text.clone(),
        mode: pack.base_mode,
        app_bundle_id: front_app_bundle_id.clone(),
        app_name: front_app_name.clone(),
        window_title: None,
        app_profile_id: source.app_profile_id.clone(),
        app_profile_label: source.app_profile_label.clone(),
        insert_status: status,
        error_code: None,
        duration_ms: source.duration_ms,
        dictionary_entry_count: Some(total_hits.min(u64::from(u32::MAX)) as u32),
        latency: Some(latency.clone()),
        style_pack: Some(style_pack_snapshot.clone()),
        style_pack_format_validation: None,
        context_usage: context_usage.clone(),
        context_evidence: context_evidence.clone(),
        scene_recognition_route: scene_recognition_route.clone(),
        personal_term_correction_count,
        personal_term_corrections,
    };
    if let Err(e) = inner
        .history
        .append_with_retention(session, inner.prefs.get().history_retention_days)
    {
        log::error!("[coord] manual rewrite history append failed: {e}");
    }
    emit_result_card(
        inner,
        DictationResultCardPayload {
            session_id: history_session_id,
            created_at: history_created_at,
            final_text_preview: preview_text(&final_text, 120),
            style_pack: Some(style_pack_snapshot),
            style_pack_format_validation: None,
            app_name: front_app_name,
            app_bundle_id: front_app_bundle_id,
            insert_status: status,
            error_code: None,
            latency: Some(latency),
            personal_term_correction_count,
            context_usage,
            context_evidence,
            scene_recognition_route,
        },
    );
}

pub(super) fn source_recorded_app_context(
    source: &DictationSession,
) -> Option<(Option<String>, Option<String>)> {
    let app_name = source
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let app_bundle_id = source
        .app_bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if app_name.is_some() || app_bundle_id.is_some() {
        Some((app_name, app_bundle_id))
    } else {
        None
    }
}

pub(super) fn activate_style_pack_for_hotkey(inner: &Arc<Inner>, id: &str) -> Result<StylePack, String> {
    let pack = inner.style_packs.get(id).map_err(|e| e.to_string())?;
    if !pack.enabled {
        inner
            .style_packs
            .set_enabled(id, true)
            .map_err(|e| e.to_string())?;
    }
    let mut prefs = inner.prefs.get();
    prefs.active_style_pack_id = id.to_string();
    crate::types::remember_recent_style_pack_id(&mut prefs, id);
    let packs = inner.style_packs.list().map_err(|e| e.to_string())?;
    sync_style_pack_preferences(&mut prefs, &packs);
    inner.prefs.set(prefs.clone()).map_err(|e| e.to_string())?;
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit("prefs:changed", &prefs);
        let _ = app.emit_to("main", "prefs:changed", &prefs);
        let app_for_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = crate::refresh_tray_microphone_menu(&app_for_main) {
                log::warn!("[tray] refresh style menu after hotkey activation failed: {err}");
            }
        });
    }
    inner.style_packs.get(id).map_err(|e| e.to_string())
}

pub(super) struct PendingSnippetFallbackPlan {
    source: DictationSession,
    pack: StylePack,
    scene_route: Option<SceneRecognitionRouteSnapshot>,
}

pub(super) async fn resume_pending_snippet_fallback(
    inner: &Arc<Inner>,
    pending: PendingSnippetConfirmation,
) -> Result<(), String> {
    let plan = pending_snippet_fallback_plan(inner, &pending);
    if let Some(route) = plan.scene_route.as_ref() {
        emit_scene_recognition_notice(inner, route);
    }
    let pack_name = plan.pack.name.clone();
    let status = rewrite_history_session_with_pack(
        inner,
        plan.source,
        plan.pack,
        plan.scene_route,
        RewriteFocusPolicy::RestoreOriginal(pending.focus_target),
    )
    .await?;
    log::info!("[snippets] dismissed pending snippet; resumed normal fallback with pack={pack_name} status={status:?}");
    Ok(())
}

pub(super) fn pending_snippet_fallback_plan(
    inner: &Arc<Inner>,
    pending: &PendingSnippetConfirmation,
) -> PendingSnippetFallbackPlan {
    let prefs = inner.prefs.get();
    let base_pack = pending_snippet_base_pack(inner, &prefs, pending);
    let source = pending_snippet_source_session(inner, pending);
    let mut enabled_style_packs = Vec::new();
    let scene_route = if prefs.scene_recognition.global_mode != SceneRecognitionMode::Off {
        enabled_style_packs = match inner.style_packs.list() {
            Ok(packs) => packs.into_iter().filter(|pack| pack.enabled).collect(),
            Err(error) => {
                log::warn!("[snippets] fallback style pack list unavailable: {error}");
                vec![base_pack.clone()]
            }
        };
        let route_text = pending_snippet_route_text(inner, pending);
        let front_app = source_front_app_label(&source);
        crate::scene_recognition::route_scene_recognition(
            crate::scene_recognition::SceneRecognitionInput {
                prefs: &prefs.scene_recognition,
                base_style_pack_id: &base_pack.id,
                raw_text: &route_text,
                front_app: front_app.as_deref(),
                app_profile_id: Some(pending.app_profile_id.as_str()),
                enabled_packs: &enabled_style_packs,
            },
        )
    } else {
        None
    };
    let pack =
        pending_snippet_selected_pack(&base_pack, &enabled_style_packs, scene_route.as_ref());
    PendingSnippetFallbackPlan {
        source,
        pack,
        scene_route,
    }
}

pub(super) fn pending_snippet_base_pack(
    inner: &Arc<Inner>,
    prefs: &crate::types::UserPreferences,
    pending: &PendingSnippetConfirmation,
) -> StylePack {
    inner
        .style_packs
        .get(&pending.base_style_pack_id)
        .ok()
        .filter(|pack| pack.enabled)
        .or_else(|| {
            inner
                .style_packs
                .get_or_default_active(&prefs.active_style_pack_id)
                .ok()
        })
        .unwrap_or_else(|| crate::types::builtin_style_pack_for_mode(PolishMode::Light))
}

pub(super) fn pending_snippet_route_text(inner: &Arc<Inner>, pending: &PendingSnippetConfirmation) -> String {
    let vocab_entries = inner.vocab.list().unwrap_or_else(|error| {
        log::warn!("[snippets] fallback load vocab failed: {error}; route on raw transcript");
        Vec::new()
    });
    let (mut text, _) = apply_personal_term_corrections_to_text(
        &pending.raw_transcript,
        &vocab_entries,
        pending.front_app_name.as_deref(),
        pending.front_app_bundle_id.as_deref(),
    );
    let correction_rules = inner.correction_rules.list().unwrap_or_else(|error| {
        log::warn!(
            "[snippets] fallback load correction rules failed: {error}; route without rules"
        );
        Vec::new()
    });
    if !correction_rules.is_empty() {
        text = crate::correction::apply_correction_rules(&text, &correction_rules);
    }
    text
}

pub(super) fn pending_snippet_selected_pack(
    base_pack: &StylePack,
    enabled_style_packs: &[StylePack],
    scene_route: Option<&SceneRecognitionRouteSnapshot>,
) -> StylePack {
    scene_route
        .filter(|route| route.applied)
        .and_then(|route| {
            enabled_style_packs
                .iter()
                .find(|pack| pack.id == route.selected_style_pack_id)
                .cloned()
        })
        .unwrap_or_else(|| base_pack.clone())
}

pub(super) fn pending_snippet_source_session(
    inner: &Arc<Inner>,
    pending: &PendingSnippetConfirmation,
) -> DictationSession {
    DictationSession {
        id: Uuid::new_v4().to_string(),
        created_at: Utc::now().to_rfc3339(),
        raw_transcript: pending.raw_transcript.clone(),
        final_text: pending.raw_transcript.clone(),
        mode: pending.mode,
        app_bundle_id: pending.front_app_bundle_id.clone(),
        app_name: pending.front_app_name.clone(),
        window_title: None,
        app_profile_id: Some(pending.app_profile_id.clone()),
        app_profile_label: Some(pending.app_profile_label.clone()),
        insert_status: InsertStatus::Inserted,
        error_code: None,
        duration_ms: Some(pending.duration_ms),
        dictionary_entry_count: None,
        latency: None,
        style_pack: style_pack_snapshot_for_id(inner, &pending.base_style_pack_id)
            .or_else(|| active_style_pack_snapshot(inner)),
        style_pack_format_validation: None,
        context_usage: ContextUsageSnapshot {
            used_app_context: pending.front_app_name.is_some()
                || pending.front_app_bundle_id.is_some(),
            used_personal_terms: pending.personal_term_correction_count > 0,
            ..ContextUsageSnapshot::default()
        },
        context_evidence: ContextEvidenceSnapshot {
            applied_correction_count: pending
                .personal_term_correction_count
                .min(u32::MAX as usize) as u32,
            ..ContextEvidenceSnapshot::default()
        },
        scene_recognition_route: None,
        personal_term_correction_count: pending.personal_term_correction_count,
        personal_term_corrections: pending.personal_term_corrections.clone(),
    }
}

pub(super) fn style_pack_snapshot_for_id(inner: &Arc<Inner>, id: &str) -> Option<StylePackSessionSnapshot> {
    inner
        .style_packs
        .get(id)
        .ok()
        .map(|pack| StylePackSessionSnapshot::from_pack(&pack))
}

pub(super) fn latest_scene_suggestion_session(inner: &Arc<Inner>) -> Result<DictationSession, String> {
    let latest = inner
        .history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "没有最近听写记录".to_string())?;
    let route = latest
        .scene_recognition_route
        .as_ref()
        .ok_or_else(|| "最近一次听写没有专家包建议".to_string())?;
    if !route.suggested || route.applied {
        return Err("最近一次听写没有待采纳的专家包建议".into());
    }
    if route.selected_style_pack_id.trim().is_empty() || latest.raw_transcript.trim().is_empty() {
        return Err("最近一次专家包建议不可用".into());
    }
    Ok(latest)
}

pub(super) fn latest_raw_restorable_session(inner: &Arc<Inner>) -> Result<DictationSession, String> {
    inner
        .history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|session| {
            !matches!(session.insert_status, InsertStatus::Failed)
                && !session.raw_transcript.trim().is_empty()
        })
        .ok_or_else(|| "没有可还原的最近原文".to_string())
}

pub(super) fn insert_reusable_text(inner: &Arc<Inner>, text: &str) -> Result<InsertStatus, String> {
    if text.trim().is_empty() {
        return Err("没有可插入的文本".into());
    }
    let prefs = inner.prefs.get();
    inner.live_clipboard.lock().note_self_clipboard_write(text);
    Ok(inner.inserter.insert(
        text,
        prefs.restore_clipboard_after_paste,
        prefs.paste_shortcut,
    ))
}

pub(super) fn reusable_snippet_text_by_id(inner: &Arc<Inner>, id: &str) -> Result<String, String> {
    let snippet = inner.snippets.get(id).map_err(|e| e.to_string())?;
    if !snippet.enabled {
        return Err("片段已停用".into());
    }
    snippet_body_for_insert(&snippet)
}

pub(crate) fn snippet_body_for_insert(snippet: &Snippet) -> Result<String, String> {
    let text = snippet.body.trim();
    if text.is_empty() {
        return Err("片段内容为空".into());
    }
    Ok(text.to_string())
}

pub(super) fn confirm_pending_snippet(inner: &Arc<Inner>, id: &str) -> Result<InsertStatus, String> {
    let pending = {
        let mut slot = inner.pending_snippet_confirmation.lock();
        match slot.as_ref() {
            Some(pending) if pending.payload.id == id => {
                slot.take().expect("pending snippet exists")
            }
            Some(_) => return Err("片段确认已过期".into()),
            None => return Err("没有待确认的片段".into()),
        }
    };
    clear_pending_snippet_hotkeys(inner);
    emit_snippet_confirmation_resolved(inner, id, "confirmed");
    let body = pending.payload.snippet.body.clone();
    if body.trim().is_empty() {
        return Err("片段内容为空".into());
    }

    let focus_ready_for_paste = restore_focus_target_if_possible(pending.focus_target);
    let prefs = inner.prefs.get();
    inner.live_clipboard.lock().note_self_clipboard_write(&body);
    let status = if focus_ready_for_paste {
        inner.inserter.insert(
            &body,
            prefs.restore_clipboard_after_paste,
            prefs.paste_shortcut,
        )
    } else {
        inner.inserter.copy_fallback(&body)
    };
    let elapsed_ms = pending
        .created_at
        .elapsed()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64;
    let mut latency = DictationLatency::default();
    latency.insert_done_ms = Some(elapsed_ms);
    latency.total_ms = Some(elapsed_ms);
    if status == InsertStatus::Inserted {
        latency.first_insert_ms = Some(elapsed_ms);
    }

    let error_code = dictation_error_code(
        status,
        false,
        focus_ready_for_paste,
        prefs.allow_non_tsf_insertion_fallback,
    )
    .map(str::to_string);
    let context_usage = ContextUsageSnapshot {
        used_app_context: pending.front_app_name.is_some() || pending.front_app_bundle_id.is_some(),
        used_personal_terms: pending.personal_term_correction_count > 0,
        ..ContextUsageSnapshot::default()
    };
    let context_evidence = ContextEvidenceSnapshot {
        history_window_minutes: prefs.polish_context_window_minutes,
        matched_term_count: pending.personal_term_correction_count as u32,
        ..ContextEvidenceSnapshot::default()
    };
    let history_session_id = Uuid::new_v4().to_string();
    let history_created_at = Utc::now().to_rfc3339();
    let style_pack_snapshot = style_pack_snapshot_for_id(inner, &pending.base_style_pack_id)
        .or_else(|| active_style_pack_snapshot(inner));
    let session = DictationSession {
        id: history_session_id.clone(),
        created_at: history_created_at.clone(),
        raw_transcript: pending.raw_transcript,
        final_text: body.clone(),
        mode: pending.mode,
        app_bundle_id: pending.front_app_bundle_id.clone(),
        app_name: pending.front_app_name.clone(),
        window_title: None,
        app_profile_id: Some(pending.app_profile_id),
        app_profile_label: Some(pending.app_profile_label),
        insert_status: status,
        error_code: error_code.clone(),
        duration_ms: Some(pending.duration_ms),
        dictionary_entry_count: Some(0),
        latency: Some(latency.clone()),
        style_pack: style_pack_snapshot.clone(),
        style_pack_format_validation: None,
        context_usage: context_usage.clone(),
        context_evidence: context_evidence.clone(),
        scene_recognition_route: None,
        personal_term_correction_count: pending.personal_term_correction_count,
        personal_term_corrections: pending.personal_term_corrections,
    };
    if let Err(e) = inner
        .history
        .append_with_retention(session, prefs.history_retention_days)
    {
        log::error!("[coord] pending snippet history append failed: {e}");
    }
    emit_result_card(
        inner,
        DictationResultCardPayload {
            session_id: history_session_id,
            created_at: history_created_at,
            final_text_preview: preview_text(&body, 120),
            style_pack: style_pack_snapshot,
            style_pack_format_validation: None,
            app_name: pending.front_app_name,
            app_bundle_id: pending.front_app_bundle_id,
            insert_status: status,
            error_code,
            latency: Some(latency),
            personal_term_correction_count: pending.personal_term_correction_count,
            context_usage,
            context_evidence,
            scene_recognition_route: None,
        },
    );
    let done_message = match status {
        InsertStatus::Inserted => Some(format!("已插入片段：{}", pending.payload.snippet.name)),
        InsertStatus::PasteSent => {
            Some(format!("已尝试粘贴片段：{}", pending.payload.snippet.name))
        }
        InsertStatus::CopiedFallback => Some("已复制片段，请粘贴".to_string()),
        InsertStatus::Failed => Some("片段插入失败".to_string()),
    };
    emit_capsule(
        inner,
        if status == InsertStatus::Failed {
            CapsuleState::Error
        } else {
            CapsuleState::Done
        },
        0.0,
        elapsed_ms,
        done_message,
        Some(body.chars().count() as u32),
    );
    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
    Ok(status)
}

pub(super) fn dismiss_pending_snippet(inner: &Arc<Inner>, id: &str) -> Result<(), String> {
    let pending = {
        let mut slot = inner.pending_snippet_confirmation.lock();
        match slot.as_ref() {
            Some(pending) if pending.payload.id == id => slot.take(),
            Some(_) => None,
            None => None,
        }
    };
    let Some(pending) = pending else {
        return Ok(());
    };

    clear_pending_snippet_hotkeys(inner);
    emit_snippet_confirmation_resolved(inner, id, "dismissed");
    emit_capsule(
        inner,
        CapsuleState::Polishing,
        0.0,
        0,
        Some("已退出片段，继续自动识别".to_string()),
        None,
    );
    let inner_for_fallback = Arc::clone(inner);
    async_runtime::spawn(async move {
        if let Err(error) = resume_pending_snippet_fallback(&inner_for_fallback, pending).await {
            log::warn!("[snippets] pending snippet fallback failed: {error}");
            emit_capsule(
                &inner_for_fallback,
                CapsuleState::Error,
                0.0,
                0,
                Some(format!("片段回退失败：{error}")),
                None,
            );
            schedule_capsule_idle(&inner_for_fallback, CAPSULE_AUTO_HIDE_DELAY_MS);
        }
    });
    Ok(())
}

pub(super) fn latest_reusable_history_text(inner: &Arc<Inner>) -> Result<String, String> {
    let sessions = inner.history.list().map_err(|e| e.to_string())?;
    reusable_history_text_from_sessions(&sessions).ok_or_else(|| "没有可粘贴的上次结果".to_string())
}

pub(super) fn reusable_history_text_by_id(inner: &Arc<Inner>, id: &str) -> Result<String, String> {
    let sessions = inner.history.list().map_err(|e| e.to_string())?;
    sessions
        .iter()
        .find(|session| session.id == id)
        .and_then(reusable_history_text)
        .ok_or_else(|| "没有找到可插入的历史结果".to_string())
}

pub(super) fn reusable_history_text_from_sessions(sessions: &[DictationSession]) -> Option<String> {
    sessions.iter().find_map(reusable_history_text)
}

pub(super) fn reusable_history_text(session: &DictationSession) -> Option<String> {
    if matches!(session.insert_status, InsertStatus::Failed) || session.final_text.trim().is_empty()
    {
        return None;
    }
    Some(session.final_text.clone())
}

pub(super) fn set_output_length_override_level(inner: &Arc<Inner>, level: u8) {
    let level = level.clamp(1, 7);
    {
        *inner.output_length_override_level.lock() = Some(level);
    }
    log::info!("[coord] output length temporary level changed to {level}");
    if let Some(app) = inner.app.lock().clone() {
        let payload = serde_json::json!({ "level": level });
        let _ = app.emit("style-pack:output-length-level", &payload);
        let _ = app.emit_to("main", "style-pack:output-length-level", &payload);
    }
    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        0,
        Some(format!(
            "下次输出长短：{} {level}/7",
            output_length_level_label(level)
        )),
        None,
    );
    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
}

pub(super) fn output_length_level_label(level: u8) -> &'static str {
    match level.clamp(1, 7) {
        1 => "极短",
        2 => "简短",
        3 => "精炼",
        4 => "标准",
        5 => "详细",
        6 => "完整",
        7 => "深度",
        _ => unreachable!("output length level is clamped to 1..=7"),
    }
}

pub(super) fn take_output_length_hotkey_adjustment(
    inner: &Arc<Inner>,
    configured_level: Option<u8>,
) -> (i8, Option<u8>) {
    if let Some(level) = inner.output_length_override_level.lock().take() {
        let level = level.clamp(1, 7);
        let delta = configured_level
            .map(|configured| level as i8 - configured.clamp(1, 7) as i8)
            .unwrap_or_default();
        return (delta, Some(level));
    }
    (0, None)
}

pub(super) fn scene_recognition_hotkey_target_mode(current: SceneRecognitionMode) -> SceneRecognitionMode {
    if current == SceneRecognitionMode::Auto {
        SceneRecognitionMode::Off
    } else {
        SceneRecognitionMode::Auto
    }
}

pub(super) fn cycle_scene_recognition_mode(inner: &Arc<Inner>) {
    let active_recording = {
        let st = inner.state.lock();
        matches!(
            st.phase,
            SessionPhase::Starting | SessionPhase::Listening
        )
            .then(|| st.started_at.elapsed().as_millis() as u64)
    };
    if let Some(elapsed_ms) = active_recording {
        let prev = inner
            .skip_scene_recognition_once
            .fetch_xor(true, Ordering::SeqCst);
        let now_skipping = !prev;
        log::info!("[coord] scene recognition single-session bypass toggled: {now_skipping}");
        let msg = if now_skipping {
            "本次跳过自动风格"
        } else {
            "已恢复自动风格"
        };
        emit_capsule(
            inner,
            CapsuleState::Recording,
            0.0,
            elapsed_ms,
            Some(msg.to_string()),
            None,
        );
        return;
    }

    let prefs = match inner.prefs.update(|prefs| {
        prefs.scene_recognition.global_mode =
            scene_recognition_hotkey_target_mode(prefs.scene_recognition.global_mode);
        Ok(())
    }) {
        Ok(prefs) => prefs,
        Err(e) => {
            log::warn!("[coord] scene recognition hotkey 保存失败: {e}");
            return;
        }
    };
    log::info!(
        "[coord] scene recognition mode changed to {:?}",
        prefs.scene_recognition.global_mode
    );
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit("prefs:changed", &prefs);
        let _ = app.emit_to("main", "prefs:changed", &prefs);
        let app_for_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = crate::refresh_tray_microphone_menu(&app_for_main) {
                log::warn!("[tray] refresh scene recognition menu after hotkey failed: {err}");
            }
        });
    }
}

pub(super) fn switch_to_previous_style(inner: &Arc<Inner>) {
    let mut prefs = inner.prefs.get();
    let packs = match inner.style_packs.list() {
        Ok(packs) => packs,
        Err(error) => {
            log::warn!("[coord] switch style hotkey failed to load style packs: {error}");
            return;
        }
    };
    let enabled: Vec<crate::types::StylePack> =
        packs.into_iter().filter(|pack| pack.enabled).collect();
    if enabled.len() <= 1 {
        log::info!("[coord] switch style hotkey ignored: enabled style count <= 1");
        return;
    }
    let current_index = enabled
        .iter()
        .position(|pack| pack.id == prefs.active_style_pack_id)
        .unwrap_or(0);
    let next_index = if current_index == 0 {
        enabled.len() - 1
    } else {
        current_index - 1
    };
    prefs.active_style_pack_id = enabled[next_index].id.clone();
    sync_style_pack_preferences(&mut prefs, &enabled);
    if let Err(e) = inner.prefs.set(prefs.clone()) {
        log::warn!("[coord] switch style hotkey 保存失败: {e}");
    } else {
        log::info!(
            "[coord] switch style hotkey changed active style pack to {}",
            prefs.active_style_pack_id
        );
        if let Some(app) = inner.app.lock().clone() {
            let _ = app.emit("prefs:changed", &prefs);
            let _ = app.emit_to("main", "prefs:changed", &prefs);
            let app_for_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Err(err) = crate::refresh_tray_microphone_menu(&app_for_main) {
                    log::warn!("[tray] refresh style menu after switch style hotkey failed: {err}");
                }
            });
        }
    }
}
