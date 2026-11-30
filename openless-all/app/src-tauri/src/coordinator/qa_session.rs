use super::*;

// ─────────────────────────── QA session lifecycle ───────────────────────────

/// 划词语音问答会话（issue #118）。
///
/// 与 dictation 完全分离：
/// - 不进 SessionPhase（互不抢锁）
/// - 不写 history.json（除非 prefs.qa_save_history=true 才旁路写一条 placeholder）
/// - 用独立的 qa_recorder + qa_asr，复用现有 Volcengine ASR 通路
pub(super) async fn begin_qa_session(inner: &Arc<Inner>) -> Result<(), String> {
    {
        let mut state = inner.qa_state.lock();
        if !state.panel_visible {
            // 防御：浮窗没开就被叫到这里说明路由错了，直接退出。
            return Ok(());
        }
        if state.phase != QaPhase::Idle {
            return Ok(());
        }
        state.phase = QaPhase::Recording;
        state.cancelled = false;
        state.session_id = new_session_id();
        state.front_app = capture_frontmost_app();
        state.selection = None;
        state.pending_rewrite_preview = None;
    }
    // 重置 SSE 取消标志：上一轮可能 set 过的 true 留着会让本轮流式立即 break。
    inner.qa_stream_cancelled.store(false, Ordering::SeqCst);

    // 抓选区。每轮按 Option 都重新抓一次：用户多轮提问中可以重新选别处文字。
    // 浮窗 focus:false，原 app 仍是 frontmost，AX/Cmd+C fallback 都能拿到。
    let selection = capture_selection()
        .map(|mut fresh| {
            if let Some(source_app) = fresh.source_app.as_deref() {
                log::debug!("[coord] QA selection captured from {source_app}");
            }
            // 重抓丢语境:文本没变就沿用打开面板时补好的上下文。
            if fresh.context.is_none() {
                if let Some(prev) = inner.qa_state.lock().selection.clone() {
                    if prev.text == fresh.text {
                        fresh.context = prev.context;
                    }
                }
            }
            fresh
        })
        .or_else(|| inner.qa_state.lock().selection.clone());
    let selection_preview_text = selection.as_ref().map(|s| s.text.clone());
    inner.qa_state.lock().selection = selection.clone();

    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": "recording",
                "selection_preview": selection_preview_text,
                "messages": messages,
            }),
        );
    }

    // 2. 凭据与本地模型校验：与主听写统一走 ensure_asr_credentials，支持火山/morewater、
    //    百炼、Whisper 兼容以及本机离线 Qwen3-ASR / Foundry Local。
    if let Err(message) = ensure_asr_credentials() {
        log::warn!("[coord] QA: ASR credentials/model gate failed: {message}");
        finish_qa_with_error(inner, format!("缺少 ASR 凭据或模型：{message}"));
        return Err(message);
    }

    if let Err(message) = ensure_microphone_permission(inner) {
        log::warn!("[coord] QA: microphone permission gate failed: {message}");
        finish_qa_with_error(inner, message.clone());
        return Err(message);
    }

    // 3. 启动 Recorder + ActiveAsr（与主听写共享全供应商路由）。
    let prepared = match prepare_auxiliary_active_asr(inner, None).await {
        Ok(p) => p,
        Err(message) => {
            log::error!("[coord] QA prepare ASR failed: {message}");
            finish_qa_with_error(inner, message.clone());
            return Err(message);
        }
    };
    let consumer = prepared.consumer;
    let streaming_connector = prepared.streaming_connector;
    *inner.qa_asr.lock() = Some(prepared.active_asr);

    // QA recorder 不需要 RMS 节流到胶囊；前端 QA 浮窗有自己的电平视图，
    // 这里发一份事件给 "qa" label 用就够了。
    let inner_for_level = Arc::clone(inner);
    let last_emit_at = Arc::new(Mutex::new(None::<Instant>));
    const LEVEL_EMIT_MIN_INTERVAL_MS: u64 = 33;
    let level_handler: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level| {
        let phase = inner_for_level.qa_state.lock().phase;
        if phase != QaPhase::Recording {
            return;
        }
        let now = Instant::now();
        {
            let mut last = last_emit_at.lock();
            if let Some(prev) = *last {
                if now.duration_since(prev).as_millis() < LEVEL_EMIT_MIN_INTERVAL_MS as u128 {
                    return;
                }
            }
            *last = Some(now);
        }
        if let Some(app) = inner_for_level.app.lock().clone() {
            let _ = app.emit_to("qa", "qa:level", serde_json::json!({ "level": level }));
        }
        // 同步把电平推给底部胶囊，让 QA 录音也有跟主听写一致的可视反馈。
        emit_capsule(
            &inner_for_level,
            CapsuleState::Recording,
            level,
            0,
            None,
            None,
        );
    });

    let microphone_device_name = selected_microphone_device_name(inner);
    stop_microphone_preview_monitor(inner, "QA recorder");
    acquire_recording_mute(inner, "qa").await;
    match Recorder::start(microphone_device_name, consumer, level_handler) {
        Ok((rec, runtime_errors)) => {
            *inner.qa_recorder.lock() = Some(rec);
            // QA 也跟主听写一样监听 cpal runtime error。设备中途消失 / panic 时
            // 不能让 QA 永远卡在 Recording 没反馈。详见 issue #168。
            spawn_qa_recorder_error_monitor(inner, runtime_errors);
        }
        Err(e) => {
            log::error!("[coord] QA recorder start failed: {e}");
            if let Some(asr) = inner.qa_asr.lock().take() {
                cancel_active_asr(asr);
            }
            release_recording_mute(inner, "qa");
            finish_qa_with_error(inner, format!("录音启动失败: {e}"));
            return Err(e.to_string());
        }
    }

    if let Some(connector) = streaming_connector {
        if let Err(e) = connector.open_session().await {
            log::error!("[coord] QA: open ASR session failed: {e}");
            stop_qa_recorder(inner);
            if let Some(asr) = inner.qa_asr.lock().take() {
                cancel_active_asr(asr);
            }
            finish_qa_with_error(inner, format!("ASR 连接失败: {e}"));
            return Err(e);
        }

        // cancel race：在 await 期间用户可能 dismiss 了浮窗。
        if inner.qa_state.lock().cancelled {
            log::info!("[coord] QA cancel raced during open_session — aborting begin");
            if let Some(asr) = inner.qa_asr.lock().take() {
                cancel_active_asr(asr);
            }
            stop_qa_recorder(inner);
            inner.qa_state.lock().phase = QaPhase::Idle;
            return Ok(());
        }

        connector.attach("coord:QA");
    }

    // 显式弹胶囊到 Recording。level_handler 后续会持续推电平，胶囊里"录音中…"
    // 的视觉反馈跟主听写完全一致。
    emit_capsule(inner, CapsuleState::Recording, 0.0, 0, None, None);

    Ok(())
}

