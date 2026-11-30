use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use tauri::{Emitter, Manager};

use crate::asr::VolcengineStreamingASR;
use crate::assistant::engine::AssistantEngine;
use crate::assistant::memory::AssistantMemoryStore;
use crate::assistant::skills::AssistantSkillStore;
use crate::assistant::store::AssistantStore;
use crate::assistant::tools::{AssistantRuntime, ToolRegistry};
use crate::assistant_hotkey::AssistantHotkeyEvent;
use crate::coordinator_state::{initial_session_id, new_session_id, SessionId, SessionPhase};
use crate::recorder::Recorder;
use crate::types::{CapsuleState, HotkeyMode, InsertStatus};

use super::{
    acquire_recording_mute, cancel_assistant_session, capture_frontmost_app, emit_capsule,
    enabled_hotwords, ensure_microphone_permission, ensure_qa_volcengine_credentials,
    finish_assistant_idle_silently, finish_assistant_with_error, read_volc_credentials,
    record_remote_asr_usage, release_recording_mute, selected_microphone_device_name,
    spawn_assistant_recorder_error_monitor, stop_assistant_recorder,
    stop_microphone_preview_monitor, DeferredAsrBridge, Inner, COORDINATOR_GLOBAL_TIMEOUT_SECS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AssistantPhase {
    Idle,
    Recording,
    Generating,
}

pub(super) struct AssistantPanelState {
    pub(super) phase: AssistantPhase,
    pub(super) cancelled: bool,
    pub(super) panel_visible: bool,
    pub(super) front_app: Option<String>,
    pub(super) session_id: SessionId,
    pub(super) assistant_session_id: Option<String>,
    pub(super) last_interaction_at: Option<DateTime<Utc>>,
    pub(super) last_answer: String,
    pub(super) assistant_hotkey_hold_active: bool,
}

impl Default for AssistantPanelState {
    fn default() -> Self {
        Self {
            phase: AssistantPhase::Idle,
            cancelled: false,
            panel_visible: false,
            front_app: None,
            session_id: initial_session_id(),
            assistant_session_id: None,
            last_interaction_at: None,
            last_answer: String::new(),
            assistant_hotkey_hold_active: false,
        }
    }
}

pub(super) async fn handle_assistant_hotkey_pressed(inner: &Arc<Inner>) {
    handle_assistant_hotkey_event(inner, AssistantHotkeyEvent::Pressed).await;
}

pub(super) async fn handle_assistant_hotkey_event(inner: &Arc<Inner>, event: AssistantHotkeyEvent) {
    let mode = inner.prefs.get().assistant_hotkey_mode;
    let action = {
        let mut state = inner.assistant_state.lock();
        let phase = state.phase;
        let action = route_assistant_hotkey_edge(mode, event, &mut state);
        log::info!(
            "[assistant] hotkey edge event={event:?} mode={mode:?} phase={phase:?} action={action:?}"
        );
        action
    };
    match action {
        AssistantHotkeyAction::Begin => {
            open_assistant_main_panel(inner, false);
            if begin_assistant_session(inner).await.is_err() {
                inner.assistant_state.lock().assistant_hotkey_hold_active = false;
            }
        }
        AssistantHotkeyAction::End => {
            let _ = end_assistant_session(inner).await;
        }
        AssistantHotkeyAction::Cancel => {
            cancel_assistant_session(inner);
        }
        AssistantHotkeyAction::Ignore => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssistantHotkeyAction {
    Begin,
    End,
    Cancel,
    Ignore,
}

fn route_assistant_hotkey_edge(
    mode: HotkeyMode,
    event: AssistantHotkeyEvent,
    state: &mut AssistantPanelState,
) -> AssistantHotkeyAction {
    match mode {
        HotkeyMode::Toggle | HotkeyMode::DoubleClick => match event {
            AssistantHotkeyEvent::Pressed => match state.phase {
                AssistantPhase::Idle => AssistantHotkeyAction::Begin,
                AssistantPhase::Recording => AssistantHotkeyAction::End,
                AssistantPhase::Generating => AssistantHotkeyAction::Cancel,
            },
            AssistantHotkeyEvent::Released => AssistantHotkeyAction::Ignore,
        },
        HotkeyMode::Hold => match event {
            AssistantHotkeyEvent::Pressed => match state.phase {
                AssistantPhase::Idle => {
                    state.assistant_hotkey_hold_active = true;
                    AssistantHotkeyAction::Begin
                }
                AssistantPhase::Recording => AssistantHotkeyAction::Ignore,
                AssistantPhase::Generating => {
                    state.assistant_hotkey_hold_active = false;
                    AssistantHotkeyAction::Cancel
                }
            },
            AssistantHotkeyEvent::Released => {
                let paired = state.assistant_hotkey_hold_active;
                state.assistant_hotkey_hold_active = false;
                if paired && state.phase == AssistantPhase::Recording {
                    AssistantHotkeyAction::End
                } else {
                    AssistantHotkeyAction::Ignore
                }
            }
        },
    }
}

pub(super) fn open_assistant_panel(inner: &Arc<Inner>, force_new: bool) {
    if force_new {
        start_new_assistant_conversation(inner);
    }
    {
        let mut state = inner.assistant_state.lock();
        state.panel_visible = true;
        state.cancelled = false;
        state.front_app = capture_frontmost_app();
    }
    let dictation_idle = matches!(inner.state.lock().phase, SessionPhase::Idle);
    if dictation_idle {
        emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    }
    if let Some(app) = inner.app.lock().clone() {
        crate::show_assistant_window(&app, "idle");
        let state = inner.assistant_state.lock();
        let _ = app.emit_to(
            "assistant",
            "assistant:state",
            serde_json::json!({
                "kind": "idle",
                "sessionId": state.assistant_session_id,
                "lastAnswer": state.last_answer,
            }),
        );
    }
}

fn open_assistant_main_panel(inner: &Arc<Inner>, force_new: bool) {
    if force_new {
        start_new_assistant_conversation(inner);
    } else {
        let prefs = inner.prefs.get();
        let mut state = inner.assistant_state.lock();
        reset_assistant_session_if_expired(&mut state, prefs.assistant_reset_minutes, Utc::now());
    }
    {
        let mut state = inner.assistant_state.lock();
        state.panel_visible = true;
        state.cancelled = false;
        state.front_app = capture_frontmost_app();
    }
    let dictation_idle = matches!(inner.state.lock().phase, SessionPhase::Idle);
    if dictation_idle {
        emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    }
    if let Some(app) = inner.app.lock().clone() {
        crate::show_main_assistant_tab(&app);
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
}

pub(super) fn close_assistant_panel(inner: &Arc<Inner>) {
    cancel_assistant_session(inner);
    {
        let mut state = inner.assistant_state.lock();
        state.panel_visible = false;
        state.phase = AssistantPhase::Idle;
        state.cancelled = false;
        state.assistant_hotkey_hold_active = false;
    }
    if let Some(app) = inner.app.lock().clone() {
        crate::hide_assistant_window(&app);
    }
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
}

pub(super) fn start_new_assistant_conversation(inner: &Arc<Inner>) {
    cancel_assistant_session(inner);
    {
        let mut state = inner.assistant_state.lock();
        state.assistant_session_id = None;
        state.last_interaction_at = None;
        state.last_answer.clear();
        state.phase = AssistantPhase::Idle;
        state.cancelled = false;
        state.session_id = new_session_id();
        state.assistant_hotkey_hold_active = false;
    }
    inner
        .assistant_stream_cancelled
        .store(false, Ordering::SeqCst);
}

pub(super) async fn submit_assistant_text_question(
    inner: &Arc<Inner>,
    question: String,
    force_new: bool,
) -> Result<(), String> {
    let trimmed = question.trim().to_string();
    if trimmed.is_empty() {
        return Ok(());
    }
    open_assistant_main_panel(inner, force_new);
    run_assistant_turn(inner, trimmed).await
}

pub(super) fn insert_assistant_current_answer(inner: &Arc<Inner>) -> Result<InsertStatus, String> {
    let answer = inner.assistant_state.lock().last_answer.clone();
    if answer.trim().is_empty() {
        return Err("当前没有可回贴的助手回答".into());
    }
    let prefs = inner.prefs.get();
    let status = inner.inserter.insert(
        &answer,
        prefs.restore_clipboard_after_paste,
        prefs.paste_shortcut,
    );
    Ok(status)
}

async fn begin_assistant_session(inner: &Arc<Inner>) -> Result<(), String> {
    crate::speech::stop();
    {
        let mut state = inner.assistant_state.lock();
        if state.phase != AssistantPhase::Idle {
            return Ok(());
        }
        state.phase = AssistantPhase::Recording;
        state.cancelled = false;
        state.session_id = new_session_id();
        state.front_app = capture_frontmost_app();
    }
    inner
        .assistant_stream_cancelled
        .store(false, Ordering::SeqCst);

    if let Some(app) = inner.app.lock().clone() {
        let state = inner.assistant_state.lock();
        let _ = app.emit(
            "assistant:state",
            serde_json::json!({
                "kind": "recording",
                "sessionId": state.assistant_session_id,
                "transcript": "",
            }),
        );
    }

    if let Err(message) = ensure_qa_volcengine_credentials() {
        finish_assistant_with_error(inner, format!("缺少 ASR 凭据：{message}"));
        return Err(message);
    }
    if let Err(message) = ensure_microphone_permission(inner) {
        finish_assistant_with_error(inner, message.clone());
        return Err(message);
    }

    let asr = Arc::new(VolcengineStreamingASR::new(
        read_volc_credentials(),
        enabled_hotwords(inner),
    ));
    let inner_for_partial = Arc::clone(inner);
    asr.set_partial_callback(Arc::new(move |text| {
        if inner_for_partial.assistant_state.lock().phase != AssistantPhase::Recording {
            return;
        }
        if let Some(app) = inner_for_partial.app.lock().clone() {
            let _ = app.emit(
                "assistant:state",
                serde_json::json!({
                    "kind": "transcript",
                    "transcript": text,
                }),
            );
        }
    }));

    let bridge = Arc::new(DeferredAsrBridge::new());
    let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
    *inner.assistant_asr.lock() = Some(Arc::clone(&asr));

    let inner_for_level = Arc::clone(inner);
    let last_emit_at = Arc::new(Mutex::new(None::<Instant>));
    let level_handler: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level| {
        if inner_for_level.assistant_state.lock().phase != AssistantPhase::Recording {
            return;
        }
        let now = Instant::now();
        {
            let mut last = last_emit_at.lock();
            if let Some(prev) = *last {
                if now.duration_since(prev).as_millis() < 33 {
                    return;
                }
            }
            *last = Some(now);
        }
        if let Some(app) = inner_for_level.app.lock().clone() {
            let _ = app.emit_to(
                "assistant",
                "assistant:level",
                serde_json::json!({ "level": level }),
            );
        }
        emit_capsule(
            &inner_for_level,
            CapsuleState::Recording,
            level,
            0,
            None,
            None,
        );
    });

    stop_microphone_preview_monitor(inner, "assistant recorder");
    acquire_recording_mute(inner, "assistant").await;
    match Recorder::start(
        selected_microphone_device_name(inner),
        consumer,
        level_handler,
    ) {
        Ok((rec, runtime_errors)) => {
            *inner.assistant_recorder.lock() = Some(rec);
            spawn_assistant_recorder_error_monitor(inner, runtime_errors);
        }
        Err(e) => {
            inner.assistant_asr.lock().take();
            release_recording_mute(inner, "assistant");
            finish_assistant_with_error(inner, format!("录音启动失败: {e}"));
            return Err(e.to_string());
        }
    }

    if let Err(e) = asr.open_session().await {
        stop_assistant_recorder(inner);
        if let Some(asr) = inner.assistant_asr.lock().take() {
            asr.cancel();
        }
        finish_assistant_with_error(inner, format!("ASR 连接失败: {e}"));
        return Err(e.to_string());
    }

    if inner.assistant_state.lock().cancelled {
        asr.cancel();
        stop_assistant_recorder(inner);
        inner.assistant_state.lock().phase = AssistantPhase::Idle;
        return Ok(());
    }

    let target: Arc<dyn crate::asr::AudioConsumer> = asr;
    let flushed = bridge.attach(target);
    log::info!("[assistant] ASR connected; flushed {flushed} deferred audio bytes");
    emit_capsule(inner, CapsuleState::Recording, 0.0, 0, None, None);
    Ok(())
}

async fn end_assistant_session(inner: &Arc<Inner>) -> Result<(), String> {
    {
        let mut state = inner.assistant_state.lock();
        if state.phase != AssistantPhase::Recording {
            return Ok(());
        }
        state.phase = AssistantPhase::Generating;
        state.assistant_hotkey_hold_active = false;
    }
    emit_capsule(inner, CapsuleState::Transcribing, 0.0, 0, None, None);
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit("assistant:state", serde_json::json!({ "kind": "loading" }));
    }

    stop_assistant_recorder(inner);
    let asr = match inner.assistant_asr.lock().take() {
        Some(asr) => asr,
        None => {
            inner.assistant_state.lock().phase = AssistantPhase::Idle;
            return Ok(());
        }
    };
    if let Err(e) = asr.send_last_frame().await {
        log::error!("[assistant] send last frame failed: {e}");
    }
    let timeout = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
    let raw = match tokio::time::timeout(timeout, asr.await_final_result()).await {
        Ok(Ok(raw)) => raw,
        Ok(Err(e)) => {
            finish_assistant_with_error(inner, format!("识别失败: {e}"));
            return Err(e.to_string());
        }
        Err(_) => {
            asr.cancel();
            finish_assistant_with_error(inner, "识别超时".to_string());
            return Err("global timeout".to_string());
        }
    };
    record_remote_asr_usage(raw.duration_ms);
    if inner.assistant_state.lock().cancelled {
        finish_assistant_idle_silently(inner);
        return Ok(());
    }
    let question = raw.text.trim().to_string();
    if question.is_empty() {
        finish_assistant_idle_silently(inner);
        return Ok(());
    }
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit(
            "assistant:state",
            serde_json::json!({ "kind": "transcript", "transcript": question }),
        );
    }
    run_assistant_turn(inner, question).await
}

async fn run_assistant_turn(inner: &Arc<Inner>, question: String) -> Result<(), String> {
    {
        let mut state = inner.assistant_state.lock();
        state.phase = AssistantPhase::Generating;
        state.cancelled = false;
    }
    inner
        .assistant_stream_cancelled
        .store(false, Ordering::SeqCst);
    emit_capsule(inner, CapsuleState::Polishing, 0.0, 0, None, None);

    let app = inner
        .app
        .lock()
        .clone()
        .ok_or_else(|| "AppHandle 未 bind".to_string())?;
    let runtime = app.state::<AssistantRuntime>();
    let prefs = inner.prefs.get();
    let session_id = {
        let mut state = inner.assistant_state.lock();
        reset_assistant_session_if_expired(&mut state, prefs.assistant_reset_minutes, Utc::now());
        state.assistant_session_id.clone()
    };
    let cancel_flag = Arc::clone(&inner.assistant_stream_cancelled);
    runtime.set_cancel_flag(Some(Arc::clone(&cancel_flag)));

    let result = async {
        let engine = AssistantEngine::new(ToolRegistry::new());
        let store = AssistantStore::new().map_err(|e| e.to_string())?;
        let memory = AssistantMemoryStore::new().map_err(|e| e.to_string())?;
        let skills = AssistantSkillStore::new().map_err(|e| e.to_string())?;
        engine
            .send(
                &app,
                &store,
                &memory,
                &skills,
                &runtime.confirm_broker,
                &prefs,
                session_id,
                question,
                Vec::new(),
                cancel_flag,
            )
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    runtime.set_cancel_flag(None);

    match result {
        Ok(session) => {
            let answer = session
                .messages
                .iter()
                .rev()
                .find(|message| message.role == "assistant" && !message.content.trim().is_empty())
                .map(|message| message.content.clone())
                .unwrap_or_default();
            {
                let mut state = inner.assistant_state.lock();
                state.phase = AssistantPhase::Idle;
                state.cancelled = false;
                state.assistant_session_id = Some(session.id.clone());
                state.last_interaction_at = Some(Utc::now());
                state.last_answer = answer;
            }
            emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
            Ok(())
        }
        Err(error) if inner.assistant_state.lock().cancelled => {
            log::info!("[assistant] generation cancelled: {error}");
            finish_assistant_idle_silently(inner);
            Ok(())
        }
        Err(error) => {
            finish_assistant_with_error(inner, format!("回答失败: {error}"));
            Err(error)
        }
    }
}

pub(super) fn should_reset_assistant_session(
    last_interaction_at: Option<DateTime<Utc>>,
    reset_minutes: u32,
    now: DateTime<Utc>,
) -> bool {
    let Some(last) = last_interaction_at else {
        return false;
    };
    if reset_minutes == 0 {
        return false;
    }
    now.signed_duration_since(last).num_minutes() >= reset_minutes as i64
}

fn reset_assistant_session_if_expired(
    state: &mut AssistantPanelState,
    reset_minutes: u32,
    now: DateTime<Utc>,
) -> bool {
    if !should_reset_assistant_session(state.last_interaction_at, reset_minutes, now) {
        return false;
    }
    state.assistant_session_id = None;
    state.last_answer.clear();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn reset_time_starts_new_session_after_threshold() {
        let now = Utc::now();
        assert!(should_reset_assistant_session(
            Some(now - Duration::minutes(6)),
            5,
            now
        ));
    }

    #[test]
    fn reset_time_keeps_recent_session_and_zero_means_never() {
        let now = Utc::now();
        assert!(!should_reset_assistant_session(
            Some(now - Duration::minutes(4)),
            5,
            now
        ));
        assert!(!should_reset_assistant_session(
            Some(now - Duration::hours(3)),
            0,
            now
        ));
        assert!(!should_reset_assistant_session(None, 5, now));
    }

    #[test]
    fn open_panel_reset_clears_expired_session_state() {
        let now = Utc::now();
        let mut state = AssistantPanelState::default();
        state.assistant_session_id = Some("old-session".to_string());
        state.last_interaction_at = Some(now - Duration::minutes(6));
        state.last_answer = "旧回答".to_string();

        assert!(reset_assistant_session_if_expired(&mut state, 5, now));
        assert_eq!(state.assistant_session_id, None);
        assert!(state.last_answer.is_empty());
    }

    #[test]
    fn open_panel_reset_keeps_recent_session_state() {
        let now = Utc::now();
        let mut state = AssistantPanelState::default();
        state.assistant_session_id = Some("recent-session".to_string());
        state.last_interaction_at = Some(now - Duration::minutes(4));
        state.last_answer = "最近回答".to_string();

        assert!(!reset_assistant_session_if_expired(&mut state, 5, now));
        assert_eq!(
            state.assistant_session_id.as_deref(),
            Some("recent-session")
        );
        assert_eq!(state.last_answer, "最近回答");
    }

    #[test]
    fn hold_hotkey_pairs_press_and_release() {
        let mut state = AssistantPanelState::default();

        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Hold,
                AssistantHotkeyEvent::Pressed,
                &mut state,
            ),
            AssistantHotkeyAction::Begin
        );
        assert!(state.assistant_hotkey_hold_active);

        state.phase = AssistantPhase::Recording;
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Hold,
                AssistantHotkeyEvent::Released,
                &mut state,
            ),
            AssistantHotkeyAction::End
        );
        assert!(!state.assistant_hotkey_hold_active);
    }

    #[test]
    fn hold_hotkey_ignores_repeated_press_while_recording() {
        let mut state = AssistantPanelState::default();
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Hold,
                AssistantHotkeyEvent::Pressed,
                &mut state,
            ),
            AssistantHotkeyAction::Begin
        );

        state.phase = AssistantPhase::Recording;
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Hold,
                AssistantHotkeyEvent::Pressed,
                &mut state,
            ),
            AssistantHotkeyAction::Ignore
        );
        assert!(state.assistant_hotkey_hold_active);
    }

    #[test]
    fn hold_hotkey_ignores_unpaired_release() {
        let mut state = AssistantPanelState {
            phase: AssistantPhase::Recording,
            ..AssistantPanelState::default()
        };

        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Hold,
                AssistantHotkeyEvent::Released,
                &mut state,
            ),
            AssistantHotkeyAction::Ignore
        );
    }

    #[test]
    fn toggle_hotkey_keeps_press_to_start_press_to_submit() {
        let mut state = AssistantPanelState::default();
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Toggle,
                AssistantHotkeyEvent::Pressed,
                &mut state,
            ),
            AssistantHotkeyAction::Begin
        );

        state.phase = AssistantPhase::Recording;
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Toggle,
                AssistantHotkeyEvent::Released,
                &mut state,
            ),
            AssistantHotkeyAction::Ignore
        );
        assert_eq!(
            route_assistant_hotkey_edge(
                HotkeyMode::Toggle,
                AssistantHotkeyEvent::Pressed,
                &mut state,
            ),
            AssistantHotkeyAction::End
        );
    }
}