pub(super) async fn end_qa_session(inner: &Arc<Inner>) -> Result<(), String> {
    {
        let mut state = inner.qa_state.lock();
        if state.phase != QaPhase::Recording {
            return Ok(());
        }
        state.phase = QaPhase::Processing;
    }

    // 胶囊进入 Transcribing：用户视觉上看到"识别中"。
    emit_capsule(inner, CapsuleState::Transcribing, 0.0, 0, None, None);

    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit_to("qa", "qa:state", serde_json::json!({ "kind": "loading" }));
    }

    stop_qa_recorder(inner);

    let asr = match inner.qa_asr.lock().take() {
        Some(a) => a,
        None => {
            inner.qa_state.lock().phase = QaPhase::Idle;
            return Ok(());
        }
    };

    let raw = match finalize_auxiliary_active_asr(inner, asr, "coord:QA").await {
        Ok(r) => r,
        Err(message) => {
            log::error!("[coord] QA transcribe failed: {message}");
            finish_qa_with_error(inner, message.clone());
            return Err(message);
        }
    };

    // cancel race：用户在 transcribe 中按 Esc / dismiss → 静默退出。
    if inner.qa_state.lock().cancelled {
        log::info!("[coord] QA cancel detected after ASR — discarding transcript");
        finish_qa_idle_silently(inner);
        return Ok(());
    }

    let question = raw.text.trim().to_string();
    if question.is_empty() {
        // 静默录音：不调 LLM，不弹错误，直接关浮窗。
        log::info!("[coord] QA: empty transcript → silent dismiss");
        finish_qa_idle_silently(inner);
        return Ok(());
    }

    run_qa_question_turn(inner, question, Some(raw.duration_ms)).await
}

/// QA 一轮问答的共享后半程:组 user 消息 → 流式 LLM → answer/preview 事件 → 可选写历史。
/// 语音路径(end_qa_session,ASR 出稿后)与文字指令路径(submit_qa_text_question)共用。
pub(super) async fn run_qa_question_turn(
    inner: &Arc<Inner>,
    question: String,
    duration_ms: Option<u64>,
) -> Result<(), String> {
    // 拼这一轮的 user 消息：第一轮（messages 还空）把选区原文嵌进去；
    // 之后的轮次只送提问，让 LLM 顺着上下文回答。详见 issue #118 v2。
    let (user_content, rewrite_preview_requested, rewrite_selection_text) = {
        let st = inner.qa_state.lock();
        let is_first_turn = st.messages.is_empty();
        let sel_text = st
            .selection
            .as_ref()
            .map(|s| s.text.clone())
            .unwrap_or_default();
        let sel_context = st
            .selection
            .as_ref()
            .and_then(|s| s.context.clone())
            .unwrap_or_default();
        let rewrite_preview_requested =
            qa_should_preview_rewrite(is_first_turn, &sel_text, &question);
        (
            compose_qa_user_content(is_first_turn, &sel_text, &sel_context, &question),
            rewrite_preview_requested,
            sel_text,
        )
    };

    inner
        .qa_state
        .lock()
        .messages
        .push(crate::types::QaChatMessage {
            role: "user".to_string(),
            content: user_content,
        });

    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": "thinking",
                "messages": messages,
            }),
        );
    }

    // 胶囊：思考阶段（复用 dictation 的 Polishing 状态——视觉上是"润色中"，QA 借用一下）。
    emit_capsule(inner, CapsuleState::Polishing, 0.0, 0, None, None);

    let prefs = inner.prefs.get();
    let working_languages = prefs.working_languages.clone();
    let chinese_script_preference = prefs.chinese_script_preference;
    let output_language_preference = prefs.output_language_preference;
    let llm_thinking_enabled = prefs.llm_thinking_enabled;
    let (messages_for_llm, front_app) = {
        let st = inner.qa_state.lock();
        (st.messages.clone(), st.front_app.clone())
    };

    // 流式回调：每个 SSE delta 立刻推一帧 qa:state{kind:"answer_delta"} 给前端，
    // 浮窗里气泡边收边长。最终的 messages 由 answer 事件统一下发（保证一致性）。
    //
    // session_id 守卫（issue #161）：闭包捕获本会话 id；用户取消 → 关浮窗 → 开新浮窗
    // 开新一轮时，旧的 in-flight LLM 流仍可能 emit chunk，必须在 emit 前比对当前
    // qa_state.session_id == 捕获 id，否则跳过——避免旧会话的字漏进新气泡。
    let captured_session_id = inner.qa_state.lock().session_id;
    let inner_for_delta = Arc::clone(inner);
    let on_delta = move |chunk: &str| {
        let cur_id = inner_for_delta.qa_state.lock().session_id;
        if cur_id != captured_session_id {
            return; // 旧 session 漏来的 chunk，丢弃
        }
        if let Some(app) = inner_for_delta.app.lock().clone() {
            let _ = app.emit_to(
                "qa",
                "qa:state",
                serde_json::json!({
                    "kind": "answer_delta",
                    "chunk": chunk,
                }),
            );
        }
    };

    // SSE 流取消旗标：cancel_qa_session / close_qa_panel 会 set true，
    // polish 的 SSE loop 每帧检查 → break，释放 HTTP body。详见 issue #161。
    let cancel_flag = Arc::clone(&inner.qa_stream_cancelled);
    let should_cancel = move || cancel_flag.load(Ordering::Relaxed);

    let answer = match answer_chat_dispatch(
        &messages_for_llm,
        &working_languages,
        chinese_script_preference,
        output_language_preference,
        llm_thinking_enabled,
        front_app.as_deref(),
        on_delta,
        should_cancel,
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            log::error!("[coord] QA: LLM answer failed: {e}");
            // 把刚 push 的 user 消息回滚，避免 retry 重复
            inner.qa_state.lock().messages.pop();
            finish_qa_with_error(inner, format!("回答失败: {e}"));
            return Err(e.to_string());
        }
    };

    if inner.qa_state.lock().cancelled {
        log::info!("[coord] QA cancel detected before answer — discarding");
        // 同样回滚未配对的 user 消息
        inner.qa_state.lock().messages.pop();
        finish_qa_idle_silently(inner);
        return Ok(());
    }

    {
        let mut state = inner.qa_state.lock();
        state.messages.push(crate::types::QaChatMessage {
            role: "assistant".to_string(),
            content: answer.clone(),
        });
        state.pending_rewrite_preview = if rewrite_preview_requested {
            Some(QaRewritePreview {
                original_selection: rewrite_selection_text.clone(),
                preview_text: answer.clone(),
            })
        } else {
            None
        };
    }

    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": if rewrite_preview_requested { "preview_ready" } else { "answer" },
                "messages": messages,
                "rewrite_preview": rewrite_preview_requested,
            }),
        );
    }

    // 胶囊直接收掉。QA 不走 insertion，没"已粘贴 N 字"语义；浮窗里答案就是用户的反馈。
    // （之前用 Done 状态会被 capsule UI 错误地渲染上一次 dictation 残留的 message/insertedChars。）
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);

    // 可选：写一条 history（QA 类型）。当前 DictationSession schema 不能直接表达
    // "QuestionAnswer" 类型，因此简单做法：勾选 qa_save_history 时写一条
    // mode=Raw、error_code=Some("qaSession") 的 placeholder，避免污染 schema 同时
    // 让用户能在历史里翻到这次问答的字面值。详见 issue #118。
    if prefs.qa_save_history {
        let (app_profile_id, app_profile_label) = app_profile_summary_for(front_app.as_deref());
        let session = DictationSession {
            id: Uuid::new_v4().to_string(),
            created_at: Utc::now().to_rfc3339(),
            raw_transcript: question.clone(),
            final_text: answer.clone(),
            mode: PolishMode::Raw,
            app_bundle_id: None,
            app_name: front_app.clone(),
            window_title: None,
            app_profile_id: Some(app_profile_id),
            app_profile_label: Some(app_profile_label),
            insert_status: InsertStatus::CopiedFallback,
            error_code: Some("qaSession".to_string()),
            duration_ms,
            dictionary_entry_count: None,
            latency: None,
            style_pack: None,
            style_pack_format_validation: None,
            context_usage: Default::default(),
            context_evidence: Default::default(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        };
        if let Err(e) = inner
            .history
            .append_with_retention(session, inner.prefs.get().history_retention_days)
        {
            log::error!("[coord] QA history append failed: {e}");
        }
    }

    inner.qa_state.lock().phase = QaPhase::Idle;
    Ok(())
}

pub(super) fn begin_qa_text_question_state(inner: &Arc<Inner>) -> Result<(), String> {
    let mut state = inner.qa_state.lock();
    if state.phase != QaPhase::Idle {
        return Err("正在处理上一轮，稍候再试".to_string());
    }
    state.phase = QaPhase::Processing;
    state.cancelled = false;
    inner.qa_stream_cancelled.store(false, Ordering::SeqCst);
    Ok(())
}

pub(super) fn compose_qa_user_content(
    is_first_turn: bool,
    selection_text: &str,
    selection_context: &str,
    question: &str,
) -> String {
    let selection = selection_text.trim();
    let question = question.trim();
    if !is_first_turn || selection.is_empty() {
        return question.to_string();
    }

    if qa_should_preview_rewrite(is_first_turn, selection, question) {
        // 改写路径不带上下文:避免模型把周边文字也当成待改写内容。
        return format!(
            "# 选区原文\n{selection}\n\n# 语音改写指令\n{question}\n\n# 输出要求\n请给出改写预览，只输出可以替换选区的正文。不要解释过程，不要复述原文，不要自动写入目标应用。"
        );
    }

    // hover 取词会带一段光标周边上下文:词义判断交给模型在语境里做。
    let context = selection_context.trim();
    if !context.is_empty() && context != selection {
        return format!(
            "# 选区原文\n{selection}\n\n# 上下文（光标附近截取，仅用于理解语义，不是处理对象）\n{context}\n\n# 我的问题\n{question}"
        );
    }

    format!("# 选区原文\n{selection}\n\n# 我的问题\n{question}")
}

pub(super) fn qa_should_preview_rewrite(is_first_turn: bool, selection_text: &str, question: &str) -> bool {
    is_first_turn && !selection_text.trim().is_empty() && qa_question_requests_rewrite(question)
}

pub(super) fn qa_question_requests_rewrite(question: &str) -> bool {
    let q = question.trim().to_ascii_lowercase();
    if q.is_empty() {
        return false;
    }

    const REWRITE_PATTERNS: &[&str] = &[
        "改写",
        "润色",
        "重写",
        "优化",
        "整理一下",
        "调整语气",
        "更正式",
        "更口语",
        "更自然",
        "更简洁",
        "变短",
        "缩短",
        "扩写",
        "换一种说法",
        "polish",
        "rewrite",
        "rephrase",
        "make it",
        "make this",
        "shorter",
        "more concise",
        "more formal",
        "more casual",
    ];

    REWRITE_PATTERNS.iter().any(|pattern| q.contains(pattern))
}

pub(super) fn selection_matches_rewrite_preview(
    current_selection: Option<&str>,
    original_selection: &str,
) -> bool {
    let Some(current) = current_selection else {
        return false;
    };
    current.trim() == original_selection.trim()
}

pub(super) fn emit_qa_replace_state(inner: &Arc<Inner>, kind: &str, message: Option<String>) {
    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": kind,
                "messages": messages,
                "message": message,
            }),
        );
    }
}

/// 把出错状态送到前端浮窗 + 胶囊错误闪一下 + 复位 phase。
/// 浮窗保持可见（v2：错误后用户可以再按 Option 重试）；messages 一并送过去
/// 让前端继续渲染历史对话。
pub(super) fn finish_qa_with_error(inner: &Arc<Inner>, message: String) {
    stop_qa_recorder(inner);
    if let Some(asr) = inner.qa_asr.lock().take() {
        cancel_active_asr(asr);
    }
    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": "error",
                "error": message,
                "messages": messages,
            }),
        );
    }
    emit_capsule(inner, CapsuleState::Error, 0.0, 0, Some(message), None);
    schedule_capsule_idle(inner, 1500);
    let mut state = inner.qa_state.lock();
    state.phase = QaPhase::Idle;
    state.cancelled = false;
}

/// 静默收尾：发 idle 事件给前端，phase 复位。**不关浮窗**（v2：浮窗只在用户
/// Esc/X 或再按 QA hotkey 时才关）；多轮对话历史保留。胶囊也即刻收掉。
pub(super) fn finish_qa_idle_silently(inner: &Arc<Inner>) {
    if let Some(app) = inner.app.lock().clone() {
        let messages = inner.qa_state.lock().messages.clone();
        let _ = app.emit_to(
            "qa",
            "qa:state",
            serde_json::json!({
                "kind": "idle",
                "messages": messages,
            }),
        );
    }
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    let mut state = inner.qa_state.lock();
    state.phase = QaPhase::Idle;
    state.cancelled = false;
    state.selection = None;
}

pub(super) fn cancel_qa_session(inner: &Arc<Inner>) {
    let phase = inner.qa_state.lock().phase;
    if phase == QaPhase::Idle {
        return;
    }
    inner.qa_state.lock().cancelled = true;
    // SSE 流取消旗标——polish::chat_completion_history_streaming 的 loop 每帧检查
    // 这个 flag，true 时立即 break 不再 drain HTTP body，避免取消后 LLM 仍烧 token。
    // 详见 issue #161。
    inner.qa_stream_cancelled.store(true, Ordering::SeqCst);
    stop_qa_recorder(inner);
    if let Some(asr) = inner.qa_asr.lock().take() {
        cancel_active_asr(asr);
    }
    // Processing 阶段保持 phase 让 end_qa_session 自然走完 cancel 检查；
    // 否则直接复位。
    if phase != QaPhase::Processing {
        inner.qa_state.lock().phase = QaPhase::Idle;
    }
    log::info!("[coord] QA session cancelled (was {phase:?})");
}

pub(super) fn stop_assistant_recorder(inner: &Arc<Inner>) {
    if let Some(rec) = inner.assistant_recorder.lock().take() {
        rec.stop();
        release_recording_mute(inner, "assistant");
    }
}

pub(super) fn cancel_assistant_session(inner: &Arc<Inner>) {
    let phase = inner.assistant_state.lock().phase;
    if phase == AssistantPhase::Idle {
        return;
    }
    inner.assistant_state.lock().cancelled = true;
    inner
        .assistant_stream_cancelled
        .store(true, Ordering::SeqCst);
    stop_assistant_recorder(inner);
    if let Some(asr) = inner.assistant_asr.lock().take() {
        cancel_active_asr(asr);
    }
    if let Some(app) = inner.app.lock().clone() {
        if let Some(runtime) = app.try_state::<AssistantRuntime>() {
            runtime.cancel_current();
        }
        let _ = app.emit(
            "assistant:state",
            serde_json::json!({ "kind": "cancelled" }),
        );
    }
    if phase != AssistantPhase::Generating {
        inner.assistant_state.lock().phase = AssistantPhase::Idle;
    }
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    log::info!("[assistant] session cancelled (was {phase:?})");
}

pub(super) fn finish_assistant_with_error(inner: &Arc<Inner>, message: String) {
    stop_assistant_recorder(inner);
    if let Some(asr) = inner.assistant_asr.lock().take() {
        cancel_active_asr(asr);
    }
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit(
            "assistant:state",
            serde_json::json!({
                "kind": "error",
                "error": message,
            }),
        );
    }
    emit_capsule(inner, CapsuleState::Error, 0.0, 0, Some(message), None);
    schedule_capsule_idle(inner, 1500);
    let mut state = inner.assistant_state.lock();
    state.phase = AssistantPhase::Idle;
    state.cancelled = false;
}

pub(super) fn finish_assistant_idle_silently(inner: &Arc<Inner>) {
    if let Some(app) = inner.app.lock().clone() {
        let state = inner.assistant_state.lock();
        let _ = app.emit(
            "assistant:state",
            serde_json::json!({
                "kind": "idle",
                "sessionId": state.assistant_session_id,
                "lastAnswer": state.last_answer,
            }),
        );
    }
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    let mut state = inner.assistant_state.lock();
    state.phase = AssistantPhase::Idle;
    state.cancelled = false;
}

/// 「语音叮嘱」整理:把用户一句大白话交给 LLM,整理成表达习惯候选条目。
/// LLM 只负责整理,不写任何库;写库由前端在用户逐条确认后经既有命令完成。
pub(super) fn build_style_memory_organize_prompt(instruction: &str) -> String {
    format!(
        r#"你是听写软件 Stype 的配置助手。用户会用一句大白话提出对"润色输出"的个人要求,你把它整理成结构化条目。只输出 JSON 数组,不要任何解释、不要代码块标记。每个元素是下面三种之一:
{{"kind":"habit","text":"表达偏好,一条一句祈使句,不超过40字","scopeApp":null}}
{{"kind":"blocked","text":"用户不想出现的某个词或口头禅"}}
{{"kind":"replacement","wrong":"错误说法","right":"正确说法"}}
规则:
- habit 里用户明确提到只在某个 App(如微信)生效时,把 App 名填进 scopeApp,否则为 null
- blocked 的 text 只放那个词本身
- replacement 用于"把 A 说成/写成 B"这类固定替换意图
- 最多 5 条;听不出有效要求就输出 []
用户的话:
"""{instruction}""""#
    )
}

/// 从 LLM 回复里解析候选:剥掉代码块围栏,取首尾方括号之间的 JSON,逐条校验。
pub(super) fn parse_style_memory_candidates(raw: &str) -> Vec<StyleMemoryCandidate> {
    let cleaned = raw.replace("```json", "").replace("```", "");
    let start = cleaned.find('[');
    let end = cleaned.rfind(']');
    let json = match (start, end) {
        (Some(a), Some(b)) if b > a => &cleaned[a..=b],
        _ => return Vec::new(),
    };
    let parsed: Vec<StyleMemoryCandidate> = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("[style-memory] organize reply parse failed: {e}");
            return Vec::new();
        }
    };
    parsed
        .into_iter()
        .filter(|c| match c.kind.as_str() {
            "habit" | "blocked" => !c.text.trim().is_empty(),
            "replacement" => {
                c.wrong.as_deref().is_some_and(|v| !v.trim().is_empty())
                    && c.right.as_deref().is_some_and(|v| !v.trim().is_empty())
            }
            _ => false,
        })
        .take(8)
        .collect()
}

pub(super) async fn answer_chat_dispatch<F, C>(
    messages: &[crate::types::QaChatMessage],
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    on_delta: F,
    should_cancel: C,
) -> anyhow::Result<String>
where
    F: Fn(&str) + Send + Sync,
    C: Fn() -> bool + Send + Sync,
{
    // 见 polish_text 顶部注释——同样的 Gemini / OpenAI-compatible 路由逻辑，
    // QA 流式回答走 Gemini 原生 :streamGenerateContent?alt=sse。
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .answer_chat_streaming(
                messages,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                front_app,
                on_delta,
                should_cancel,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .answer_chat_streaming(
            messages,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            on_delta,
            should_cancel,
        )
        .await?)
}
