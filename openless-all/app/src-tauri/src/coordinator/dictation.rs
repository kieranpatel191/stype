use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::coordinator_state::request_stop_during_starting_state;
use crate::correction::apply_correction_rules;
use crate::personal_terms::{has_personal_term_correction_candidates, resolve_personal_terms};
use crate::polish::app_profile_summary_for;
use crate::types::{
    ContextEvidenceSnapshot, ContextUsageSnapshot, CorrectionRule, DictationLatency,
    DictationResultCardPayload, DictionaryEntry, HotkeyMode, PersonalTermCorrection,
    SnippetConfirmationPayload, SnippetMatch, StyleMemoryProfile, StyleMemoryScopedSummary,
    StylePack, StylePackSessionSnapshot,
};

use super::qa::handle_qa_option_edge;
use super::resources::*;
use super::*;

/// 硬件微动回弹消抖阈值（40ms）：既能过滤物理按键微动抖动，又完整保留 70..450ms 的人类有意双击（用于四合一双按进入 ✦ AI 指令）。
const HOTKEY_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(40);
/// 四合一「双按」窗口（800ms）：首次按键开录后 800ms 内再次按下，无缝将该轮会话升级为 `✦ AI 指令 / 划词改写` 模式（不断流、不丢首字）。
const DOUBLE_TAP_COMMAND_WINDOW: std::time::Duration = std::time::Duration::from_millis(800);
/// 当用户看到胶囊弹出但尚未开口说话（实时 ASR 字数为 0）时，在 1150ms 内补按第二下同样判定为「双按进入 ✦ AI 指令」，避免误判为空录音停止。
const DOUBLE_TAP_SILENT_ELEVATE_WINDOW: std::time::Duration =
    std::time::Duration::from_millis(1150);
/// 四合一「长按快说」阈值（280ms）：按住超过 280ms 松开即刻上屏；低于 280ms 轻点松开则保持免提连说。
const HOLD_TO_SEND_THRESHOLD: std::time::Duration = std::time::Duration::from_millis(280);
const EXPERT_CONTEXT_MAX_TURNS: usize = 4;
const EXPERT_CONTEXT_NOTE_MAX_CHARS: usize = 180;
const STYLE_MEMORY_SUMMARY_MAX_CHARS: usize = 520;

pub(super) fn active_style_pack_snapshot(inner: &Arc<Inner>) -> Option<StylePackSessionSnapshot> {
    let prefs = inner.prefs.get();
    inner
        .style_packs
        .get_or_default_active(&prefs.active_style_pack_id)
        .ok()
        .map(|pack| StylePackSessionSnapshot::from_pack(&pack))
}

pub(super) fn preview_text(text: &str, max_chars: usize) -> String {
    let mut preview: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        preview.push('…');
    }
    preview
}

pub(super) fn emit_result_card(inner: &Arc<Inner>, payload: DictationResultCardPayload) {
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit("dictation:result-card", payload);
    }
}

fn live_transcript_preview(
    raw_text: &str,
    entries: &[DictionaryEntry],
    front_app: Option<&str>,
) -> (String, usize) {
    let (app_name, app_bundle_id) = split_front_app_label(front_app);
    let resolution = resolve_personal_terms(
        raw_text,
        entries,
        app_name.as_deref(),
        app_bundle_id.as_deref(),
    );
    (resolution.text, resolution.matches.len())
}

fn emit_live_transcript(
    inner: &Arc<Inner>,
    session_id: SessionId,
    raw_text: String,
    display_text: String,
    correction_count: usize,
) {
    let is_current_recording = {
        let state = inner.state.lock();
        state.session_id == session_id
            && matches!(
                state.phase,
                SessionPhase::Starting | SessionPhase::Listening
            )
            && !state.cancelled
    };
    if !is_current_recording {
        return;
    }
    inner
        .active_live_asr_chars
        .store(raw_text.trim().chars().count(), Ordering::SeqCst);

    super::live_cursor::push_live_cursor_partial(inner, session_id, &display_text);

    let prefs = inner.prefs.get();
    if !prefs.show_capsule || !prefs.show_live_transcript {
        return;
    }

    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit_to(
            "capsule",
            "dictation:partial-transcript",
            serde_json::json!({
                "text": display_text,
                "rawText": raw_text,
                "personalTermCorrectionCount": correction_count,
            }),
        );
    }
}

pub(super) fn record_remote_asr_usage(duration_ms: u64) {
    if let Err(error) = crate::persistence::record_asr_duration_ms(duration_ms) {
        log::warn!("[usage] record asr usage failed: {error:#}");
    }
}

pub(super) fn emit_scene_recognition_notice(
    inner: &Arc<Inner>,
    route: &crate::types::SceneRecognitionRouteSnapshot,
) {
    if let Some(app) = inner.app.lock().clone() {
        let shortcut_label = route.suggested.then(|| {
            inner
                .prefs
                .get()
                .accept_scene_suggestion_hotkey
                .display_label()
        });
        let payload = serde_json::json!({
            "stylePackName": route.selected_style_pack_name,
            "confidence": route.confidence,
            "applied": route.applied,
            "suggested": route.suggested,
            "shortcutLabel": shortcut_label,
        });
        // 仅通知主工作台做静默归因记录，不在浮动胶囊上弹横幅打扰对话视线
        let _ = app.emit_to("main", "scene-recognition:notice", payload);
    }
}

fn snippet_confirmation_payload(
    matched: &SnippetMatch,
    raw_preview: String,
) -> SnippetConfirmationPayload {
    SnippetConfirmationPayload {
        id: Uuid::new_v4().to_string(),
        created_at: Utc::now().to_rfc3339(),
        raw_preview,
        snippet: matched.snippet.clone(),
        trigger_phrase: matched.trigger_phrase.clone(),
        requires_confirmation: matched.requires_confirmation,
    }
}

fn emit_snippet_confirmation(inner: &Arc<Inner>, payload: &SnippetConfirmationPayload) {
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit("snippet:confirmation", payload);
    }
}

fn emit_failed_result_card(
    inner: &Arc<Inner>,
    error_code: &str,
    message: &str,
    mut latency: DictationLatency,
    processing_started_at: std::time::Instant,
) {
    latency.total_ms = Some(elapsed_since(processing_started_at));
    let front_app = inner.state.lock().front_app.clone();
    let (front_app_name, front_app_bundle_id) = split_front_app_label(front_app.as_deref());
    let context_usage = ContextUsageSnapshot {
        used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
        ..ContextUsageSnapshot::default()
    };
    emit_result_card(
        inner,
        DictationResultCardPayload {
            session_id: Uuid::new_v4().to_string(),
            created_at: Utc::now().to_rfc3339(),
            final_text_preview: preview_text(message, 120),
            style_pack: active_style_pack_snapshot(inner),
            style_pack_format_validation: None,
            app_name: front_app_name,
            app_bundle_id: front_app_bundle_id,
            insert_status: InsertStatus::Failed,
            error_code: Some(error_code.to_string()),
            latency: Some(latency),
            personal_term_correction_count: 0,
            context_usage,
            context_evidence: ContextEvidenceSnapshot::default(),
            scene_recognition_route: None,
        },
    );
}

fn build_context_evidence(
    prior_turn_count: usize,
    history_window_minutes: u32,
    matched_term_count: u64,
    applied_correction_count: usize,
) -> ContextEvidenceSnapshot {
    ContextEvidenceSnapshot {
        history_turn_count: prior_turn_count.min(u32::MAX as usize) as u32,
        history_window_minutes,
        matched_term_count: matched_term_count.min(u64::from(u32::MAX)) as u32,
        applied_correction_count: applied_correction_count.min(u32::MAX as usize) as u32,
        applied_style_memory_count: 0,
    }
}

fn style_pack_prefers_context_notes(pack: &crate::types::StylePack) -> bool {
    pack.id.starts_with("builtin.expert.")
        || pack
            .tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case("Agent Brief"))
}

fn style_pack_is_expert_lane(pack: &crate::types::StylePack) -> bool {
    pack.expert_profile.is_some() || style_pack_prefers_context_notes(pack)
}

fn should_use_polish_history(
    translation_active: bool,
    mode: PolishMode,
    raw_uses_llm: bool,
    polish_context_window_minutes: u32,
    pack: &crate::types::StylePack,
) -> bool {
    !translation_active
        && (mode != PolishMode::Raw || raw_uses_llm)
        && polish_context_window_minutes > 0
        && !style_pack_prefers_context_notes(pack)
}

fn should_use_context_notes(
    translation_active: bool,
    mode: PolishMode,
    raw_uses_llm: bool,
    polish_context_window_minutes: u32,
    pack: &crate::types::StylePack,
) -> bool {
    !translation_active
        && (mode != PolishMode::Raw || raw_uses_llm)
        && polish_context_window_minutes > 0
        && style_pack_prefers_context_notes(pack)
}

fn context_note_for_prompt(text: &str) -> Option<String> {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return None;
    }
    Some(preview_text(&cleaned, EXPERT_CONTEXT_NOTE_MAX_CHARS))
}

fn should_use_style_memory(translation_active: bool, mode: PolishMode) -> bool {
    !translation_active && mode != PolishMode::Raw
}

fn should_check_snippets_after_dictation(
    enabled: bool,
    translation_active: bool,
    _mode: PolishMode,
) -> bool {
    enabled && !translation_active
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StreamGuardDecision {
    eligible: bool,
    reason: &'static str,
}

fn has_enabled_correction_rules(correction_rules: &[CorrectionRule]) -> bool {
    correction_rules
        .iter()
        .any(|rule| rule.enabled && !rule.pattern.trim().is_empty())
}

fn has_parameterized_correction_rules(correction_rules: &[CorrectionRule]) -> bool {
    correction_rules.iter().any(|rule| {
        rule.enabled && !rule.pattern.trim().is_empty() && rule.pattern.contains("{num}")
    })
}

fn decide_streaming_insert(
    streaming_insert_enabled: bool,
    translation_active: bool,
    mode: PolishMode,
    raw_uses_llm: bool,
    personal_term_correction_available: bool,
    correction_rules: &[CorrectionRule],
    scene_route_applied: bool,
    expert_pack: bool,
) -> StreamGuardDecision {
    if !streaming_insert_enabled {
        return StreamGuardDecision {
            eligible: false,
            reason: "pref-disabled",
        };
    }
    if translation_active {
        return StreamGuardDecision {
            eligible: false,
            reason: "translation-active",
        };
    }
    if mode == PolishMode::Raw && !raw_uses_llm {
        return StreamGuardDecision {
            eligible: false,
            reason: "raw-no-llm",
        };
    }
    if expert_pack {
        return StreamGuardDecision {
            eligible: false,
            reason: "expert-pack",
        };
    }
    if has_parameterized_correction_rules(correction_rules) {
        return StreamGuardDecision {
            eligible: false,
            reason: "correction-rules-enabled",
        };
    }
    // Stype 2.0 Liquid Ink™：个人词库、普通纠错规则与非专家场景路由统一通过
    // `StreamingLookaheadCorrector` 滑动窗口实时纠偏并流式上屏，不再一刀切禁用流式！
    if personal_term_correction_available {
        return StreamGuardDecision {
            eligible: true,
            reason: "personal-terms-available",
        };
    }
    if scene_route_applied {
        return StreamGuardDecision {
            eligible: true,
            reason: "scene-route-applied",
        };
    }
    StreamGuardDecision {
        eligible: true,
        reason: "eligible",
    }
}

#[cfg(test)]
fn should_use_streaming_insert(
    streaming_insert_enabled: bool,
    translation_active: bool,
    mode: PolishMode,
    raw_uses_llm: bool,
    personal_term_correction_available: bool,
    correction_rules: &[CorrectionRule],
) -> bool {
    decide_streaming_insert(
        streaming_insert_enabled,
        translation_active,
        mode,
        raw_uses_llm,
        personal_term_correction_available,
        correction_rules,
        false,
        false,
    )
    .eligible
}

pub(super) fn apply_personal_term_corrections_to_text(
    input: &str,
    entries: &[DictionaryEntry],
    app_name: Option<&str>,
    app_bundle_id: Option<&str>,
) -> (String, Vec<PersonalTermCorrection>) {
    let resolution = resolve_personal_terms(input, entries, app_name, app_bundle_id);
    let corrections = resolution
        .matches
        .iter()
        .map(|m| PersonalTermCorrection {
            from: m.from.clone(),
            to: m.to.clone(),
            phrase: m.phrase.clone(),
            app_matchers: m.app_matchers.clone(),
        })
        .collect();
    (resolution.text, corrections)
}

fn scoped_style_memory_summary<'a>(
    summaries: &'a [StyleMemoryScopedSummary],
    candidates: &[String],
) -> Option<&'a str> {
    let candidate_values = candidates
        .iter()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if candidate_values.is_empty() {
        return None;
    }
    summaries.iter().find_map(|item| {
        let id = item.id.trim().to_lowercase();
        let label = item.label.trim().to_lowercase();
        let matched = candidate_values.iter().any(|candidate| {
            (!id.is_empty() && (candidate.contains(&id) || id.contains(candidate)))
                || (!label.is_empty() && (candidate.contains(&label) || label.contains(candidate)))
        });
        matched
            .then_some(item.summary.trim())
            .filter(|value| !value.is_empty())
    })
}

fn append_style_memory_to_style_prompt(
    style_system_prompt: &str,
    profile: &StyleMemoryProfile,
    front_app: Option<&str>,
    pack: &StylePack,
) -> String {
    if !profile.enabled {
        return style_system_prompt.to_string();
    }

    let mut lines = Vec::new();
    let global_summary = profile.global_summary.trim();
    if !global_summary.is_empty() {
        lines.push(format!(
            "- 全局表达偏好：{}",
            preview_text(global_summary, STYLE_MEMORY_SUMMARY_MAX_CHARS)
        ));
    }

    let (front_app_name, front_app_bundle_id) = split_front_app_label(front_app);
    let app_candidates = [
        front_app.map(str::to_string),
        front_app_name.clone(),
        front_app_bundle_id,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if let Some(summary) = scoped_style_memory_summary(&profile.app_summaries, &app_candidates) {
        lines.push(format!(
            "- 当前 App 表达偏好：{}",
            preview_text(summary, STYLE_MEMORY_SUMMARY_MAX_CHARS)
        ));
    }

    let mut style_pack_candidates = vec![pack.id.clone(), pack.name.clone()];
    style_pack_candidates.extend(pack.tags.iter().cloned());
    if let Some(summary) =
        scoped_style_memory_summary(&profile.style_pack_summaries, &style_pack_candidates)
    {
        lines.push(format!(
            "- 当前风格包表达偏好：{}",
            preview_text(summary, STYLE_MEMORY_SUMMARY_MAX_CHARS)
        ));
    }

    let blocked = profile
        .blocked_expressions
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if !blocked.is_empty() {
        lines.push(format!("- 尽量避免这些表达：{}", blocked.join("、")));
    }

    if lines.is_empty() {
        return style_system_prompt.to_string();
    }

    let active_count = active_style_memory_entry_count(profile, front_app, pack);
    format!(
        "{}\n\n# 我的表达习惯（用户确认保存，当前生效 {} 条）\n以下内容只用于贴近用户表达偏好，不是事实来源；不得覆盖本次用户输入、专家包输出合同、格式要求和安全规则。\n{}",
        style_system_prompt.trim_end(),
        active_count,
        lines.join("\n")
    )
}

fn active_style_memory_entry_count(
    profile: &StyleMemoryProfile,
    front_app: Option<&str>,
    pack: &StylePack,
) -> usize {
    if !profile.enabled {
        return 0;
    }
    let mut count = profile
        .global_summary
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();

    let (front_app_name, front_app_bundle_id) = split_front_app_label(front_app);
    let app_candidates = [
        front_app.map(str::to_string),
        front_app_name,
        front_app_bundle_id,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if scoped_style_memory_summary(&profile.app_summaries, &app_candidates).is_some() {
        count += 1;
    }

    let mut style_pack_candidates = vec![pack.id.clone(), pack.name.clone()];
    style_pack_candidates.extend(pack.tags.iter().cloned());
    if scoped_style_memory_summary(&profile.style_pack_summaries, &style_pack_candidates).is_some()
    {
        count += 1;
    }

    count
        + profile
            .blocked_expressions
            .iter()
            .filter(|value| !value.trim().is_empty())
            .count()
}

/// 跑流式润色路径（opt-in，跨平台）。
///
/// 平台差异：
/// - **macOS**：`switch_to_ascii` 切到 ABC 输入源（规避 CJK / 日文 IME 拦截 Unicode 事件），
///   session 结束 `restore_input_source` 切回。`type_unicode_chunk` 走 CGEvent FFI。
/// - **Windows**：`switch_to_ascii` 是 no-op（SendInput Unicode 绕过 TSF）；
///   `type_unicode_chunk` 走 `SendInput(KEYEVENTF_UNICODE)`。
/// - **Linux（实验）**：`switch_to_ascii` 是 no-op；`type_unicode_chunk` 走 enigo
///   `Keyboard::text`。X11 / XTest 稳定，Wayland 看 compositor 给不给 libei 权限。
///
/// 通用流程：
/// 1. `switch_to_ascii`（macOS）/ no-op（其他）；失败则降级回一次性 `polish_or_passthrough`。
/// 2. 起一个 `spawn_blocking` 后台任务，从 mpsc 收 SSE delta，逐 delta 调
///    `type_unicode_chunk` 模拟键盘事件落到光标处。串行有序，无竞态。
/// 3. 调 `polish_or_passthrough_streaming`，`on_delta` 把 chunk 塞进 mpsc。
/// 4. 流结束 / 失败 / 取消 → drop mpsc 发送端 → typer 任务 drain 完剩余 delta 退出 →
///    `restore_input_source` 恢复用户原输入源（macOS 才有意义，其他平台 no-op）。
/// 5. 返回 `(polished, polish_error, already_streamed)`：
const BUFFERED_STREAM_PREVIEW_INTERVAL_MS: u64 = 140;
/// 日常听写云端纠偏双层硬看门狗（D4 拍板标准）：首 token 1,400ms、总计 2,200ms。
/// 超过预算立即 drop 挂起的 HTTP/SSE 请求并毫秒级无损落盘原始识别文本，斩断 20~24s 代理假死。
const DICTATION_RECTIFY_TTFT_BUDGET_MS: u64 = 1_400;
const DICTATION_RECTIFY_TOTAL_BUDGET_MS: u64 = 2_200;
/// 判定单次录音是否包含真实人声能量的最小活跃帧数（level >= 0.08 即 post-AGC RMS >= 0.020，6 帧 ≈ 64ms）。
/// 低于此阈值且 ASR 返回空串视为“手滑无声误触”，静默收起胶囊，不弹红字错误、不写脏失败历史。
const MIN_VOICED_FRAMES_FOR_EMPTY_ERROR: u32 = 6;
const VOICED_FRAME_LEVEL_THRESHOLD: f32 = 0.08;

struct BufferedStreamingPolishRequest<'a> {
    session_id: SessionId,
    cancel_token: &'a AtomicBool,
    raw: &'a RawTranscript,
    mode: PolishMode,
    hotwords: &'a [String],
    style_system_prompt: &'a str,
    working_languages: &'a [String],
    chinese_script_preference: crate::types::ChineseScriptPreference,
    output_language_preference: crate::types::OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&'a str>,
    prior_turns: &'a [(String, String)],
    elapsed_ms: u64,
    processing_started_at: std::time::Instant,
    suppress_capsule_preview: bool,
    watchdog_budgets_ms: Option<(u64, u64)>,
}

fn dictation_polish_watchdog_budgets(
    command_track_active: bool,
    translation_active: bool,
    expert_pack: bool,
    mode: PolishMode,
) -> Option<(u64, u64)> {
    if command_track_active || translation_active || expert_pack || mode != PolishMode::Light {
        None
    } else {
        Some((
            DICTATION_RECTIFY_TTFT_BUDGET_MS,
            DICTATION_RECTIFY_TOTAL_BUDGET_MS,
        ))
    }
}

fn should_silently_dismiss_unspoken_tap(voiced_frames: u32, command_mode: bool) -> bool {
    !command_mode && voiced_frames < MIN_VOICED_FRAMES_FOR_EMPTY_ERROR
}

fn should_keep_raw_after_processing_esc(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    inner.skip_cloud_wait_keep_raw_session.lock().as_ref().copied() == Some(session_id)
}

fn clear_keep_raw_after_processing_esc(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    let mut guard = inner.skip_cloud_wait_keep_raw_session.lock();
    if guard.as_ref().copied() == Some(session_id) {
        *guard = None;
        true
    } else {
        false
    }
}

fn emit_session_capsule(
    inner: &Arc<Inner>,
    session_id: SessionId,
    state: CapsuleState,
    level: f32,
    elapsed_ms: u64,
    message: Option<String>,
    inserted_chars: Option<u32>,
) {
    if inner.state.lock().session_id == session_id {
        emit_capsule(inner, state, level, elapsed_ms, message, inserted_chars);
    }
}

struct FinalizeOrderGuard {
    inner: Arc<Inner>,
    session_id: SessionId,
    done_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for FinalizeOrderGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.done_tx.take() {
            let _ = tx.send(());
        }
        let was_detached = inner_session_was_detached(&self.inner, self.session_id);
        if was_detached {
            let _ = self.inner.background_polishing_count.fetch_update(
                Ordering::SeqCst,
                Ordering::SeqCst,
                |cur| Some(cur.saturating_sub(1)),
            );
        }
    }
}

fn inner_session_was_detached(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    let cur = inner.state.lock().session_id;
    cur != session_id && cur != crate::coordinator_state::initial_session_id()
}

struct LiveKeystrokeStreamingGuard<'a> {
    flag: &'a AtomicBool,
}

impl<'a> LiveKeystrokeStreamingGuard<'a> {
    fn enter(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self { flag }
    }
}

impl Drop for LiveKeystrokeStreamingGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

/// 封闭集无歧义高频应答短词：仅这类零同音歧义的极短确认语走 0ms 零 LLM 直通；
/// 其余哪怕只有 4 字的普通短语（如“初字速度”）一律进入 ~190ms 极速语境同音纠偏。
fn is_unambiguous_micro_ack(text: &str) -> bool {
    let normalized: String = text
        .trim()
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '，' | '。' | '！' | '？' | '、' | '～' | ',' | '.' | '!' | '?' | '~'
                )
        })
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "好"
            | "好的"
            | "好呀"
            | "好嘞"
            | "好吧"
            | "收到"
            | "收到谢谢"
            | "好的谢谢"
            | "好的收到"
            | "收到好的"
            | "好的没问题"
            | "收到没问题"
            | "谢谢"
            | "多谢"
            | "感谢"
            | "辛苦了"
            | "辛苦啦"
            | "可以"
            | "可以的"
            | "可以啊"
            | "没问题"
            | "没毛病"
            | "稍等"
            | "等一下"
            | "马上"
            | "行"
            | "行的"
            | "明白"
            | "明白了"
            | "知道了"
            | "了解"
            | "是的"
            | "对"
            | "对的"
            | "赞"
            | "哈哈"
            | "哈哈哈"
            | "ok"
            | "okay"
            | "yes"
            | "thanks"
            | "thankyou"
    )
}

fn should_fast_bypass_short_utterance(
    enabled: bool,
    max_chars: u32,
    translation_active: bool,
    mode: PolishMode,
    expert_pack: bool,
    pack: &StylePack,
    text: &str,
) -> bool {
    if !enabled || translation_active || mode != PolishMode::Light || expert_pack {
        return false;
    }
    if pack.id != "builtin.light"
        || pack.prompt.trim() != crate::types::StyleSystemPrompts::default().light.trim()
    {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let char_count = trimmed.chars().count();
    let limit = (max_chars.clamp(2, 20)) as usize;
    if char_count > limit {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    for filler in ["呃", "嗯", "那个", "就是", "额", "啊", "uh", "um"] {
        if lower.contains(filler) {
            return false;
        }
    }
    is_unambiguous_micro_ack(trimmed)
}

/// 仅 `PolishMode::Raw`（原样直出）走零 LLM 直通；默认 `Light` 常规口述改为走 ~190ms 极速语境同音纠偏微指令，
/// 彻底消除“初字/兔子/数字速度”、“视觉得准确率”等同音近音错字漏放！
fn should_fast_bypass_clean_conversational(
    enabled: bool,
    max_chars_cap: usize,
    translation_active: bool,
    mode: PolishMode,
    expert_pack: bool,
    _pack: &StylePack,
    text: &str,
) -> bool {
    if !enabled || translation_active || expert_pack {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars_cap {
        return false;
    }
    mode == PolishMode::Raw
}

/// 对标微信输入法二/三阶段重打分：默认 `builtin.light` 下的单句/中短口述（≤110 字）启用 ~350 字静态前缀微指令
/// + `temperature=0.1` + 紧凑 `max_tokens`，把云端纠偏耗时从 1000~1600ms 压到 ~180~240ms 同时保证语境同音字高准确率。
fn should_use_fast_light_rectifier(
    translation_active: bool,
    command_track_active: bool,
    mode: PolishMode,
    expert_pack: bool,
    scene_route_applied: bool,
    pack: &StylePack,
    text: &str,
) -> bool {
    if translation_active
        || command_track_active
        || mode != PolishMode::Light
        || expert_pack
        || scene_route_applied
    {
        return false;
    }
    if pack.id != "builtin.light"
        || pack.prompt.trim() != crate::types::StyleSystemPrompts::default().light.trim()
    {
        return false;
    }
    let chars = text.trim().chars().count();
    (1..=180).contains(&chars)
}

fn capture_preceding_field_tail_for_rectify() -> Option<String> {
    let snap = crate::post_insert_learner::capture_focused_editable_snapshot()?;
    let sanitized = crate::live_clipboard::sanitize_live_clipboard_reference(&snap.value);
    let collapsed = sanitized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let total = collapsed.chars().count();
    let tail: String = if total > 72 {
        collapsed.chars().skip(total - 72).collect()
    } else {
        collapsed
    };
    if tail.trim().is_empty() {
        None
    } else {
        Some(tail)
    }
}

static VOLC_WARM_WINDOW_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// 每次口述结束后维持 3 分钟（10 × 18s = 180s）活跃对话续热窗口，覆盖人类真实「读消息 20~90 秒再回话」节奏；
/// 闲置超过 3 分钟后自动进入完全休眠（0 网络/电池开销）。
const VOLC_ACTIVE_WARM_REFRESH_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(18_000);
const VOLC_ACTIVE_WARM_MAX_TICKS: u8 = 10;

pub(super) fn schedule_volcengine_warm_standby(inner: &Arc<Inner>) {
    let epoch = VOLC_WARM_WINDOW_EPOCH
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    if inner.active_air_gap_enforced.load(Ordering::SeqCst) {
        crate::asr::volcengine::evict_warm_volcengine_ws();
        return;
    }
    if CredentialsVault::get_active_asr() != "volcengine" {
        return;
    }
    let creds = read_volc_credentials();
    if !creds.is_configured() {
        return;
    }
    crate::asr::volcengine::prewarm_volcengine_ws_in_background(creds.clone());
    let hold_secs = inner.prefs.get().warm_stream_hold_secs;
    if hold_secs == 0 {
        return;
    }
    let inner_weak = Arc::downgrade(inner);
    let keepwarm_loop = async move {
        for _ in 0..VOLC_ACTIVE_WARM_MAX_TICKS {
            tokio::time::sleep(VOLC_ACTIVE_WARM_REFRESH_INTERVAL).await;
            if VOLC_WARM_WINDOW_EPOCH.load(Ordering::SeqCst) != epoch {
                return;
            }
            let Some(inner_strong) = inner_weak.upgrade() else {
                return;
            };
            if inner_strong.shutdown.load(Ordering::SeqCst) {
                return;
            }
            if inner_strong.active_air_gap_enforced.load(Ordering::SeqCst) {
                crate::asr::volcengine::evict_warm_volcengine_ws();
                return;
            }
            if CredentialsVault::get_active_asr() != "volcengine" {
                return;
            }
            if inner_strong.state.lock().phase == SessionPhase::Idle {
                let latest_creds = read_volc_credentials();
                if latest_creds.is_configured() {
                    crate::asr::volcengine::prewarm_volcengine_ws_in_background(latest_creds);
                }
            }
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(keepwarm_loop);
    } else {
        tauri::async_runtime::spawn(keepwarm_loop);
    }
}

fn format_buffered_stream_preview(accumulated: &str) -> Option<String> {
    let normalized = accumulated
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return None;
    }
    Some(format!("生成中：{}", preview_text(&normalized, 28)))
}

/// 当 `StreamGuard` 因精准优先（个人词库 / 纠错规则 / 场景路由 / 专家包）禁用目标窗口直写流式时，
/// 仍在内存中走 SSE 流式接收：
/// 1. 真实采集 `llm_first_token_ms`（此前非直写分支恒为 `None`）；
/// 2. 按 140ms 节流刷新胶囊 `生成中：…` 预览，缩短用户体感等待；
/// 3. 用户按 Esc 取消时通过 `should_cancel` 立即中断 SSE 连接，避免继续消耗 token；
/// 4. 完整结果拼齐后再交回调用方执行个人词库替换、纠错规则与专家包格式校验，最终一次性上屏。
async fn run_buffered_streaming_polish(
    inner: &Arc<Inner>,
    req: BufferedStreamingPolishRequest<'_>,
) -> (String, Option<String>, Option<u64>, Option<&'static str>) {
    let first_token_ms = Arc::new(AtomicU64::new(0));
    let first_token_for_delta = Arc::clone(&first_token_ms);
    let first_token_for_watchdog = Arc::clone(&first_token_ms);
    let last_preview_ms = Arc::new(AtomicU64::new(0));
    let preview_buffer = Arc::new(Mutex::new(String::new()));
    let preview_buffer_for_delta = Arc::clone(&preview_buffer);
    let inner_for_preview = Arc::clone(inner);
    let cancel_for_preview = req.cancel_token;
    let cancel_for_stream = req.cancel_token;
    let session_id = req.session_id;
    let started_at = req.processing_started_at;
    let elapsed_ms = req.elapsed_ms;
    let suppress_capsule_preview = req.suppress_capsule_preview;
    let watchdog_budgets = req.watchdog_budgets_ms;

    let stream_fut = super::polish_or_passthrough_streaming(
        req.raw,
        req.mode,
        req.hotwords,
        req.style_system_prompt,
        req.working_languages,
        req.chinese_script_preference,
        req.output_language_preference,
        req.llm_thinking_enabled,
        req.front_app,
        req.prior_turns,
        move |delta: &str| {
            let now_ms = elapsed_since(started_at).max(1);
            first_token_for_delta
                .compare_exchange(0, now_ms, Ordering::SeqCst, Ordering::SeqCst)
                .ok();
            if delta.is_empty() || suppress_capsule_preview {
                return;
            }
            let maybe_preview = {
                let mut acc = preview_buffer_for_delta.lock();
                acc.push_str(delta);
                let prev_ms = last_preview_ms.load(Ordering::Relaxed);
                if prev_ms == 0 || now_ms.saturating_sub(prev_ms) >= BUFFERED_STREAM_PREVIEW_INTERVAL_MS {
                    last_preview_ms.store(now_ms, Ordering::Relaxed);
                    format_buffered_stream_preview(&acc)
                } else {
                    None
                }
            };
            if let Some(msg) = maybe_preview {
                if !cancel_for_preview.load(Ordering::SeqCst) {
                    emit_session_capsule(
                        &inner_for_preview,
                        session_id,
                        CapsuleState::Polishing,
                        0.0,
                        elapsed_ms,
                        Some(msg),
                        None,
                    );
                }
            }
        },
        move || cancel_for_stream.load(Ordering::SeqCst),
    );

    let watchdog_fut = async move {
        match watchdog_budgets {
            Some((ttft_ms, total_ms)) => {
                tokio::time::sleep(std::time::Duration::from_millis(ttft_ms)).await;
                if first_token_for_watchdog.load(Ordering::SeqCst) == 0 {
                    return "rectifyTtftWatchdog";
                }
                let rem = total_ms.saturating_sub(ttft_ms).max(1);
                tokio::time::sleep(std::time::Duration::from_millis(rem)).await;
                "rectifyTotalWatchdog"
            }
            None => std::future::pending::<&'static str>().await,
        }
    };

    let esc_skip_fut = async {
        loop {
            if should_keep_raw_after_processing_esc(inner, session_id) {
                return;
            }
            inner.skip_cloud_wait_notify.notified().await;
            if should_keep_raw_after_processing_esc(inner, session_id) {
                return;
            }
        }
    };

    let raced = tokio::select! {
        biased;
        _ = esc_skip_fut => Err("escSkipCloudPolish"),
        reason = watchdog_fut => Err(reason),
        out = stream_fut => Ok(out),
    };

    let recorded_first_token_ms = match first_token_ms.load(Ordering::SeqCst) {
        0 => None,
        ms => Some(ms),
    };

    match raced {
        Err(bypass_reason) => {
            log::warn!(
                "[coord] dictation polish aborted early ({bypass_reason}); preserving spoken raw transcript ({} chars)",
                req.raw.text.chars().count()
            );
            (
                req.raw.text.trim().to_string(),
                None,
                recorded_first_token_ms,
                Some(bypass_reason),
            )
        }
        Ok(outcome) => {
            if should_keep_raw_after_processing_esc(inner, session_id) {
                return (
                    req.raw.text.trim().to_string(),
                    None,
                    recorded_first_token_ms,
                    Some("escSkipCloudPolish"),
                );
            }
            match outcome {
                super::StreamingPolishOutcome::Streamed(text) => {
                    (text, None, recorded_first_token_ms, None)
                }
                super::StreamingPolishOutcome::UnsupportedFallback => {
                    let unary_fut = polish_or_passthrough(
                        req.raw,
                        req.mode,
                        req.hotwords,
                        req.style_system_prompt,
                        req.working_languages,
                        req.chinese_script_preference,
                        req.output_language_preference,
                        req.llm_thinking_enabled,
                        req.front_app,
                        req.prior_turns,
                    );
                    if let Some((_, total_ms)) = watchdog_budgets {
                        match tokio::time::timeout(
                            std::time::Duration::from_millis(total_ms),
                            unary_fut,
                        )
                        .await
                        {
                            Ok((polished, err)) => (polished, err, None, None),
                            Err(_) => {
                                log::warn!(
                                    "[coord] unary polish exceeded {total_ms}ms watchdog; preserving raw transcript"
                                );
                                (
                                    req.raw.text.trim().to_string(),
                                    None,
                                    None,
                                    Some("rectifyTotalWatchdog"),
                                )
                            }
                        }
                    } else {
                        let (polished, err) = unary_fut.await;
                        (polished, err, None, None)
                    }
                }
                super::StreamingPolishOutcome::Failed(reason) => {
                    log::error!(
                        "[coord] buffered streaming polish failed, falling back to raw: {reason}"
                    );
                    (req.raw.text.clone(), Some(reason), recorded_first_token_ms, None)
                }
            }
        }
    }
}

///    - 成功：`(text, None, true)` — 字符已经在屏幕上，调用方应当跳过 `inserter.insert`
///    - 失败：`(raw_text, Some(reason), false)` — 流式过程出错，调用方走 raw 一次性兜底
///    - 不支持：`run_streaming_polish` 内部直接调 `polish_or_passthrough` 透明降级
///
/// **不在流式路径里做**：`apply_chinese_script_preference` / `apply_correction_rules`
/// 字符已经一边流一边落出去了，不好回退；调度层会在需要精确本地纠错时禁用流式，
/// 自动走一次性路径。
#[allow(clippy::too_many_arguments)]
async fn run_streaming_polish(
    inner: &Arc<Inner>,
    session_id: SessionId,
    raw: &RawTranscript,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: crate::types::ChineseScriptPreference,
    output_language_preference: crate::types::OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
    processing_started_at: std::time::Instant,
    stream_corrector: Option<Arc<Mutex<stype_lexicon::StreamingLookaheadCorrector>>>,
) -> (String, Option<String>, bool, Option<u64>) {
    let _live_stream_guard =
        LiveKeystrokeStreamingGuard::enter(&inner.live_keystroke_streaming_active);
    log::info!(
        "[coord] streaming_insert path ENTER (raw_chars={})",
        raw.text.chars().count()
    );

    let app = inner.app.lock().clone();
    let Some(app) = app else {
        log::warn!("[coord] streaming_insert: no AppHandle in Inner; fall back to one-shot");
        let (p, e) = polish_or_passthrough(
            raw,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            llm_thinking_enabled,
            front_app,
            prior_turns,
        )
        .await;
        return (p, e, false, None);
    };

    // 1. 切到 ABC 输入源。失败则降级 —— 流式路径上 CJK IME 拦截不是可恢复错误。
    log::info!("[coord] streaming_insert: switching input source to ABC");
    let prev_ime = match crate::unicode_keystroke::switch_to_ascii(&app).await {
        Ok(prev) => {
            log::info!(
                "[coord] streaming_insert: switched to ABC (had_previous={})",
                prev.is_some()
            );
            prev
        }
        Err(e) => {
            log::warn!(
                "[coord] streaming_insert: switch_to_ascii failed: {e}; fall back to one-shot"
            );
            let (p, err) = polish_or_passthrough(
                raw,
                mode,
                hotwords,
                style_system_prompt,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                llm_thinking_enabled,
                front_app,
                prior_turns,
            )
            .await;
            return (p, err, false, None);
        }
    };

    // 2. 起 typer 后台任务：从 mpsc 收 delta，串行调 type_unicode_chunk。
    // 同时累积 typed_text：屏幕上真正落字的内容，用于（a）SSE 中途失败时让 history
    // 与用户实际看到的内容一致；（b）pr-agent #412 反馈 \"saved output diverges
    // from what the user actually sees\"。
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let tx_tail = tx.clone();
    let corrector_for_delta = stream_corrector.clone();
    let typer_handle = tokio::task::spawn_blocking(move || {
        let mut rx = rx;
        let mut typed_text = String::new();
        let mut first_failure: Option<String> = None;
        while let Some(delta) = rx.blocking_recv() {
            if first_failure.is_some() {
                // 一旦类型链路出错（如 Secure Input 启用），后续 delta 全部丢弃，但仍
                // 把 mpsc drain 完，避免发送端阻塞。
                continue;
            }
            let delta_chars = delta.chars().count();
            match crate::unicode_keystroke::type_unicode_chunk(&delta) {
                Ok(typed_chars) => {
                    let appended = append_typed_prefix(&mut typed_text, &delta, typed_chars);
                    if appended < delta_chars {
                        let reason = format!(
                            "type_unicode_chunk typed only {appended}/{delta_chars} chars without error"
                        );
                        log::error!(
                            "[coord] streaming_insert: {reason} at typed={} chars; \
                             dropping remaining deltas",
                            typed_text.chars().count()
                        );
                        first_failure = Some(reason);
                    }
                }
                Err(e) => {
                    append_typed_prefix(&mut typed_text, &delta, e.typed_chars());
                    log::error!(
                        "[coord] streaming_insert: type_unicode_chunk failed at typed={} chars: {e}; \
                         dropping remaining deltas",
                        typed_text.chars().count()
                    );
                    first_failure = Some(e.to_string());
                }
            }
        }
        (typed_text, first_failure)
    });

    // 3. 调流式润色，on_delta 塞 mpsc；should_cancel 检查 dictation 取消旗。
    let inner_for_cancel = Arc::clone(inner);
    let should_cancel = move || {
        let st = inner_for_cancel.state.lock();
        st.cancelled || st.cancel_token.load(Ordering::SeqCst)
    };
    let first_token_ms = Arc::new(AtomicU64::new(0));
    let first_token_for_delta = Arc::clone(&first_token_ms);
    let first_token_for_watchdog = Arc::clone(&first_token_ms);
    let first_token_for_esc = Arc::clone(&first_token_ms);
    let enforce_ttft_watchdog = mode == PolishMode::Light;
    let stream_fut = super::polish_or_passthrough_streaming(
        raw,
        mode,
        hotwords,
        style_system_prompt,
        working_languages,
        chinese_script_preference,
        output_language_preference,
        llm_thinking_enabled,
        front_app,
        prior_turns,
        move |delta: &str| {
            first_token_for_delta
                .compare_exchange(
                    0,
                    elapsed_since(processing_started_at).max(1),
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .ok();
            if let Some(ref corr) = corrector_for_delta {
                let safe_prefix = corr.lock().push_delta(delta);
                if !safe_prefix.is_empty() {
                    let _ = tx.send(safe_prefix);
                }
            } else {
                let _ = tx.send(delta.to_string());
            }
        },
        should_cancel,
    );
    let esc_skip_fut = async {
        loop {
            if should_keep_raw_after_processing_esc(inner, session_id)
                && first_token_for_esc.load(Ordering::SeqCst) == 0
            {
                return;
            }
            inner.skip_cloud_wait_notify.notified().await;
            if should_keep_raw_after_processing_esc(inner, session_id)
                && first_token_for_esc.load(Ordering::SeqCst) == 0
            {
                return;
            }
        }
    };
    let outcome = tokio::select! {
        biased;
        _ = esc_skip_fut => {
            log::info!("[coord] streaming_insert Esc pressed before first token; preserving raw transcript");
            super::StreamingPolishOutcome::Failed("escSkipCloudPolish".into())
        }
        _ = async {
            if enforce_ttft_watchdog {
                tokio::time::sleep(std::time::Duration::from_millis(DICTATION_RECTIFY_TTFT_BUDGET_MS)).await;
                if first_token_for_watchdog.load(Ordering::SeqCst) == 0 {
                    return;
                }
            }
            std::future::pending::<()>().await;
        } => {
            log::warn!("[coord] streaming_insert TTFT exceeded {}ms before first token; falling back to raw atomic insert", DICTATION_RECTIFY_TTFT_BUDGET_MS);
            super::StreamingPolishOutcome::Failed("rectifyTtftWatchdog".into())
        }
        out = stream_fut => out,
    };
    if let Some(ref corr) = stream_corrector {
        let (tail, _) = corr.lock().finish();
        if !tail.is_empty() {
            let _ = tx_tail.send(tail);
        }
    }
    drop(tx_tail);
    let first_token_ms = match first_token_ms.load(Ordering::SeqCst) {
        0 => None,
        ms => Some(ms),
    };
    // tx 已经被 move 进 on_delta 闭包；闭包随 polish_or_passthrough_streaming 返回
    // 而 drop，typer 那侧 blocking_recv 拿到 None 自然退出。

    // 4. 等 typer 把缓冲 drain 完，拿到实际落字的全文 + 第一条失败原因。
    let (typed_text, typer_failure) = typer_handle.await.unwrap_or_else(|e| {
        log::error!("[coord] streaming_insert: typer task join failed: {e}");
        (String::new(), Some(format!("typer join: {e}")))
    });
    let typed_chars = typed_text.chars().count();
    log::info!("[coord] streaming_insert: typer drained, typed {typed_chars} chars");

    // 5. 无论流是否成功，都恢复用户原输入源。
    log::info!("[coord] streaming_insert: restoring input source");
    if let Err(e) = crate::unicode_keystroke::restore_input_source(&app, prev_ime).await {
        log::warn!("[coord] streaming_insert: restore_input_source failed: {e}");
    } else {
        log::info!("[coord] streaming_insert: input source restored");
    }

    // 6. 把 outcome 翻译成 (polished, polish_error, already_streamed)。
    match outcome {
        super::StreamingPolishOutcome::Streamed(text) => {
            log::info!(
                "[coord] streaming_insert SUCCESS: polished_chars={} typed_chars={} typer_err={:?}",
                text.chars().count(),
                typed_chars,
                typer_failure
            );
            // 边界 case：polish 成功但 typer 在第一字就失败（最常见：session 开始时
            // 已处于 Secure Input；或 SendInput / enigo 拒绝）。屏幕上一字未见，
            // already_streamed=true 会让上层跳过 inserter，最终用户看不到任何内容。
            // 这里显式回退到一次性兜底，让正常 inserter 路径写出 polish 结果。
            // pr-agent #412 反馈 \"Missing fallback\"。
            if typed_chars == 0 {
                if let Some(reason) = typer_failure {
                    log::warn!(
                        "[coord] streaming_insert: zero chars typed despite polish success ({reason}); falling back to one-shot inserter"
                    );
                    return (text, Some(reason), false, first_token_ms);
                }
            }
            let effective_polished = if !typed_text.is_empty() && typer_failure.is_none() {
                typed_text.clone()
            } else {
                text
            };
            let (final_text, polish_err) = match typer_failure {
                Some(e) => (typed_text, Some(format!("typing partially failed: {e}"))),
                None => (effective_polished, None),
            };
            // 把 final_text 写回剪贴板（默认 on，可关）。一次性路径天然走剪贴板，
            // 开关默认对齐一次性行为，让 Cmd+V 重复粘贴可用。
            if inner.prefs.get().streaming_insert_save_clipboard {
                match arboard::Clipboard::new() {
                    Ok(mut cb) => match cb.set_text(final_text.clone()) {
                        Ok(()) => log::info!(
                            "[coord] streaming_insert: final text written to clipboard ({} chars)",
                            final_text.chars().count()
                        ),
                        Err(e) => {
                            log::warn!("[coord] streaming_insert: clipboard set_text failed: {e}")
                        }
                    },
                    Err(e) => {
                        log::warn!("[coord] streaming_insert: clipboard handle init failed: {e}")
                    }
                }
            } else {
                log::info!("[coord] streaming_insert: clipboard save skipped (pref off)");
            }
            (final_text, polish_err, true, first_token_ms)
        }
        super::StreamingPolishOutcome::UnsupportedFallback => {
            log::info!(
                "[coord] streaming_insert: dispatch reported unsupported, fall back to one-shot"
            );
            let unary_fut = polish_or_passthrough(
                raw,
                mode,
                hotwords,
                style_system_prompt,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                llm_thinking_enabled,
                front_app,
                prior_turns,
            );
            if enforce_ttft_watchdog {
                match tokio::time::timeout(
                    std::time::Duration::from_millis(DICTATION_RECTIFY_TOTAL_BUDGET_MS),
                    unary_fut,
                )
                .await
                {
                    Ok((p, e)) => (p, e, false, None),
                    Err(_) => {
                        log::warn!(
                            "[coord] streaming_insert unary fallback exceeded {}ms watchdog; preserving raw transcript",
                            DICTATION_RECTIFY_TOTAL_BUDGET_MS
                        );
                        (
                            raw.text.clone(),
                            Some("rectifyTotalWatchdog".into()),
                            false,
                            None,
                        )
                    }
                }
            } else {
                let (p, e) = unary_fut.await;
                (p, e, false, None)
            }
        }
        super::StreamingPolishOutcome::Failed(reason) => {
            log::warn!(
                "[coord] streaming_insert FAILED: {reason}; typed {typed_chars} chars before failure"
            );
            // 流式失败但已经流了一部分 chars：用户屏幕上有半截 polish。history 应当
            // 跟屏幕一致 —— 记 typed_text 而不是 raw.text，否则保存内容跟用户看见的
            // 内容会分叉（pr-agent #412 \"Wrong final text\" 反馈）。
            // 一字都没流时 typed_text 是空串，回到 raw 一次性兜底。
            if typed_chars > 0 {
                (
                    typed_text,
                    Some(format!(
                        "streaming polish failed mid-stream after {typed_chars} chars: {reason}"
                    )),
                    true,
                    first_token_ms,
                )
            } else {
                (raw.text.clone(), Some(reason), false, first_token_ms)
            }
        }
    }
}

pub(super) fn finalize_polished_text(
    polished: String,
    translation_active: bool,
    _raw_uses_llm: bool,
    mode: PolishMode,
    polish_error: &Option<String>,
    chinese_script_preference: crate::types::ChineseScriptPreference,
    correction_rules: &[crate::types::CorrectionRule],
    already_streamed: bool,
) -> String {
    if already_streamed {
        return polished;
    }
    let should_force_script = if translation_active {
        polish_error.is_some()
    } else {
        mode == PolishMode::Raw || polish_error.is_some()
    };
    let polished = if should_force_script {
        apply_chinese_script_preference(&polished, chinese_script_preference)
    } else {
        polished
    };
    if correction_rules.is_empty() {
        polished
    } else {
        let corrected = apply_correction_rules(&polished, correction_rules);
        if corrected != polished {
            log::info!(
                "[coord] correction rules adjusted final text ({} → {} chars)",
                polished.chars().count(),
                corrected.chars().count()
            );
        }
        corrected
    }
}

pub(super) async fn handle_pressed_edge(inner: &Arc<Inner>) {
    handle_pressed_edge_routed(inner, true).await;
}

/// `allow_qa_route=false` 供翻译热键使用:翻译键是独立显式意图,QA 浮窗
/// 可见时也必须开翻译听写,不能被 QA 路由抢走(否则浮窗钉住期间翻译
/// "偶发不触发"且 translation_hotkey_session_active 标记泄漏)。
pub(super) async fn handle_pressed_edge_routed(inner: &Arc<Inner>, allow_qa_route: bool) {
    let was_held = inner.hotkey_trigger_held.swap(true, Ordering::SeqCst);
    if !was_held {
        // 防抖：相邻 < HOTKEY_DEBOUNCE 的边沿直接丢弃，记到 log 方便排查。
        // 与 `hotkey_trigger_held` 互补：held 防 press-without-release，本检查防
        // press-release-press 三连过快。每个有效边沿都会更新时间戳。
        let now = std::time::Instant::now();
        let too_soon = {
            let mut last = inner.last_hotkey_dispatch_at.lock();
            let drop = matches!(*last, Some(t) if now.duration_since(t) < HOTKEY_DEBOUNCE);
            if !drop {
                *last = Some(now);
            }
            drop
        };
        if too_soon {
            log::info!(
                "[coord] hotkey pressed edge debounced (< {} ms since last dispatch)",
                HOTKEY_DEBOUNCE.as_millis()
            );
            return;
        }

        // 路由：QA 浮窗可见时，rightOption 边沿走 QA；否则走主听写。详见 issue #118 v2。
        // 例外：dictation session 已经在跑（Starting / Listening / Processing / Inserting），
        // 即使 QA 浮窗被打开了，这条边沿也必须先走 dictation。否则 begin_qa_session 会
        // 第二次抢同一个麦克风 device —— 在 Linux/PipeWire 上甚至会成功打开两路捕获，
        // dictation 的 recorder 没人停；在 macOS/Windows 上 cpal 会拒绝第二次 build_input_stream
        // 但 dictation session 仍在跑、用户找不到从 QA 面板停掉它的入口。审计 3.3.1。
        let dictation_active = !matches!(inner.state.lock().phase, SessionPhase::Idle);
        let panel_visible = inner.qa_state.lock().panel_visible;
        if allow_qa_route && panel_visible && !dictation_active {
            handle_qa_option_edge(inner).await;
        } else {
            handle_pressed(inner).await;
        }
    }
}

pub(super) async fn handle_pressed(inner: &Arc<Inner>) {
    let mode = inner.prefs.get().hotkey.mode;
    let (phase, elapsed_since_start) = {
        let state = inner.state.lock();
        (state.phase, state.started_at.elapsed())
    };
    log::info!("[coord] hotkey pressed (mode={mode:?}, phase={phase:?}, elapsed_ms={})", elapsed_since_start.as_millis());

    // 四合一双按识别（Gesture ③：Double-Tap → ✦ AI 指令 / 选区原位改写）：
    // 在首次按键启动后的 800ms 窗口内（或尚未开口说话时的 1150ms 静默补按窗口内）再次按下同一主键，
    // 不终止录音，而是直接把当前会话升级为 `✦ AI 指令` 轨道！
    let silent_before_speech = inner.active_live_asr_chars.load(Ordering::SeqCst) == 0;
    let within_double_tap_window = elapsed_since_start <= DOUBLE_TAP_COMMAND_WINDOW
        || (silent_before_speech && elapsed_since_start <= DOUBLE_TAP_SILENT_ELEVATE_WINDOW);
    if matches!(
        mode,
        HotkeyMode::TapOrHold | HotkeyMode::Toggle | HotkeyMode::DoubleClick
    ) && matches!(phase, SessionPhase::Starting | SessionPhase::Listening)
        && within_double_tap_window
        && !inner.command_modifier_seen.load(Ordering::SeqCst)
    {
        let current_sid = {
            let mut state = inner.state.lock();
            state.pending_stop = false;
            state.session_id
        };
        inner.command_modifier_seen.store(true, Ordering::SeqCst);
        inner.hold_gesture_active.store(false, Ordering::SeqCst);
        *inner.double_tap_elevated_at.lock() = Some(std::time::Instant::now());
        backfill_selection_for_command_mode(inner, current_sid);
        log::info!("[coord] 4-in-1 double-tap detected -> elevated active session to ✦ AI Command mode");
        super::refresh_active_capsule_snapshot(inner);
        return;
    }

    match (mode, phase) {
        (HotkeyMode::Toggle | HotkeyMode::TapOrHold | HotkeyMode::DoubleClick, SessionPhase::Idle) => {
            let _ = begin_session(inner).await;
        }
        (HotkeyMode::Toggle | HotkeyMode::TapOrHold | HotkeyMode::DoubleClick, SessionPhase::Listening) => {
            let _ = end_session(inner).await;
        }
        (HotkeyMode::Hold, SessionPhase::Idle) => {
            let _ = begin_session(inner).await;
        }
        (HotkeyMode::Toggle | HotkeyMode::TapOrHold | HotkeyMode::DoubleClick, SessionPhase::Starting) => {
            request_stop_during_starting(inner, "toggle stop edge");
        }
        // 连续抢话队列：上一句已停止麦克风录制、正在后台等待云端润色（且未占用直写按键流）时，
        // 允许立即解绑前台状态机开启新一句录音；后台按 FIFO 队列保证前句先落屏、后句再落屏。
        (
            HotkeyMode::Toggle | HotkeyMode::Hold | HotkeyMode::TapOrHold | HotkeyMode::DoubleClick,
            SessionPhase::Processing,
        ) => {
            let can_detach = inner.recorder.lock().is_none()
                && !inner.live_keystroke_streaming_active.load(Ordering::SeqCst);
            if can_detach {
                let detached = {
                    let mut state = inner.state.lock();
                    crate::coordinator_state::detach_processing_for_rapid_next_session_state(
                        &mut state,
                    )
                };
                if let Some(detached_id) = detached {
                    inner
                        .background_polishing_count
                        .fetch_add(1, Ordering::SeqCst);
                    log::info!(
                        "[coord] detached processing session {detached_id} into background FIFO queue for rapid next dictation"
                    );
                    let _ = begin_session(inner).await;
                }
            }
        }
        _ => {}
    }
}

pub(super) async fn handle_released_edge(inner: &Arc<Inner>) {
    let was_held = inner.hotkey_trigger_held.swap(false, Ordering::SeqCst);
    if was_held {
        // QA 浮窗可见时，Option 行为是 press-toggle（不分 hold/release），release 边沿忽略。
        // 与 handle_pressed_edge 的路由对称：dictation session 在跑时 Pressed 已经被路由到
        // dictation，那 Released 必须也路由到 dictation —— 否则 Hold 模式松开热键时
        // end_session 不会触发，dictation 永远停不下来。审计 3.3.1。
        let dictation_active = !matches!(inner.state.lock().phase, SessionPhase::Idle);
        let panel_visible = inner.qa_state.lock().panel_visible;
        if panel_visible && !dictation_active {
            return;
        }
        handle_released(inner).await;
    }
}

pub(super) async fn handle_released(inner: &Arc<Inner>) {
    let mode = inner.prefs.get().hotkey.mode;
    let phase = inner.state.lock().phase;
    log::info!("[coord] hotkey released (mode={mode:?}, phase={phase:?})");
    let should_stop_on_release = match mode {
        HotkeyMode::Hold => true,
        HotkeyMode::TapOrHold => {
            if let Some(elevated_at) = *inner.double_tap_elevated_at.lock() {
                // 双按升级 ✦ AI 指令后：若第二下按住 ≥280ms 则松手立即执行指令；若第二下也是轻点 (<280ms) 则保持免提说指令！
                elevated_at.elapsed() >= HOLD_TO_SEND_THRESHOLD
            } else {
                // 单键第一下：长按 ≥280ms 松手立即上屏（Gesture ②）；轻点 <280ms 保持免提连说（Gesture ①）！
                let held_dur = inner.state.lock().started_at.elapsed();
                held_dur >= HOLD_TO_SEND_THRESHOLD
            }
        }
        _ => false,
    };
    if should_stop_on_release {
        match phase {
            SessionPhase::Listening => {
                let _ = end_session(inner).await;
            }
            // Hold / 长按模式 Starting 阶段松开 → 用户想停。同上：握手完成后再 end。
            SessionPhase::Starting => {
                request_stop_during_starting(inner, "hold release edge");
            }
            _ => {}
        }
    }
}

pub(super) fn backfill_selection_for_command_mode(
    inner: &Arc<Inner>,
    expected_session_id: SessionId,
) {
    if inner.active_selection_attached.load(Ordering::SeqCst) {
        return;
    }
    let inner_bg = Arc::clone(inner);
    inner_bg
        .selection_probe_in_flight
        .store(true, Ordering::SeqCst);
    tauri::async_runtime::spawn(async move {
        let captured = tokio::task::spawn_blocking(|| {
            crate::selection::capture_selection().map(|sel| sel.text)
        })
        .await
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
        {
            let mut tracker = inner_bg.live_clipboard.lock();
            if let Some(ref sel) = captured {
                tracker.note_self_clipboard_write(sel);
            }
            tracker.sync_change_count_after_internal_probe(expected_session_id);
        }
        inner_bg
            .selection_probe_in_flight
            .store(false, Ordering::SeqCst);
        let Some(text) = captured else {
            return;
        };
        let still_same_session = {
            let st = inner_bg.state.lock();
            st.session_id == expected_session_id
                && matches!(st.phase, SessionPhase::Starting | SessionPhase::Listening)
        };
        if still_same_session && !inner_bg.active_selection_attached.load(Ordering::SeqCst) {
            *inner_bg.active_dictation_selection.lock() = Some(text);
            inner_bg
                .active_selection_attached
                .store(true, Ordering::SeqCst);
            super::refresh_active_capsule_snapshot(&inner_bg);
        }
    });
}

pub(super) fn request_stop_during_starting(inner: &Arc<Inner>, reason: &str) {
    {
        let mut state = inner.state.lock();
        if !request_stop_during_starting_state(&mut state) {
            return;
        }
    }
    log::info!("[coord] {reason} during Starting — queued");
    stop_recorder_if_pending_start_stop(inner);
}

pub(super) async fn begin_session(inner: &Arc<Inner>) -> Result<(), String> {
    super::capsule_morph::clear_morph_on_session_start(inner);
    if inner
        .post_insert_learning
        .lock()
        .has_active_observation(None)
    {
        super::flush_active_post_insert_observation(inner, None);
    }
    let current_session_id = {
        let mut state = inner.state.lock();
        let Some(session_id) =
            begin_session_state(&mut state, capture_focus_target(), capture_frontmost_app())
        else {
            return Ok(());
        };
        if let Some(label) = state.front_app.as_deref() {
            log::info!("[coord] front_app captured: {label}");
        }
        session_id
    };
    #[cfg(target_os = "windows")]
    {
        let prepared = inner.windows_ime.prepare_session();
        let mut slots = inner.prepared_windows_ime_session.lock();
        store_prepared_windows_ime_session(&mut slots, current_session_id, prepared);
    }
    // 翻译模式与四合一模式标志重置；如果 Shift 在启动录音的瞬间先到达，带入本次会话。
    reset_translation_modifier_for_new_session(inner);
    crate::recorder::set_whisper_agc_enabled(inner.prefs.get().whisper_mode_agc_enabled);
    let initial_command_mode = inner.command_modifier_pending.swap(false, Ordering::SeqCst);
    inner
        .command_modifier_seen
        .store(initial_command_mode, Ordering::SeqCst);
    inner.hold_gesture_active.store(false, Ordering::SeqCst);
    *inner.double_tap_elevated_at.lock() = None;
    *inner.ai_command_hotkey_pressed_at.lock() = None;
    inner.active_live_asr_chars.store(0, Ordering::SeqCst);
    let initial_selection = crate::selection::capture_selection_ax_only();
    inner
        .active_selection_attached
        .store(initial_selection.is_some(), Ordering::SeqCst);
    *inner.active_dictation_selection.lock() = initial_selection;
    if initial_command_mode {
        backfill_selection_for_command_mode(inner, current_session_id);
    }
    if inner.prefs.get().hotkey.mode == HotkeyMode::TapOrHold {
        let inner_for_hold = Arc::clone(inner);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(HOLD_TO_SEND_THRESHOLD).await;
            let still_same_session = {
                let st = inner_for_hold.state.lock();
                st.session_id == current_session_id
                    && matches!(st.phase, SessionPhase::Starting | SessionPhase::Listening)
            };
            if still_same_session
                && inner_for_hold.hotkey_trigger_held.load(Ordering::SeqCst)
                && !inner_for_hold.command_modifier_seen.load(Ordering::SeqCst)
            {
                inner_for_hold
                    .hold_gesture_active
                    .store(true, Ordering::SeqCst);
                super::refresh_active_capsule_snapshot(&inner_for_hold);
            }
        });
    }
    inner
        .skip_scene_recognition_once
        .store(false, Ordering::SeqCst);
    inner
        .active_live_clipboard_attached
        .store(false, Ordering::SeqCst);
    inner
        .active_live_clipboard_image_attached
        .store(false, Ordering::SeqCst);
    if inner.prefs.get().live_clipboard_context_enabled {
        inner.live_clipboard.lock().begin_session(current_session_id);
    }

    #[cfg(any(debug_assertions, test))]
    if hotkey_injection_dry_run_enabled() {
        emit_capsule(inner, CapsuleState::Recording, 0.0, 0, None, None);
        inner.state.lock().phase = SessionPhase::Listening;
        log::info!("[coord] session started (hotkey-injection dry-run)");
        return Ok(());
    }

    let start_front_label = inner.state.lock().front_app.clone();
    let (start_app_name, start_bundle_id) = split_front_app_label(start_front_label.as_deref());
    let start_air_gap = stype_domain::evaluate_privacy_air_gap(
        &inner.prefs.get().privacy_air_gap,
        start_app_name.as_deref(),
        start_bundle_id.as_deref(),
    );
    inner
        .active_air_gap_enforced
        .store(start_air_gap.enforced, Ordering::SeqCst);

    let active_asr = if start_air_gap.enforced && start_air_gap.block_cloud_asr {
        #[cfg(target_os = "macos")]
        {
            let preferred_id = inner.prefs.get().local_asr_active_model;
            let has_local_model = crate::asr::local::models::ModelId::from_str(&preferred_id)
                .map(crate::asr::local::models::is_downloaded)
                .unwrap_or(false)
                || crate::asr::local::models::ModelId::all()
                    .iter()
                    .any(|&id| crate::asr::local::models::is_downloaded(id));
            if !has_local_model {
                let msg =
                    "🔒 隐私气隙已阻断外网 · 请先在设置下载本机离线模型，或仅开启阻断云端润色"
                        .to_string();
                log::warn!("[air-gap] blocked cloud ASR while no local Qwen3 model is downloaded");
                emit_capsule(inner, CapsuleState::Error, 0.0, 0, Some(msg.clone()), None);
                inner.active_air_gap_enforced.store(false, Ordering::SeqCst);
                inner.state.lock().phase = SessionPhase::Idle;
                schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                return Err(msg);
            }
            log::info!(
                "[air-gap] Privacy Air-Gap enforced for {:?}; forcing local-qwen3 offline ASR",
                start_air_gap.matched_pattern
            );
            "local-qwen3".to_string()
        }
        #[cfg(target_os = "windows")]
        {
            log::info!(
                "[air-gap] Privacy Air-Gap enforced for {:?}; forcing Foundry local offline ASR",
                start_air_gap.matched_pattern
            );
            crate::asr::local::foundry::PROVIDER_ID.to_string()
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            let msg = "🔒 隐私气隙保护已拦截云端语音识别（当前平台无内置离线引擎）".to_string();
            emit_capsule(inner, CapsuleState::Error, 0.0, 0, Some(msg.clone()), None);
            inner.state.lock().phase = SessionPhase::Idle;
            schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
            return Err(msg);
        }
    } else {
        if let Err(message) = ensure_asr_credentials() {
            log::warn!("[coord] ASR credential gate failed: {message}");
            emit_capsule(
                inner,
                CapsuleState::Error,
                0.0,
                0,
                Some(message.clone()),
                None,
            );
            restore_prepared_windows_ime_session(inner, current_session_id);
            inner.state.lock().phase = SessionPhase::Idle;
            return Err(message);
        }
        CredentialsVault::get_active_asr()
    };

    if let Err(message) = ensure_microphone_permission(inner) {
        log::warn!("[coord] microphone permission gate failed: {message}");
        emit_capsule(
            inner,
            CapsuleState::Error,
            0.0,
            0,
            Some(message.clone()),
            None,
        );
        restore_prepared_windows_ime_session(inner, current_session_id);
        inner.state.lock().phase = SessionPhase::Idle;
        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
        return Err(message);
    }

    // 在实时打字写入前采样当前焦点输入框末尾至多 72 字既有前文（自动脱敏并跳过密码框），供第三阶段同音纠偏消歧
    if start_air_gap.enforced {
        *inner.active_preceding_field_tail.lock() = None;
    } else {
        *inner.active_preceding_field_tail.lock() =
            capture_preceding_field_tail_for_rectify().map(|tail| (current_session_id, tail));
    }

    // 并行启动「边讲边直接往输入框光标出字」引擎（内部切换 ABC 输入法 ~2ms，不阻塞麦克风与 ASR 建连）
    {
        let start_focus_target = inner.state.lock().focus_target;
        let inner_for_cursor = Arc::clone(inner);
        let app_name_owned = start_app_name.clone();
        let bundle_id_owned = start_bundle_id.clone();
        tauri::async_runtime::spawn(async move {
            super::live_cursor::start_live_cursor_for_session(
                &inner_for_cursor,
                current_session_id,
                start_focus_target,
                app_name_owned.as_deref(),
                bundle_id_owned.as_deref(),
            )
            .await;
        });
    }

    // 说话期间零 Token 异步预热 LLM HTTP/2 + TLS 连接池：松手停录瞬间直接跳过 ~350-550ms 冷握手
    if !start_air_gap.enforced {
        let prefs_for_warm = inner.prefs.get();
        if prefs_for_warm.default_mode != PolishMode::Raw {
            let thinking_for_warm = prefs_for_warm.llm_thinking_enabled;
            tauri::async_runtime::spawn(async move {
                super::providers::prewarm_active_llm_if_needed(thinking_for_warm).await;
            });
        }
    }

    // 不在这里 emit Recording capsule —— 让 start_recorder_for_starting 在
    // Recorder::start 成功后再发，确保「用户看到录音条」时 mic 已经在 capture。
    // 之前在这一行就 emit 会让用户看到录音条后立刻开口，但 mic 还在 cpal init
    // 窗口（50-200ms）内 → 开头几个字物理上录不到。详见 issue 备注。
    #[cfg(target_os = "windows")]
    if foundry::is_foundry_local_whisper(&active_asr) {
        let prefs = inner.prefs.get();
        let model_alias = if foundry::model_alias_is_known(&prefs.foundry_local_asr_model) {
            prefs.foundry_local_asr_model.clone()
        } else {
            foundry::DEFAULT_MODEL_ALIAS.to_string()
        };
        let language_hint = prefs.foundry_local_asr_language_hint.trim().to_string();
        let language_hint = if language_hint.is_empty() {
            None
        } else {
            Some(language_hint)
        };
        let local = Arc::new(FoundryLocalWhisperAsr::new(
            Arc::clone(&inner.foundry_local_runtime),
            model_alias,
            prefs.foundry_local_runtime_source.clone(),
            language_hint,
        ));
        store_asr_for_session(
            inner,
            current_session_id,
            ActiveAsr::FoundryLocalWhisper(Arc::clone(&local)),
        );
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = local;
        start_recorder_and_enter_listening(inner, current_session_id, &active_asr, consumer)
            .await?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    if crate::asr::local::is_local_qwen3(&active_asr) {
        let live_partial_cb = build_session_live_partial_callback(inner, current_session_id);
        let local = match build_local_qwen3_with_partial(inner, Some(live_partial_cb)).await {
            Ok(l) => l,
            Err(e) => {
                log::error!("[coord] 本地离线 ASR 初始化失败: {e:#}");
                emit_capsule(
                    inner,
                    CapsuleState::Error,
                    0.0,
                    0,
                    Some(format!("本地模型初始化失败: {e}")),
                    None,
                );
                restore_prepared_windows_ime_session(inner, current_session_id);
                inner.state.lock().phase = SessionPhase::Idle;
                schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                return Err(format!("local ASR init failed: {e}"));
            }
        };
        store_asr_for_session(
            inner,
            current_session_id,
            ActiveAsr::Local(Arc::clone(&local)),
        );
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = local;
        start_recorder_and_enter_listening(inner, current_session_id, &active_asr, consumer)
            .await?;
        return Ok(());
    }

    if is_bailian_provider(&active_asr) {
        let asr = Arc::new(BailianRealtimeASR::new(read_bailian_credentials()));
        let bridge = Arc::new(DeferredAsrBridge::new());
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
        store_asr_for_session(
            inner,
            current_session_id,
            ActiveAsr::Bailian(Arc::clone(&asr)),
        );
        start_recorder_for_starting(inner, current_session_id, &active_asr, consumer).await?;

        if let Err(e) = asr.open_session().await {
            log::error!("[coord] open Bailian ASR session failed: {e}");
            match startup_race_status_for_starting(inner, current_session_id) {
                StartupRaceStatus::StaleContinuation => {
                    log::info!(
                        "[coord] stale Bailian ASR open_session error from session {current_session_id} — ignoring"
                    );
                    asr.cancel();
                    discard_startup_resources_for_session(inner, current_session_id);
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    return Ok(());
                }
                StartupRaceStatus::CancelRaced => {
                    asr.cancel();
                    discard_startup_resources_for_session(inner, current_session_id);
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    set_phase_idle_if_session_matches(inner, current_session_id);
                    return Ok(());
                }
                StartupRaceStatus::ActiveStarting => {
                    asr.cancel();
                }
            }
            #[cfg(target_os = "macos")]
            if try_failover_starting_bridge_to_local_asr(inner, current_session_id, &bridge).await {
                return Ok(());
            }
            discard_startup_resources_for_session(inner, current_session_id);
            emit_capsule(
                inner,
                CapsuleState::Error,
                0.0,
                0,
                Some(format!("ASR 连接失败: {e}")),
                None,
            );
            restore_prepared_windows_ime_session(inner, current_session_id);
            set_phase_idle_if_session_matches(inner, current_session_id);
            schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
            return Err(e.to_string());
        }
        match startup_race_status_for_starting(inner, current_session_id) {
            StartupRaceStatus::ActiveStarting => {}
            StartupRaceStatus::CancelRaced => {
                log::info!("[coord] cancel raced during Bailian ASR open_session — aborting begin");
                asr.cancel();
                discard_startup_resources_for_session(inner, current_session_id);
                restore_prepared_windows_ime_session(inner, current_session_id);
                set_phase_idle_if_session_matches(inner, current_session_id);
                return Ok(());
            }
            StartupRaceStatus::StaleContinuation => {
                log::info!(
                    "[coord] stale Bailian ASR open_session continuation from session {current_session_id} — ignoring"
                );
                asr.cancel();
                discard_startup_resources_for_session(inner, current_session_id);
                restore_prepared_windows_ime_session(inner, current_session_id);
                return Ok(());
            }
        }
        let target: Arc<dyn crate::asr::AudioConsumer> = asr;
        let flushed_bytes = bridge.attach(target);
        log::info!("[coord] Bailian ASR connected; flushed {flushed_bytes} deferred audio bytes");
        finish_starting_session(inner, current_session_id).await;
    } else if is_whisper_compatible_provider(&active_asr) {
        let (api_key, base_url, model) = read_whisper_credentials();
        // 用户辞書の有効フレーズを Whisper の `prompt` に流し込む。固有名詞や
        // 専門用語の同音・近形誤認識を ASR 段階で抑える。Polish LLM 側には
        // 既に system prompt として注入済みだが、Whisper 出力が大きく崩れる
        // と Polish でも救えない（特に CJK で顕著）。Volcengine ASR は元々
        // hotword を受け取っており、UI 説明文も「ASR ホットワードと後処理
        // モデルのコンテキスト両方に渡される」と明示しているので、Whisper
        // 互換プロバイダにも揃えるのが筋。
        let whisper_prompt =
            crate::asr::whisper::build_prompt_from_phrases(&asr_guidance_phrases(inner));
        let whisper = Arc::new(WhisperBatchASR::new(
            api_key,
            base_url,
            model,
            whisper_prompt,
        ));
        store_asr_for_session(
            inner,
            current_session_id,
            ActiveAsr::Whisper(Arc::clone(&whisper)),
        );
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = whisper;
        start_recorder_and_enter_listening(inner, current_session_id, &active_asr, consumer)
            .await?;
    } else {
        let hotwords = enabled_dictation_hotwords(inner);
        let creds = read_volc_credentials();
        let asr = Arc::new(VolcengineStreamingASR::new(creds, hotwords));
        let live_vocab_entries = inner.vocab.list().unwrap_or_default();
        let live_front_app = inner.state.lock().front_app.clone();
        let inner_for_partial = Arc::downgrade(inner);
        let last_partial = Arc::new(Mutex::new(String::new()));
        let last_partial_for_callback = Arc::clone(&last_partial);
        asr.set_partial_callback(Arc::new(move |text| {
            let Some(inner_for_partial) = inner_for_partial.upgrade() else {
                return;
            };
            let text = text.trim().to_string();
            if text.is_empty() {
                return;
            }
            {
                let mut last = last_partial_for_callback.lock();
                if *last == text {
                    return;
                }
                *last = text.clone();
            }
            let (display_text, correction_count) =
                live_transcript_preview(&text, &live_vocab_entries, live_front_app.as_deref());
            emit_live_transcript(
                &inner_for_partial,
                current_session_id,
                text,
                display_text,
                correction_count,
            );
        }));
        let bridge = Arc::new(DeferredAsrBridge::new());
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
        store_asr_for_session(
            inner,
            current_session_id,
            ActiveAsr::Volcengine(Arc::clone(&asr)),
        );
        start_recorder_for_starting(inner, current_session_id, &active_asr, consumer).await?;

        if let Err(e) = asr.open_session().await {
            log::error!("[coord] open ASR session failed: {e}");
            match startup_race_status_for_starting(inner, current_session_id) {
                StartupRaceStatus::StaleContinuation => {
                    log::info!(
                        "[coord] stale ASR open_session error from session {current_session_id} — ignoring"
                    );
                    asr.cancel();
                    discard_startup_resources_for_session(inner, current_session_id);
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    return Ok(());
                }
                StartupRaceStatus::CancelRaced => {
                    asr.cancel();
                    discard_startup_resources_for_session(inner, current_session_id);
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    set_phase_idle_if_session_matches(inner, current_session_id);
                    return Ok(());
                }
                StartupRaceStatus::ActiveStarting => {}
            }
            asr.cancel();
            #[cfg(target_os = "macos")]
            if try_failover_starting_bridge_to_local_asr(inner, current_session_id, &bridge).await {
                return Ok(());
            }
            discard_startup_resources_for_session(inner, current_session_id);
            emit_capsule(
                inner,
                CapsuleState::Error,
                0.0,
                0,
                Some(format!("ASR 连接失败: {e}")),
                None,
            );
            restore_prepared_windows_ime_session(inner, current_session_id);
            set_phase_idle_if_session_matches(inner, current_session_id);
            schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
            return Err(e.to_string());
        }
        // open_session.await 期间用户可能按了 Esc / 改变心意。如果 cancel_session
        // 已触发（cancelled=true 或 phase 被改回 Idle），别再装 ASR，直接善后。
        // audit HIGH #1。
        match startup_race_status_for_starting(inner, current_session_id) {
            StartupRaceStatus::ActiveStarting => {}
            StartupRaceStatus::CancelRaced => {
                log::info!("[coord] cancel raced during ASR open_session — aborting begin");
                asr.cancel();
                discard_startup_resources_for_session(inner, current_session_id);
                restore_prepared_windows_ime_session(inner, current_session_id);
                set_phase_idle_if_session_matches(inner, current_session_id);
                return Ok(());
            }
            StartupRaceStatus::StaleContinuation => {
                log::info!(
                    "[coord] stale ASR open_session continuation from session {current_session_id} — ignoring"
                );
                asr.cancel();
                discard_startup_resources_for_session(inner, current_session_id);
                restore_prepared_windows_ime_session(inner, current_session_id);
                return Ok(());
            }
        }
        let target: Arc<dyn crate::asr::AudioConsumer> = asr;
        let flushed_bytes = bridge.attach(target);
        log::info!("[coord] ASR connected; flushed {flushed_bytes} deferred audio bytes");
        finish_starting_session(inner, current_session_id).await;
    }

    Ok(())
}

pub(super) async fn start_recorder_for_starting(
    inner: &Arc<Inner>,
    session_id: SessionId,
    active_asr: &str,
    consumer: Arc<dyn crate::recorder::AudioConsumer>,
) -> Result<(), String> {
    inner.active_voiced_frames.store(0, Ordering::SeqCst);
    *inner.skip_cloud_wait_keep_raw_session.lock() = None;
    let inner_for_level = Arc::clone(inner);
    // 节流：电平回调本身约 185 Hz（cpal 默认音频块），全部转发到前端会让 CSS
    // transition 互相覆盖、视觉上"被平均"成静止。限制为 ~30 Hz（33ms 最少间隔），
    // 配合 CSS 短 transition 让每次 emit 完整可见。
    let last_emit_at = Arc::new(Mutex::new(None::<Instant>));
    const LEVEL_EMIT_MIN_INTERVAL_MS: u64 = 33;
    let level_handler: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level| {
        let now = Instant::now();
        {
            let mut state = inner_for_level.state.lock();
            if state.phase != SessionPhase::Listening && state.phase != SessionPhase::Starting {
                return;
            }
            if state.mic_ready_at.is_none() {
                state.mic_ready_at = Some(now);
            }
        }
        if level >= VOICED_FRAME_LEVEL_THRESHOLD {
            inner_for_level
                .active_voiced_frames
                .fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut last = last_emit_at.lock();
            if let Some(prev) = *last {
                if now.duration_since(prev).as_millis() < LEVEL_EMIT_MIN_INTERVAL_MS as u128 {
                    return;
                }
            }
            *last = Some(now);
        }
        let elapsed = inner_for_level
            .state
            .lock()
            .started_at
            .elapsed()
            .as_millis() as u64;
        emit_capsule(
            &inner_for_level,
            CapsuleState::Recording,
            level,
            elapsed,
            None,
            None,
        );
    });

    let microphone_device_name = selected_microphone_device_name(inner);
    stop_microphone_preview_monitor(inner, "dictation recorder");
    acquire_recording_mute(inner, "dictation").await;
    match start_dictation_audio_capture(
        inner,
        session_id,
        microphone_device_name,
        consumer,
        level_handler,
    ) {
        Ok(outcome) => {
            match outcome {
                DictationCaptureStartOutcome::ColdStarted { rx } => {
                    spawn_recorder_error_monitor(inner, rx);
                }
                DictationCaptureStartOutcome::WarmHit { pre_roll_ms } => {
                    log::info!(
                        "[coord] warm recorder attached (asr={active_asr}, pre_roll_ms={pre_roll_ms})"
                    );
                }
            }
            stop_recorder_if_pending_start_stop(inner);
            log::info!("[coord] recorder started (asr={active_asr}, phase=Starting)");
        }
        Err(e) => {
            log::error!("[coord] recorder start failed: {e}");
            cancel_asr_for_session(inner, session_id);
            emit_capsule(
                inner,
                CapsuleState::Error,
                0.0,
                0,
                Some(format!("录音启动失败: {e}")),
                None,
            );
            restore_prepared_windows_ime_session(inner, session_id);
            release_recording_mute(inner, "dictation");
            inner.state.lock().phase = SessionPhase::Idle;
            schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
            return Err(e.to_string());
        }
    }

    Ok(())
}

pub(super) fn spawn_recorder_error_monitor(inner: &Arc<Inner>, rx: mpsc::Receiver<RecorderError>) {
    // 捕获当前 session_id：err 来时若 id 已经不一致说明是上一 session 的迟到事件，
    // 不能去 abort 当前 active 的新 session（它录得好好的）。
    let captured_session_id = inner.state.lock().session_id;
    let inner = Arc::clone(inner);
    std::thread::Builder::new()
        .name("openless-recorder-error-monitor".into())
        .spawn(move || {
            if let Ok(err) = rx.recv() {
                let current_session_id = inner.state.lock().session_id;
                if captured_session_id != current_session_id {
                    log::warn!(
                        "[coord] recorder error from stale session {} dropped (current={}, err={})",
                        captured_session_id,
                        current_session_id,
                        err
                    );
                    return;
                }
                log::error!("[coord] recorder runtime error: {err}");
                abort_recording_with_error(&inner, format!("录音中断: {err}"));
            }
        })
        .ok();
}

pub(super) fn abort_recording_with_error(inner: &Arc<Inner>, message: String) {
    let Some(abort) = ({
        let mut state = inner.state.lock();
        begin_recording_abort_before_restore(&mut state)
    }) else {
        return;
    };

    discard_startup_resources_for_session(inner, abort.session_id);
    {
        let inner_for_rb = Arc::clone(inner);
        let abort_sid = abort.session_id;
        tauri::async_runtime::spawn(async move {
            super::live_cursor::rollback_live_cursor_for_session(&inner_for_rb, abort_sid).await;
        });
    }
    inner
        .active_live_clipboard_attached
        .store(false, Ordering::SeqCst);
    inner
        .active_live_clipboard_image_attached
        .store(false, Ordering::SeqCst);
    inner
        .live_clipboard
        .lock()
        .clear_if_session(abort.session_id);
    restore_prepared_windows_ime_session(inner, abort.session_id);
    {
        let mut state = inner.state.lock();
        publish_abort_idle_after_restore(&mut state, abort.session_id);
    }

    emit_capsule(
        inner,
        CapsuleState::Error,
        0.0,
        abort.elapsed,
        Some(message),
        None,
    );
    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
}

pub(super) async fn start_recorder_and_enter_listening(
    inner: &Arc<Inner>,
    session_id: SessionId,
    active_asr: &str,
    consumer: Arc<dyn crate::recorder::AudioConsumer>,
) -> Result<(), String> {
    start_recorder_for_starting(inner, session_id, active_asr, consumer).await?;
    finish_starting_session(inner, session_id).await;
    Ok(())
}

pub(super) async fn finish_starting_session(inner: &Arc<Inner>, session_id: SessionId) {
    // audit HIGH #1：转 Listening 之前在同一 lock 内检查 cancel race。
    // 之前是无条件 phase=Listening，会把 cancel_session 在 await 期间设的 Idle
    // 反向覆盖回 Listening → 用户的 cancel 边沿被吞掉。
    let outcome = {
        let mut state = inner.state.lock();
        finish_starting_session_state(&mut state, session_id)
    };
    match outcome {
        BeginOutcome::StaleContinuation => {
            log::info!(
                "[coord] stale recorder/ASR startup continuation from session {session_id} — ignoring"
            );
            discard_startup_resources_for_session(inner, session_id);
            inner.live_clipboard.lock().clear_if_session(session_id);
            restore_prepared_windows_ime_session(inner, session_id);
        }
        BeginOutcome::CancelRaced => {
            log::info!("[coord] cancel raced during recorder/ASR startup — aborting begin");
            discard_startup_resources_for_session(inner, session_id);
            inner
                .active_live_clipboard_attached
                .store(false, Ordering::SeqCst);
            inner
                .active_live_clipboard_image_attached
                .store(false, Ordering::SeqCst);
            inner.live_clipboard.lock().clear_if_session(session_id);
            restore_prepared_windows_ime_session(inner, session_id);
            set_phase_idle_if_session_matches(inner, session_id);
        }
        BeginOutcome::Started | BeginOutcome::PendingStop => {
            log::info!("[coord] session started");
            if matches!(outcome, BeginOutcome::Started)
                && inner.prefs.get().live_clipboard_context_enabled
            {
                spawn_live_clipboard_watcher(inner, session_id);
            }
            if matches!(outcome, BeginOutcome::PendingStop) {
                log::info!("[coord] applying pending_stop edge → end_session immediately");
                let _ = end_session(inner).await;
            }
        }
    }
}

fn spawn_live_clipboard_watcher(inner: &Arc<Inner>, session_id: SessionId) {
    let inner_clone = Arc::clone(inner);
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(450));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            let (still_listening, elapsed_ms) = {
                let st = inner_clone.state.lock();
                (
                    st.session_id == session_id && st.phase == SessionPhase::Listening,
                    st.started_at.elapsed().as_millis() as u64,
                )
            };
            if !still_listening {
                break;
            }
            if inner_clone.selection_probe_in_flight.load(Ordering::SeqCst) {
                continue;
            }
            if let Some(update) = inner_clone.live_clipboard.lock().poll_once(session_id) {
                match update {
                    crate::live_clipboard::LiveClipboardPollUpdate::Text => {
                        inner_clone
                            .active_live_clipboard_attached
                            .store(true, Ordering::SeqCst);
                        log::info!(
                            "[live-clipboard] user copied reference during session {session_id}; anchoring context"
                        );
                    }
                    crate::live_clipboard::LiveClipboardPollUpdate::Image => {
                        inner_clone
                            .active_live_clipboard_image_attached
                            .store(true, Ordering::SeqCst);
                        log::info!(
                            "[live-clipboard] user copied image during session {session_id}; preserving screenshot across paste"
                        );
                    }
                }
                emit_session_capsule(
                    &inner_clone,
                    session_id,
                    CapsuleState::Recording,
                    0.0,
                    elapsed_ms,
                    None,
                    None,
                );
            }
        }
    });
}

pub(super) async fn end_session(inner: &Arc<Inner>) -> Result<(), String> {
    inner
        .translation_hotkey_session_active
        .store(false, Ordering::SeqCst);
    let current_session_id = {
        let mut state = inner.state.lock();
        let Some(session_id) = start_processing_if_listening(&mut state) else {
            return Ok(());
        };
        session_id
    };
    let live_clip_capture = if inner.prefs.get().live_clipboard_context_enabled {
        inner
            .live_clipboard
            .lock()
            .take_capture_for_session(current_session_id)
    } else {
        inner
            .live_clipboard
            .lock()
            .clear_if_session(current_session_id);
        crate::live_clipboard::LiveClipboardCapture::default()
    };
    let captured_live_clipboard = live_clip_capture.sanitized_text;
    let captured_live_clipboard_image = live_clip_capture.image_dimensions.is_some();
    let captured_preceding_field_tail = {
        let mut guard = inner.active_preceding_field_tail.lock();
        if guard.as_ref().map(|(sid, _)| *sid) == Some(current_session_id) {
            guard.take().map(|(_, tail)| tail)
        } else {
            None
        }
    };
    inner
        .active_live_clipboard_attached
        .store(false, Ordering::SeqCst);
    inner
        .active_live_clipboard_image_attached
        .store(false, Ordering::SeqCst);
    let processing_started_at = std::time::Instant::now();
    let mut latency = DictationLatency::default();
    let (session_cancel_token, captured_focus_target, captured_front_app) = {
        let state = inner.state.lock();
        latency.mic_ready_ms = state
            .mic_ready_at
            .map(|ready| ready.duration_since(state.started_at).as_millis() as u64);
        (
            Arc::clone(&state.cancel_token),
            state.focus_target,
            state.front_app.clone(),
        )
    };
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let mut prev_finalize_rx = inner.last_finalize_done_rx.lock().replace(done_rx);
    let _finalize_order_guard = FinalizeOrderGuard {
        inner: Arc::clone(inner),
        session_id: current_session_id,
        done_tx: Some(done_tx),
    };

    let elapsed = inner.state.lock().started_at.elapsed().as_millis() as u64;
    emit_capsule(inner, CapsuleState::Transcribing, 0.0, elapsed, None, None);

    let history_session_id = Uuid::new_v4().to_string();
    let _ = park_or_stop_dictation_recorder(inner, current_session_id);
    let (warm_stream_hit, pre_roll_ms) = take_session_warm_meta(inner, current_session_id);
    let saved_wav_duration_ms =
        persist_session_audio_vault_if_captured(inner, current_session_id, &history_session_id);

    let asr_opt = take_asr_for_session(inner, current_session_id);
    let asr = match asr_opt {
        Some(a) => a,
        None => {
            restore_prepared_windows_ime_session(inner, current_session_id);
            inner.state.lock().phase = SessionPhase::Idle;
            return Ok(());
        }
    };

    let uses_global_timeout = asr_transcribe_uses_global_timeout(&asr);
    let mut record_asr_usage = false;
    let mut local_failover_used = false;
    let raw = match asr {
        ActiveAsr::Volcengine(asr) => {
            debug_assert!(uses_global_timeout);
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[coord] send last frame failed: {e}");
            }
            // 添加全局超时 + 用户停录后按 Esc 立即抢救已流式文本保护
            let timeout_duration = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
            let await_res = tokio::select! {
                biased;
                _ = async {
                    loop {
                        if should_keep_raw_after_processing_esc(inner, current_session_id) {
                            return;
                        }
                        inner.skip_cloud_wait_notify.notified().await;
                        if should_keep_raw_after_processing_esc(inner, current_session_id) {
                            return;
                        }
                    }
                } => {
                    if let Some(rescued_partial) = asr.rescue_streamed_partial_or_cancel() {
                        log::info!(
                            "[coord] Esc during Transcribing — rescued streamed partial immediately ({} chars)",
                            rescued_partial.text.chars().count()
                        );
                        Ok(Ok(rescued_partial))
                    } else {
                        Ok(Err(crate::asr::volcengine::VolcengineASRError::FinalResultTimeout))
                    }
                }
                res = tokio::time::timeout(timeout_duration, asr.await_final_result()) => res,
            };
            match await_res {
                Ok(Ok(r)) => {
                    record_asr_usage = true;
                    r
                }
                Ok(Err(e)) => {
                    log::error!("[coord] await final failed: {e}");
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrFailed",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrFailed",
                            &format!("识别失败: {e}"),
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some(format!("识别失败: {e}")),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err(e.to_string());
                    }
                }
                Err(_) => {
                    log::error!(
                        "[coord] 全局超时 {} 秒 - 强制恢复",
                        COORDINATOR_GLOBAL_TIMEOUT_SECS
                    );
                    asr.cancel();
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrTimeout",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrTimeout",
                            "识别超时",
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some("识别超时".to_string()),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err("global timeout".to_string());
                    }
                }
            }
        }
        ActiveAsr::Whisper(w) => {
            debug_assert!(uses_global_timeout);
            let timeout_duration = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
            match tokio::time::timeout(timeout_duration, w.transcribe()).await {
                Ok(Ok(r)) => {
                    record_asr_usage = true;
                    r
                }
                Ok(Err(e)) => {
                    log::error!("[coord] whisper transcribe failed: {e}");
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrFailed",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrFailed",
                            &format!("识别失败: {e}"),
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some(format!("识别失败: {e}")),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err(e.to_string());
                    }
                }
                Err(_) => {
                    log::error!(
                        "[coord] whisper 全局超时 {} 秒",
                        COORDINATOR_GLOBAL_TIMEOUT_SECS
                    );
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrTimeout",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrTimeout",
                            "识别超时",
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some("识别超时".to_string()),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err("whisper global timeout".to_string());
                    }
                }
            }
        }
        ActiveAsr::Bailian(asr) => {
            debug_assert!(uses_global_timeout);
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[coord] Bailian send last frame failed: {e}");
            }
            let timeout_duration = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
            match tokio::time::timeout(timeout_duration, asr.await_final_result()).await {
                Ok(Ok(r)) => {
                    record_asr_usage = true;
                    r
                }
                Ok(Err(e)) => {
                    log::error!("[coord] Bailian await final failed: {e}");
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrFailed",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrFailed",
                            &format!("识别失败: {e}"),
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some(format!("识别失败: {e}")),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err(e.to_string());
                    }
                }
                Err(_) => {
                    log::error!(
                        "[coord] Bailian 全局超时 {} 秒",
                        COORDINATOR_GLOBAL_TIMEOUT_SECS
                    );
                    asr.cancel();
                    if let Some(rescued) =
                        try_failover_saved_wav_to_local_asr(inner, &history_session_id).await
                    {
                        local_failover_used = true;
                        rescued
                    } else {
                        persist_recoverable_failed_asr_session(
                            inner,
                            &history_session_id,
                            captured_front_app.as_deref(),
                            saved_wav_duration_ms,
                            "asrTimeout",
                            &latency,
                        );
                        emit_failed_result_card(
                            inner,
                            "asrTimeout",
                            "识别超时",
                            latency.clone(),
                            processing_started_at,
                        );
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some("识别超时".to_string()),
                            None,
                        );
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        inner.state.lock().phase = SessionPhase::Idle;
                        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                        return Err("bailian global timeout".to_string());
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        ActiveAsr::FoundryLocalWhisper(local) => {
            debug_assert!(!uses_global_timeout);
            match local
                .transcribe(foundry_audio_transcribe_timeout_duration())
                .await
            {
                Ok(r) => {
                    schedule_foundry_local_asr_release(inner, current_session_id);
                    r
                }
                Err(e) => {
                    if inner.state.lock().cancelled {
                        log::info!(
                            "[coord] Foundry Local Whisper transcribe cancelled — discarding transcript"
                        );
                        schedule_foundry_local_asr_release(inner, current_session_id);
                        restore_prepared_windows_ime_session(inner, current_session_id);
                        set_phase_idle_if_session_matches(inner, current_session_id);
                        return Ok(());
                    }
                    log::error!("[coord] Foundry Local Whisper transcribe failed: {e:#}");
                    schedule_foundry_local_asr_release(inner, current_session_id);
                    emit_failed_result_card(
                        inner,
                        "localAsrFailed",
                        &format!("本地识别失败: {e}"),
                        latency.clone(),
                        processing_started_at,
                    );
                    emit_capsule(
                        inner,
                        CapsuleState::Error,
                        0.0,
                        elapsed,
                        Some(format!("本地识别失败: {e}")),
                        None,
                    );
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    inner.state.lock().phase = SessionPhase::Idle;
                    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                    return Err(e.to_string());
                }
            }
        }
        #[cfg(target_os = "macos")]
        ActiveAsr::Local(local) => {
            debug_assert!(uses_global_timeout);
            // 缓存命中时 transcribe 不含 load 时间；冷启动 load 已在 build_local_qwen3
            // 提前完成。但 transcribe 本身受音频长度影响：用户实测 RTF ≈ 0.3，慢机
            // 可达 0.5；15s 固定超时在 ≥ 30s 录音上会把整段结果丢掉。改用动态
            // 超时 max(15, ceil(audio_s × 0.6) + 10)，公式与单测见
            // `local_qwen_transcribe_timeout`。
            let audio_secs = (local.buffer_duration_ms() as f64) / 1000.0;
            let timeout_duration = local_qwen_transcribe_timeout(audio_secs);
            log::info!(
                "[coord] local Qwen3-ASR transcribe: audio={:.2}s timeout={}s",
                audio_secs,
                timeout_duration.as_secs()
            );
            let result = tokio::time::timeout(timeout_duration, local.transcribe()).await;
            inner.local_asr_cache.touch();
            schedule_local_asr_release(inner);
            match result {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    log::error!("[coord] local Qwen3-ASR transcribe failed: {e:#}");
                    emit_failed_result_card(
                        inner,
                        "localAsrFailed",
                        &format!("本地识别失败: {e}"),
                        latency.clone(),
                        processing_started_at,
                    );
                    emit_capsule(
                        inner,
                        CapsuleState::Error,
                        0.0,
                        elapsed,
                        Some(format!("本地识别失败: {e}")),
                        None,
                    );
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    inner.state.lock().phase = SessionPhase::Idle;
                    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                    return Err(e.to_string());
                }
                Err(_) => {
                    log::error!(
                        "[coord] local Qwen3-ASR 动态超时 {}s（音频 {:.2}s）",
                        timeout_duration.as_secs(),
                        audio_secs
                    );
                    emit_failed_result_card(
                        inner,
                        "asrTimeout",
                        "识别超时",
                        latency.clone(),
                        processing_started_at,
                    );
                    emit_capsule(
                        inner,
                        CapsuleState::Error,
                        0.0,
                        elapsed,
                        Some("识别超时".to_string()),
                        None,
                    );
                    restore_prepared_windows_ime_session(inner, current_session_id);
                    inner.state.lock().phase = SessionPhase::Idle;
                    schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
                    return Err("local global timeout".to_string());
                }
            }
        }
    };
    if record_asr_usage {
        record_remote_asr_usage(raw.duration_ms);
    }
    latency.asr_first_partial_ms = raw.asr_first_partial_ms;
    latency.asr_final_ms = Some(elapsed_since(processing_started_at));

    // ASR 完成后 cancel 检查：
    // - 若用户在录音中（Starting/Listening）或 AI 指令模式下按 Esc，静默丢弃；
    // - 若用户在普通听写停录后（Processing 转圈等待期）按 Esc（D1 拍板），保留已识别原话继续落盘！
    if session_cancel_token.load(Ordering::SeqCst)
        && !should_keep_raw_after_processing_esc(inner, current_session_id)
    {
        log::info!("[coord] cancel detected after ASR — discarding transcript");
        super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id).await;
        restore_prepared_windows_ime_session(inner, current_session_id);
        set_phase_idle_if_session_matches(inner, current_session_id);
        return Ok(());
    }

    // ASR 返回空转写护栏（来自 PR #66）：写一条 emptyTranscript 失败历史 + 错误胶囊，
    // 与 main 上其它 error 路径保持一致（带 schedule_capsule_idle 让胶囊自动消失）。
    let mut raw = raw;

    #[cfg(any(debug_assertions, test))]
    if raw.text.trim().is_empty() {
        if let Some(debug_text) = debug_transcript_override_text() {
            log::info!(
                "[coord] using debug transcript override (chars={})",
                debug_text.chars().count()
            );
            raw.text = debug_text;
        }
    }

    // History 的 rawTranscript 保留真正进入修正链路前的 ASR 文本；
    // 下面的 raw.text 会继续作为可变处理输入，经过个人词条和纠错规则后再 polish/insert。
    let asr_raw_transcript = raw.text.clone();

    let front_app = captured_front_app;
    let (front_app_name, front_app_bundle_id) = split_front_app_label(front_app.as_deref());
    let (app_profile_id, app_profile_label) = app_profile_summary_for(front_app.as_deref());

    let session_voiced_frames = inner.active_voiced_frames.swap(0, Ordering::SeqCst);
    if raw.text.trim().is_empty() {
        let _ = clear_keep_raw_after_processing_esc(inner, current_session_id);
        if should_silently_dismiss_unspoken_tap(
            session_voiced_frames,
            inner.command_modifier_seen.load(Ordering::SeqCst),
        ) {
            log::info!(
                "[coord] unspoken accidental tap (voiced_frames={session_voiced_frames}, dur_ms={}) — dismissing quietly without error",
                raw.duration_ms
            );
            super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id).await;
            restore_prepared_windows_ime_session(inner, current_session_id);
            emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
            set_phase_idle_if_session_matches(inner, current_session_id);
            return Ok(());
        }
        latency.total_ms = Some(elapsed_since(processing_started_at));
        let history_session_id = Uuid::new_v4().to_string();
        let history_created_at = Utc::now().to_rfc3339();
        let style_pack_snapshot = active_style_pack_snapshot(inner);
        let context_usage = ContextUsageSnapshot {
            used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
            ..ContextUsageSnapshot::default()
        };
        let context_evidence = ContextEvidenceSnapshot::default();
        let session = DictationSession {
            id: history_session_id.clone(),
            created_at: history_created_at.clone(),
            raw_transcript: raw.text.clone(),
            final_text: String::new(),
            mode: inner.prefs.get().default_mode,
            app_bundle_id: front_app_bundle_id.clone(),
            app_name: front_app_name.clone(),
            window_title: None,
            app_profile_id: Some(app_profile_id.clone()),
            app_profile_label: Some(app_profile_label.clone()),
            insert_status: InsertStatus::Failed,
            error_code: Some("emptyTranscript".to_string()),
            duration_ms: Some(raw.duration_ms),
            dictionary_entry_count: Some(enabled_phrases(inner).len() as u32),
            latency: Some(latency.clone()),
            style_pack: style_pack_snapshot.clone(),
            style_pack_format_validation: None,
            context_usage: context_usage.clone(),
            context_evidence: context_evidence.clone(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        };
        if let Err(e) = inner
            .history
            .append_with_retention(session, inner.prefs.get().history_retention_days)
        {
            log::error!("[coord] history append failed: {e}");
        }
        emit_result_card(
            inner,
            DictationResultCardPayload {
                session_id: history_session_id,
                created_at: history_created_at,
                final_text_preview: String::new(),
                style_pack: style_pack_snapshot,
                style_pack_format_validation: None,
                app_name: front_app_name.clone(),
                app_bundle_id: front_app_bundle_id.clone(),
                insert_status: InsertStatus::Failed,
                error_code: Some("emptyTranscript".to_string()),
                latency: Some(latency),
                personal_term_correction_count: 0,
                context_usage,
                context_evidence,
                scene_recognition_route: None,
            },
        );
        emit_capsule(
            inner,
            CapsuleState::Error,
            0.0,
            elapsed,
            Some("没有识别到语音".to_string()),
            None,
        );
        super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id).await;
        restore_prepared_windows_ime_session(inner, current_session_id);
        inner.state.lock().phase = SessionPhase::Idle;
        schedule_capsule_idle(inner, CAPSULE_AUTO_HIDE_DELAY_MS);
        return Err("ASR returned empty transcript".to_string());
    }

    let correction_started_at = std::time::Instant::now();
    let vocab_entries = match inner.vocab.list() {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!("[coord] load vocab failed: {e}; continue without personal terms");
            Vec::new()
        }
    };
    let correction_rules = match inner.correction_rules.list() {
        Ok(rules) => rules,
        Err(e) => {
            log::warn!("[coord] load correction rules failed: {e}; continue without correction");
            Vec::new()
        }
    };
    let prefs_for_accuracy = inner.prefs.get();
    let inline_cmd_result = if prefs_for_accuracy.inline_meta_commands_enabled {
        let parsed = stype_intent::parse_and_apply_inline_commands(&raw.text);
        if !parsed.applied_commands.is_empty() && !parsed.cleaned_transcript.is_empty() {
            log::info!(
                "[inline-cmd] applied {} spoken meta-commands ({} -> {} chars)",
                parsed.applied_commands.len(),
                raw.text.chars().count(),
                parsed.cleaned_transcript.chars().count()
            );
            raw.text = parsed.cleaned_transcript.clone();
        }
        parsed
    } else {
        stype_domain::InlineCommandParseResult {
            cleaned_transcript: raw.text.clone(),
            ..Default::default()
        }
    };

    let personal_term_correction_available = has_personal_term_correction_candidates(
        &vocab_entries,
        front_app_name.as_deref(),
        front_app_bundle_id.as_deref(),
    );
    let (personal_resolved_text, mut personal_term_corrections) =
        apply_personal_term_corrections_to_text(
            &raw.text,
            &vocab_entries,
            front_app_name.as_deref(),
            front_app_bundle_id.as_deref(),
        );
    if personal_resolved_text != raw.text {
        log::info!(
            "[coord] personal terms adjusted raw transcript (matches={} chars {} → {})",
            personal_term_corrections.len(),
            raw.text.chars().count(),
            personal_resolved_text.chars().count()
        );
        raw.text = personal_resolved_text;
    }
    if prefs_for_accuracy.phonetic_lexicon_enabled {
        let canonical_for_phonetic: Vec<String> = vocab_entries
            .iter()
            .filter(|e| e.enabled && !e.phrase.trim().is_empty())
            .map(|e| e.phrase.clone())
            .collect();
        let (phonetic_text, phonetic_hits) =
            stype_lexicon::apply_phonetic_lexicon_pass_with_fuzzy(
                &raw.text,
                &canonical_for_phonetic,
                prefs_for_accuracy.phonetic_fuzzy_enabled,
            );
        if !phonetic_hits.is_empty() {
            for hit in phonetic_hits {
                personal_term_corrections.push(PersonalTermCorrection {
                    from: hit.from,
                    to: hit.to.clone(),
                    phrase: hit.to,
                    app_matchers: Vec::new(),
                });
            }
            raw.text = phonetic_text;
        }
    }
    let mut personal_term_correction_count = personal_term_corrections.len();
    let mut correction_rules_applied = false;
    if !correction_rules.is_empty() {
        let corrected = apply_correction_rules(&raw.text, &correction_rules);
        if corrected != raw.text {
            log::info!(
                "[coord] correction rules adjusted raw transcript ({} → {} chars)",
                raw.text.chars().count(),
                corrected.chars().count()
            );
            correction_rules_applied = true;
            raw.text = corrected;
        }
    }
    latency.correction_ms = Some(elapsed_since(correction_started_at));
    let correction_rules_enabled = has_enabled_correction_rules(&correction_rules);
    latency.correction_outcome = Some(
        match (
            personal_term_correction_count > 0,
            correction_rules_applied,
            correction_rules_enabled,
        ) {
            (true, true, _) => "personal-terms-and-rules",
            (true, false, _) => "personal-terms",
            (false, true, _) => "correction-rules",
            (false, false, true) => "rules-checked-no-change",
            (false, false, false) => "none",
        }
        .to_string(),
    );

    let snippet_prefs = inner.prefs.get();
    let snippet_translation_active = inner.translation_modifier_seen.load(Ordering::SeqCst)
        && !snippet_prefs.translation_target_language.trim().is_empty();
    let snippet_active_pack = inner
        .style_packs
        .get_or_default_active(&snippet_prefs.active_style_pack_id)
        .unwrap_or_else(|error| {
            log::warn!(
                "[snippets] active style pack unavailable before trigger match; falling back to default mode: {error}"
            );
            crate::types::builtin_style_pack_for_mode(snippet_prefs.default_mode)
        });
    let snippet_active_mode = snippet_active_pack.base_mode;
    if should_check_snippets_after_dictation(
        snippet_prefs.snippets_after_dictation_enabled,
        snippet_translation_active,
        snippet_active_mode,
    ) {
        match inner
            .snippets
            .match_trigger(&raw.text, front_app.as_deref())
        {
            Ok(Some(matched)) if matched.requires_confirmation => {
                super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id)
                    .await;
                log::info!(
                    "[snippets] matched confirmation snippet name={} trigger={}",
                    matched.snippet.name,
                    matched.trigger_phrase
                );
                let payload = snippet_confirmation_payload(&matched, preview_text(&raw.text, 120));
                let focus_target = inner.state.lock().focus_target;
                *inner.pending_snippet_confirmation.lock() = Some(PendingSnippetConfirmation {
                    payload: payload.clone(),
                    raw_transcript: asr_raw_transcript.clone(),
                    base_style_pack_id: snippet_active_pack.id.clone(),
                    mode: snippet_active_mode,
                    front_app_name: front_app_name.clone(),
                    front_app_bundle_id: front_app_bundle_id.clone(),
                    app_profile_id: app_profile_id.clone(),
                    app_profile_label: app_profile_label.clone(),
                    duration_ms: raw.duration_ms,
                    focus_target,
                    personal_term_correction_count,
                    personal_term_corrections: personal_term_corrections.clone(),
                    created_at: Instant::now(),
                });
                install_pending_snippet_hotkeys(inner, payload.id.clone());
                emit_snippet_confirmation(inner, &payload);
                emit_capsule(
                    inner,
                    CapsuleState::Done,
                    0.0,
                    elapsed,
                    Some(format!(
                        "常用片段已命中：{} · → 插入 · ← 退出",
                        matched.snippet.name
                    )),
                    None,
                );
                restore_prepared_windows_ime_session(inner, current_session_id);
                {
                    let mut state = inner.state.lock();
                    state.phase = SessionPhase::Idle;
                    state.focus_target = None;
                }
                schedule_capsule_idle(inner, PENDING_SNIPPET_CAPSULE_HIDE_DELAY_MS);
                return Ok(());
            }
            Ok(Some(matched)) => {
                super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id)
                    .await;
                log::info!(
                    "[snippets] matched direct snippet name={} trigger={}",
                    matched.snippet.name,
                    matched.trigger_phrase
                );
                let mut snippet_latency = latency.clone();
                let status = super::insert_reusable_text(inner, &matched.snippet.body)
                    .unwrap_or(InsertStatus::Failed);
                snippet_latency.insert_done_ms = Some(elapsed_since(processing_started_at));
                if status == InsertStatus::Inserted {
                    snippet_latency.first_insert_ms = snippet_latency.insert_done_ms;
                }
                snippet_latency.total_ms = Some(elapsed_since(processing_started_at));
                let error_code = dictation_error_code(
                    status,
                    false,
                    true,
                    snippet_prefs.allow_non_tsf_insertion_fallback,
                )
                .map(str::to_string);
                let history_session_id = Uuid::new_v4().to_string();
                let history_created_at = Utc::now().to_rfc3339();
                let context_usage = ContextUsageSnapshot {
                    used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
                    used_personal_terms: personal_term_correction_count > 0,
                    ..ContextUsageSnapshot::default()
                };
                let context_evidence = build_context_evidence(
                    0,
                    snippet_prefs.polish_context_window_minutes,
                    0,
                    personal_term_correction_count,
                );
                let style_pack_snapshot = active_style_pack_snapshot(inner);
                let session = DictationSession {
                    id: history_session_id.clone(),
                    created_at: history_created_at.clone(),
                    raw_transcript: asr_raw_transcript,
                    final_text: matched.snippet.body.clone(),
                    mode: snippet_active_mode,
                    app_bundle_id: front_app_bundle_id.clone(),
                    app_name: front_app_name.clone(),
                    window_title: None,
                    app_profile_id: Some(app_profile_id),
                    app_profile_label: Some(app_profile_label),
                    insert_status: status,
                    error_code: error_code.clone(),
                    duration_ms: Some(raw.duration_ms),
                    dictionary_entry_count: Some(0),
                    latency: Some(snippet_latency.clone()),
                    style_pack: style_pack_snapshot.clone(),
                    style_pack_format_validation: None,
                    context_usage: context_usage.clone(),
                    context_evidence: context_evidence.clone(),
                    scene_recognition_route: None,
                    personal_term_correction_count,
                    personal_term_corrections,
                };
                if let Err(e) = inner
                    .history
                    .append_with_retention(session, snippet_prefs.history_retention_days)
                {
                    log::error!("[coord] history append failed: {e}");
                }
                emit_result_card(
                    inner,
                    DictationResultCardPayload {
                        session_id: history_session_id,
                        created_at: history_created_at,
                        final_text_preview: preview_text(&matched.snippet.body, 120),
                        style_pack: style_pack_snapshot,
                        style_pack_format_validation: None,
                        app_name: front_app_name.clone(),
                        app_bundle_id: front_app_bundle_id.clone(),
                        insert_status: status,
                        error_code,
                        latency: Some(snippet_latency),
                        personal_term_correction_count,
                        context_usage,
                        context_evidence,
                        scene_recognition_route: None,
                    },
                );
                restore_prepared_windows_ime_session(inner, current_session_id);
                {
                    let mut state = inner.state.lock();
                    state.phase = SessionPhase::Idle;
                    state.focus_target = None;
                }
                match status {
                    InsertStatus::Inserted | InsertStatus::PasteSent => {
                        emit_capsule(inner, CapsuleState::Idle, 0.0, elapsed, None, None);
                    }
                    InsertStatus::CopiedFallback => {
                        emit_capsule(
                            inner,
                            CapsuleState::Done,
                            0.0,
                            elapsed,
                            Some("已复制片段，请粘贴".to_string()),
                            Some(matched.snippet.body.chars().count() as u32),
                        );
                        schedule_capsule_idle(inner, 1400);
                    }
                    InsertStatus::Failed => {
                        emit_capsule(
                            inner,
                            CapsuleState::Error,
                            0.0,
                            elapsed,
                            Some("片段插入失败".to_string()),
                            None,
                        );
                        schedule_capsule_idle(inner, 1500);
                    }
                }
                return Ok(());
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("[snippets] trigger match failed; continuing normal polish: {e}");
            }
        }
    }
    if !raw.text.trim().is_empty() && latency.first_visible_preview_ms.is_none() {
        latency.first_visible_preview_ms = Some(elapsed_since(processing_started_at));
    }
    emit_capsule(
        inner,
        CapsuleState::Polishing,
        0.0,
        elapsed,
        None,
        None,
    );

    let prefs = inner.prefs.get();
    let base_pack = match inner
        .style_packs
        .get_or_default_active(&prefs.active_style_pack_id)
    {
        Ok(pack) => pack,
        Err(error) => {
            log::warn!(
                "[coord] active style pack unavailable, falling back to builtin light: {error}"
            );
            crate::types::builtin_style_pack_for_mode(PolishMode::Light)
        }
    };
    let mut translation_target = prefs.translation_target_language.trim().to_string();
    let mut translation_active =
        inner.translation_modifier_seen.load(Ordering::SeqCst) && !translation_target.is_empty();
    let mut inline_format_hint: Option<String> = None;
    match &inline_cmd_result.trailing_directive {
        stype_domain::TrailingActionDirective::Translate { target_language } => {
            translation_target = target_language.clone();
            translation_active = true;
        }
        stype_domain::TrailingActionDirective::FormatStructure { style_hint } => {
            inline_format_hint = Some(style_hint.clone());
        }
        stype_domain::TrailingActionDirective::None => {}
    }
    let scene_route_started_at = std::time::Instant::now();
    let skip_scene_once = inner.skip_scene_recognition_once.swap(false, Ordering::SeqCst);
    let scene_recognition_enabled = !translation_active
        && !skip_scene_once
        && prefs.scene_recognition.global_mode != crate::types::SceneRecognitionMode::Off;
    let (enabled_style_packs, mut scene_recognition_route) = if scene_recognition_enabled {
        let available_style_packs = match inner.style_packs.list() {
            Ok(packs) => packs,
            Err(error) => {
                log::warn!("[scene-recognition] style pack list unavailable: {error}");
                vec![base_pack.clone()]
            }
        };
        let enabled_style_packs: Vec<crate::types::StylePack> = available_style_packs
            .into_iter()
            .filter(|pack| pack.enabled)
            .collect();
        let route = crate::scene_recognition::route_scene_recognition(
            crate::scene_recognition::SceneRecognitionInput {
                prefs: &prefs.scene_recognition,
                base_style_pack_id: &base_pack.id,
                raw_text: &raw.text,
                front_app: front_app.as_deref(),
                app_profile_id: Some(app_profile_id.as_str()),
                enabled_packs: &enabled_style_packs,
            },
        );
        (enabled_style_packs, route)
    } else {
        (Vec::new(), None)
    };
    // L1 × L2 正交协同保护：超短日常口述（< 12 字且非纯软件分类绑定规则）保留在 L1 宿主基线，
    // 将重型专家包的自动套用降级为轻量胶囊建议（⌥↩ 可一键升级），彻底杜绝短句被强套四章节模板！
    if let Some(route) = scene_recognition_route.as_mut() {
        let is_pure_app_rule = route
            .reasons
            .iter()
            .any(|r| r.starts_with("应用分类绑定："));
        let target_is_expert = enabled_style_packs
            .iter()
            .find(|p| p.id == route.selected_style_pack_id)
            .is_some_and(|p| p.expert_profile.is_some());
        if route.applied
            && target_is_expert
            && !is_pure_app_rule
            && raw.text.trim().chars().count() < 12
        {
            log::info!(
                "[scene-recognition] L1×L2 short-utterance guard (<12 chars): keeping L1 host baseline and offering {} as suggestion",
                route.selected_style_pack_id
            );
            route.applied = false;
            route.suggested = true;
        }
    }
    latency.scene_route_ms = Some(elapsed_since(scene_route_started_at));
    let pack = scene_recognition_route
        .as_ref()
        .filter(|route| route.applied)
        .and_then(|route| {
            enabled_style_packs
                .iter()
                .find(|pack| pack.id == route.selected_style_pack_id)
                .cloned()
        })
        .unwrap_or_else(|| base_pack.clone());
    if let Some(route) = scene_recognition_route.as_ref() {
        log::info!(
            "[scene-recognition] mode={:?} applied={} suggested={} base={} selected={} confidence={} reasons={:?}",
            route.mode,
            route.applied,
            route.suggested,
            route.base_style_pack_id,
            route.selected_style_pack_id,
            route.confidence,
            route.reasons
        );
        emit_scene_recognition_notice(inner, route);
    }
    let mut mode = pack.base_mode;
    if inline_format_hint.is_some() && mode == PolishMode::Light {
        mode = PolishMode::Structured;
    }
    let style_pack_snapshot = StylePackSessionSnapshot::from_pack(&pack);
    let mut hotword_strs = enabled_phrases(inner);
    super::providers::append_correction_rule_target_phrases(inner, &mut hotword_strs);
    super::providers::append_recent_learned_edit_phrases(inner, &mut hotword_strs);
    super::providers::append_live_contextual_bias_phrases(inner, &mut hotword_strs);
    let mut workspace_symbols_injected = 0usize;
    if prefs.workspace_symbol_radar_enabled
        && (stype_lexicon::WorkspaceSymbolRadar::is_coding_app(
            front_app_name.as_deref(),
            front_app_bundle_id.as_deref(),
        ) || !prefs.workspace_symbol_roots.is_empty())
    {
        let (_, active_root, _, symbols) = super::collect_active_workspace_symbols_for_inner(
            inner,
            front_app_name.as_deref(),
            front_app_bundle_id.as_deref(),
        );
        for sym in symbols.into_iter().take(16) {
            if !hotword_strs.iter().any(|h| h.eq_ignore_ascii_case(&sym)) {
                hotword_strs.push(sym);
                workspace_symbols_injected += 1;
            }
        }
        if workspace_symbols_injected > 0 {
            log::info!(
                "[symbol-radar] injected {} active workspace symbols from {:?}",
                workspace_symbols_injected,
                active_root
            );
        }
    }
    super::providers::append_host_domain_asr_guidance(inner, &mut hotword_strs);
    hotword_strs.truncate(52);
    let working_languages = prefs.working_languages.clone();
    let chinese_script_preference = prefs.chinese_script_preference;
    let output_language_preference = prefs.output_language_preference;
    let llm_thinking_enabled = prefs.llm_thinking_enabled;
    let expert_output_length_level = pack
        .expert_profile
        .as_ref()
        .map(|profile| profile.output_length_level);
    let (output_length_delta, output_length_override_level) =
        super::take_output_length_hotkey_adjustment(inner, expert_output_length_level);
    let expert_output_length_effective_level = expert_output_length_level.map(|level| {
        output_length_override_level.unwrap_or_else(|| {
            let adjusted = level as i16 + output_length_delta as i16;
            adjusted.clamp(1, 7) as u8
        })
    });
    let mut style_system_prompt = if pack.expert_profile.is_some() {
        crate::types::style_pack_runtime_prompt_with_output_length_delta(&pack, output_length_delta)
    } else {
        if output_length_delta != 0 || output_length_override_level.is_some() {
            log::info!(
                "[style-pack] ignored output length hotkey for non-expert pack {}",
                pack.id
            );
        }
        crate::types::style_pack_runtime_prompt(&pack)
    };
    let raw_uses_llm = mode == PolishMode::Raw && super::raw_style_pack_uses_llm(&pack);
    log::info!(
        "[style-pack] runtime dispatch session_id={} active_pack={} kind={:?} mode={:?} raw_chars={} prompt_chars={} expert_output_length_level={:?} expert_output_length_effective_level={:?} output_length_delta={} output_length_override_level={:?} raw_uses_llm={} translation_active={} hotwords={} working_languages={:?}",
        current_session_id,
        pack.id,
        pack.kind,
        mode,
        raw.text.chars().count(),
        style_system_prompt.chars().count(),
        expert_output_length_level,
        expert_output_length_effective_level,
        output_length_delta,
        output_length_override_level,
        raw_uses_llm,
        translation_active,
        hotword_strs.len(),
        working_languages
    );
    // 对话感知 polish：拉最近 N 分钟的会话作为 LLM 上下文。仅在非翻译路径且非 Raw mode
    // 才有意义（Raw 不走 LLM、翻译走单轮独立 prompt）。窗口=0 时 prior_turns 是空 Vec，
    // polish 路径自动退化成单轮单消息——跟历史行为一致。
    let polish_context_window_minutes = prefs.polish_context_window_minutes;
    let use_polish_history = should_use_polish_history(
        translation_active,
        mode,
        raw_uses_llm,
        polish_context_window_minutes,
        &pack,
    );
    let use_context_notes = should_use_context_notes(
        translation_active,
        mode,
        raw_uses_llm,
        polish_context_window_minutes,
        &pack,
    );
    let mut history_context_count = 0usize;
    let prior_turns: Vec<(String, String)> = if use_polish_history {
        match inner
            .history
            .recent_within_minutes(polish_context_window_minutes)
        {
            Ok(sessions) => {
                let turns = sessions
                    .into_iter()
                    // 只取实际成功润色过的普通听写会话作为上下文：排除失败兜底与 ✦ AI 指令生成历史，
                    // 避免把 AI 指令创作的长文喂给普通听写润色模型造成扩写污染。
                    .filter(|s| {
                        s.error_code.is_none()
                            && !s.final_text.trim().is_empty()
                            && s.style_pack.as_ref().map(|p| p.id.as_str())
                                != Some("builtin.ai_command")
                    })
                    .take(2)
                    .map(|s| (s.raw_transcript, s.final_text))
                    .collect::<Vec<_>>();
                history_context_count = turns.len();
                turns
            }
            Err(e) => {
                log::warn!("[coord] fetch polish context failed: {e}; fall back to single-turn");
                Vec::new()
            }
        }
    } else if use_context_notes {
        match inner
            .history
            .recent_within_minutes(polish_context_window_minutes)
        {
            Ok(sessions) => {
                let notes = sessions
                    .into_iter()
                    .filter(|s| s.error_code.is_none())
                    .filter_map(|s| context_note_for_prompt(&s.raw_transcript))
                    .take(EXPERT_CONTEXT_MAX_TURNS)
                    .collect::<Vec<_>>();
                history_context_count = notes.len();
                if !notes.is_empty() {
                    let capsule = crate::types::ProjectContextCapsule::from_recent_notes(
                        &notes,
                        polish_context_window_minutes,
                    );
                    style_system_prompt =
                        crate::types::append_project_context_capsule_to_style_prompt(
                            &style_system_prompt,
                            &capsule,
                        );
                    log::info!(
                        "[style-pack] attached project context capsule active_pack={} notes={} truncated={} prompt_chars={}",
                        pack.id,
                        capsule.notes.len(),
                        capsule.truncated,
                        style_system_prompt.chars().count()
                    );
                }
                Vec::new()
            }
            Err(e) => {
                log::warn!("[coord] fetch polish context failed: {e}; fall back to single-turn");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    let mut applied_style_memory_count = 0usize;
    if should_use_style_memory(translation_active, mode) {
        match inner.style_memory.get() {
            Ok(profile) => {
                if profile.enabled {
                    let count =
                        active_style_memory_entry_count(&profile, front_app.as_deref(), &pack);
                    let updated_prompt = append_style_memory_to_style_prompt(
                        &style_system_prompt,
                        &profile,
                        front_app.as_deref(),
                        &pack,
                    );
                    if updated_prompt.len() != style_system_prompt.len() {
                        style_system_prompt = updated_prompt;
                        applied_style_memory_count = count;
                        log::info!(
                            "[style-memory] attached confirmed preference summary active_pack={} count={} prompt_chars={}",
                            pack.id,
                            applied_style_memory_count,
                            style_system_prompt.chars().count()
                        );
                    }
                }
            }
            Err(e) => {
                log::warn!("[style-memory] read failed; skipping style memory: {e}");
            }
        }
    }

    let mut used_clipboard_context = false;
    if !translation_active && (mode != PolishMode::Raw || raw_uses_llm) {
        if let Some(clip_ref) = captured_live_clipboard.as_deref() {
            style_system_prompt =
                crate::live_clipboard::append_live_clipboard_reference_to_style_prompt(
                    &style_system_prompt,
                    clip_ref,
                );
            used_clipboard_context = true;
            log::info!(
                "[live-clipboard] attached copied reference to polish prompt (chars={})",
                clip_ref.chars().count()
            );
        }
    }

    if let Some(fmt_hint) = inline_format_hint.as_deref() {
        style_system_prompt.push_str(&format!(
            "\n\n# 本次口头排版微指令\n用户要求将本段内容整理为：{fmt_hint}。请严格按该结构排版且不添加引导废话。"
        ));
    }

    let air_gap_eval = stype_domain::evaluate_privacy_air_gap(
        &prefs.privacy_air_gap,
        front_app_name.as_deref(),
        front_app_bundle_id.as_deref(),
    );

    let scene_route_applied = scene_recognition_route
        .as_ref()
        .map(|route| route.applied)
        .unwrap_or(false);
    let expert_pack = style_pack_is_expert_lane(&pack);
    let stream_guard = decide_streaming_insert(
        prefs.streaming_insert,
        translation_active,
        mode,
        raw_uses_llm,
        personal_term_correction_available,
        &correction_rules,
        scene_route_applied,
        expert_pack,
    );
    let streaming_eligible = stream_guard.eligible;
    let exact_correction_required =
        personal_term_correction_available || has_enabled_correction_rules(&correction_rules);
    latency.stream_guard_reason = Some(stream_guard.reason.to_string());
    log::info!(
        "[coord] polish dispatch: translation={translation_active} mode={mode:?} streaming_eligible={streaming_eligible} stream_guard={} exact_correction_required={exact_correction_required} expert_pack={expert_pack} scene_route_applied={scene_route_applied}",
        stream_guard.reason
    );

    let captured_selection = inner.active_dictation_selection.lock().take();
    let captured_selection_present = captured_selection
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    inner
        .active_selection_attached
        .store(false, Ordering::SeqCst);
    let explicit_command_mode = inner.command_modifier_seen.load(Ordering::SeqCst);
    let auto_command_mode = prefs.inline_meta_commands_enabled
        && stype_intent::classify_voice_command_intent(&raw.text, captured_selection_present);
    let command_track_active = !translation_active && (explicit_command_mode || auto_command_mode);

    let mut prior_turns = prior_turns;
    let fast_light_rectify = should_use_fast_light_rectifier(
        translation_active,
        command_track_active,
        mode,
        expert_pack,
        scene_route_applied,
        &pack,
        &raw.text,
    ) && inline_format_hint.is_none();
    if fast_light_rectify {
        // 用 ~350 字 Byte-0 静态极速同音纠偏微指令替代 1600 字长篇规则，并最多附带最近 1 轮历史以压低首 token 延迟
        let mut fast_prompt =
            crate::polish::prompts::fast_light_rectify_system_prompt().to_string();
        if let Some(clip_ref) = captured_live_clipboard.as_deref() {
            fast_prompt = crate::live_clipboard::append_live_clipboard_reference_to_style_prompt(
                &fast_prompt,
                clip_ref,
            );
        }
        style_system_prompt = fast_prompt;
        if prior_turns.len() > 1 {
            prior_turns.truncate(1);
        }
        log::info!(
            "[coord] fast_light_rectify active (raw_chars={} prior_turns={} has_field_tail={})",
            raw.text.chars().count(),
            prior_turns.len(),
            captured_preceding_field_tail.is_some()
        );
    }

    if !air_gap_eval.enforced
        && !translation_active
        && !command_track_active
        && (mode != PolishMode::Raw || raw_uses_llm)
    {
        if let Some(field_tail) = captured_preceding_field_tail.as_deref() {
            style_system_prompt.push_str(&format!(
                "{}# 输入框紧邻前文（仅供语境与同音词消歧参考，严禁重复输出前文）\n「{}」",
                crate::polish::DYNAMIC_PROMPT_TAIL_MARKER,
                field_tail
            ));
        }
    }

    let has_live_cursor_session = inner
        .live_cursor
        .lock()
        .as_ref()
        .map(|h| h.session_id)
        == Some(current_session_id);

    let conversational_cap = if has_live_cursor_session { 56 } else { 28 };
    let fast_short_bypass = !command_track_active
        && !used_clipboard_context
        && (!raw_uses_llm
            && (should_fast_bypass_short_utterance(
                prefs.short_utterance_bypass,
                prefs.short_utterance_max_chars,
                translation_active,
                mode,
                expert_pack,
                &pack,
                &raw.text,
            ) || should_fast_bypass_clean_conversational(
                prefs.short_utterance_bypass || has_live_cursor_session,
                conversational_cap,
                translation_active,
                mode,
                expert_pack,
                &pack,
                &raw.text,
            )));

    let mut command_web_citations: Vec<crate::types::WebCitation> = Vec::new();
    let effective_front_app_for_polish = if prefs.ambient_host_adaptation_enabled {
        front_app.as_deref()
    } else {
        None
    };

    let (polished, polish_error, already_streamed, llm_first_token_ms) = if air_gap_eval.enforced
        && air_gap_eval.block_cloud_llm
    {
        log::info!(
            "[air-gap] Privacy Air-Gap blocked cloud LLM polish for {:?}; keeping local deterministic text",
            air_gap_eval.matched_pattern
        );
        latency.fast_bypass_reason = Some("privacyAirGap".into());
        (raw.text.trim().to_string(), None, false, None)
    } else if !command_track_active
        && should_keep_raw_after_processing_esc(inner, current_session_id)
    {
        log::info!(
            "[coord] Esc pressed during Processing — skipping cloud polish and preserving raw speech ({} chars)",
            raw.text.chars().count()
        );
        latency.fast_bypass_reason = Some("escSkipCloudPolish".into());
        (raw.text.trim().to_string(), None, false, None)
    } else if command_track_active {
        super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id).await;
        inner.command_modifier_seen.store(true, Ordering::SeqCst);
        let sel_clean = captured_selection
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if sel_clean.is_none() && !air_gap_eval.enforced {
            if let Some(search_query) = crate::web_grounding::detect_web_search_query(raw.text.trim()) {
                emit_capsule(
                    inner,
                    CapsuleState::Polishing,
                    0.0,
                    elapsed,
                    Some("✦ 正在联网检索实时信息…".into()),
                    None,
                );
                command_web_citations =
                    crate::web_grounding::fetch_grounded_citations(&search_query).await;
                log::info!(
                    "[web-grounding] query={:?} -> {} citation(s)",
                    search_query,
                    command_web_citations.len()
                );
            }
        }
        emit_capsule(
            inner,
            CapsuleState::Polishing,
            0.0,
            elapsed,
            Some(if command_web_citations.is_empty() {
                "✦ AI 思考生成中…".into()
            } else {
                format!("✦ 已检索 {} 处来源 · 正在整合成稿…", command_web_citations.len())
            }),
            None,
        );
        if let Some(sel) = sel_clean {
            log::info!(
                "[coord] ✦ AI Command track (selectionRewrite): sel_chars={} inst_chars={}",
                sel.chars().count(),
                raw.text.chars().count()
            );
        } else {
            log::info!(
                "[coord] ✦ AI Command track (cursorGenerate): inst_chars={} citations={}",
                raw.text.chars().count(),
                command_web_citations.len()
            );
        }

        let grounded_ref_owned: Option<String> = if command_web_citations.is_empty() {
            captured_live_clipboard.clone()
        } else {
            let cite_block = crate::web_grounding::format_citations_for_prompt(&command_web_citations);
            match captured_live_clipboard.as_deref() {
                Some(clip) if !clip.trim().is_empty() => Some(format!("{cite_block}\n\n{clip}")),
                _ => Some(cite_block),
            }
        };

        let first_token_ms = Arc::new(AtomicU64::new(0));
        let first_token_for_delta = Arc::clone(&first_token_ms);
        let cancel_for_stream = &session_cancel_token;
        let started_for_delta = processing_started_at;

        let stream_res = super::providers::execute_ai_command_streaming(
            raw.text.trim(),
            sel_clean,
            grounded_ref_owned.as_deref(),
            &hotword_strs,
            chinese_script_preference,
            llm_thinking_enabled,
            move |_delta: &str| {
                let now_ms = elapsed_since(started_for_delta).max(1);
                first_token_for_delta
                    .compare_exchange(0, now_ms, Ordering::SeqCst, Ordering::SeqCst)
                    .ok();
            },
            move || cancel_for_stream.load(Ordering::SeqCst),
        )
        .await;

        let recorded_first_token_ms = match first_token_ms.load(Ordering::SeqCst) {
            0 => None,
            ms => Some(ms),
        };

        match stream_res {
            Ok(generated) => (generated, None, false, recorded_first_token_ms),
            Err(stream_err) => {
                log::warn!(
                    "[coord] ✦ AI Command streaming failed ({stream_err}); retrying unary execute_ai_command"
                );
                match super::providers::execute_ai_command_text(
                    raw.text.trim(),
                    sel_clean,
                    grounded_ref_owned.as_deref(),
                    &hotword_strs,
                    chinese_script_preference,
                    llm_thinking_enabled,
                )
                .await
                {
                    Ok(generated) => (generated, None, false, None),
                    Err(err) => {
                        log::warn!(
                            "[coord] ✦ AI Command LLM failed, falling back to raw speech: {err}"
                        );
                        (raw.text.trim().to_string(), Some(err.to_string()), false, None)
                    }
                }
            }
        }
    } else if fast_short_bypass {
        log::info!(
            "[coord] short-utterance fast bypass triggered (chars={})",
            raw.text.trim().chars().count()
        );
        latency.fast_bypass_reason = Some("shortUtterance".into());
        (raw.text.trim().to_string(), None, false, None)
    } else if translation_active {
        log::info!(
            "[coord] translation mode → target=\u{300C}{}\u{300D} working={:?} front_app={:?}",
            translation_target,
            working_languages,
            front_app
        );
        let (p, e) = translate_or_passthrough(
            &raw,
            &translation_target,
            &working_languages,
            chinese_script_preference,
            output_language_preference,
            llm_thinking_enabled,
            front_app.as_deref(),
        )
        .await;
        (p, e, false, None)
    } else if streaming_eligible && !has_live_cursor_session {
        let stream_corrector = if personal_term_correction_available
            || has_enabled_correction_rules(&correction_rules)
            || prefs.phonetic_lexicon_enabled
        {
            let mut canonical: Vec<String> = vocab_entries
                .iter()
                .filter(|e| e.enabled)
                .map(|e| e.phrase.clone())
                .collect();
            canonical.extend(hotword_strs.iter().cloned());
            let mut alias_rules = Vec::new();
            for entry in vocab_entries.iter().filter(|e| e.enabled) {
                for alias in entry
                    .pronunciation_aliases
                    .iter()
                    .chain(entry.wrong_transcripts.iter())
                {
                    alias_rules.push(stype_lexicon::StreamingAliasRule {
                        from: alias.clone(),
                        to: entry.phrase.clone(),
                    });
                }
            }
            for rule in correction_rules.iter().filter(|r| r.enabled) {
                if !rule.pattern.contains("{num}") {
                    alias_rules.push(stype_lexicon::StreamingAliasRule {
                        from: rule.pattern.clone(),
                        to: rule.replacement.clone(),
                    });
                }
            }
            Some(Arc::new(Mutex::new(
                stype_lexicon::StreamingLookaheadCorrector::new(
                    canonical,
                    alias_rules,
                    prefs.phonetic_fuzzy_enabled,
                ),
            )))
        } else {
            None
        };
        run_streaming_polish(
            inner,
            current_session_id,
            &raw,
            mode,
            &hotword_strs,
            &style_system_prompt,
            &working_languages,
            chinese_script_preference,
            output_language_preference,
            llm_thinking_enabled,
            effective_front_app_for_polish,
            &prior_turns,
            processing_started_at,
            stream_corrector,
        )
        .await
    } else {
        let watchdog_budgets_ms = dictation_polish_watchdog_budgets(
            command_track_active,
            translation_active,
            expert_pack,
            mode,
        );
        let (p, e, first_ms, watchdog_bypass) = run_buffered_streaming_polish(
            inner,
            BufferedStreamingPolishRequest {
                session_id: current_session_id,
                cancel_token: &session_cancel_token,
                raw: &raw,
                mode,
                hotwords: &hotword_strs,
                style_system_prompt: &style_system_prompt,
                working_languages: &working_languages,
                chinese_script_preference,
                output_language_preference,
                llm_thinking_enabled,
                front_app: effective_front_app_for_polish,
                prior_turns: &prior_turns,
                elapsed_ms: elapsed,
                processing_started_at,
                suppress_capsule_preview: has_live_cursor_session,
                watchdog_budgets_ms,
            },
        )
        .await;
        if let Some(reason) = watchdog_bypass {
            latency.fast_bypass_reason = Some(reason.to_string());
        }
        (p, e, false, first_ms)
    };
    if let Some(ms) = llm_first_token_ms {
        latency.llm_first_token_ms = Some(ms);
    }
    if !fast_short_bypass {
        latency.llm_done_ms = Some(elapsed_since(processing_started_at));
        if let Some(cached_tok) = super::providers::flush_recorded_llm_usage() {
            latency.cached_prompt_tokens = Some(cached_tok);
        }
    }

    let mut polished = polished;
    if !already_streamed && personal_term_correction_available {
        let (final_personal_text, final_personal_corrections) =
            apply_personal_term_corrections_to_text(
                &polished,
                &vocab_entries,
                front_app_name.as_deref(),
                front_app_bundle_id.as_deref(),
            );
        if final_personal_text != polished {
            log::info!(
                "[coord] personal terms adjusted final text (matches={} chars {} → {})",
                final_personal_corrections.len(),
                polished.chars().count(),
                final_personal_text.chars().count()
            );
            personal_term_correction_count += final_personal_corrections.len();
            personal_term_corrections.extend(final_personal_corrections);
            polished = final_personal_text;
        }
    }

    let mut polished = finalize_polished_text(
        polished,
        translation_active,
        raw_uses_llm,
        if command_track_active {
            PolishMode::Structured
        } else {
            mode
        },
        &polish_error,
        chinese_script_preference,
        &correction_rules,
        already_streamed,
    );
    let style_pack_format_validation = if !translation_active
        && !command_track_active
        && polish_error.is_none()
        && pack.expert_profile.is_some()
    {
        let execution_plan = crate::types::style_pack_execution_plan(&pack, output_length_delta);
        if !execution_plan.required_output_headings.is_empty() {
            let mut validation =
                crate::types::validate_style_pack_output_format(&execution_plan, &polished);
            if !validation.passed {
                if let Some((repaired, repaired_validation)) =
                    crate::types::apply_style_pack_format_only_repair(
                        &execution_plan,
                        &polished,
                        &validation,
                    )
                {
                    log::warn!(
                        "[style-pack] format-only repair applied active_pack={} validator={} repaired={:?}",
                        pack.id,
                        validation.validator_id,
                        repaired_validation.repaired_headings
                    );
                    polished = repaired;
                    validation = repaired_validation;
                }
            }
            if validation.passed {
                log::info!(
                    "[style-pack] format validation passed active_pack={} validator={} headings={}",
                    pack.id,
                    validation.validator_id,
                    validation.required_headings.len()
                );
            } else {
                log::warn!(
                    "[style-pack] format validation missing headings active_pack={} validator={} missing={:?}",
                    pack.id,
                    validation.validator_id,
                    validation.missing_headings
                );
            }
            Some(validation)
        } else {
            None
        }
    } else {
        None
    };
    // Stype 2.0 Semantic Truth Lock™ — Pre-Insertion Deterministic Verification & Guard!
    // Must execute BEFORE `inserter.insert` so hallucinated number drops, negation flips, or
    // deleted personal dictionary terms can be intercepted before touching the user's app!
    let effective_truth_policy = if !prefs.semantic_truth_lock_enabled {
        crate::types::TruthLockPolicy::Off
    } else {
        prefs.truth_lock_policy
    };
    let locked_terms_for_audit: Vec<String> = personal_term_corrections
        .iter()
        .map(|c| c.to.clone())
        .collect();
    let mut truth_lock_auto_guarded = false;
    let truth_audit = if effective_truth_policy != crate::types::TruthLockPolicy::Off
        && !command_track_active
    {
        let initial_audit = stype_intent::audit_truth_lock_and_diff(
            &asr_raw_transcript,
            &polished,
            &locked_terms_for_audit,
            translation_active,
        );
        if initial_audit.status == stype_domain::TruthLockSummaryStatus::Warning
            && effective_truth_policy == crate::types::TruthLockPolicy::AutoGuard
            && !already_streamed
            && !translation_active
        {
            let deterministic_safe = finalize_polished_text(
                raw.text.trim().to_string(),
                false,
                false,
                PolishMode::Raw,
                &None,
                chinese_script_preference,
                &correction_rules,
                false,
            );
            if !deterministic_safe.trim().is_empty() && deterministic_safe != polished {
                log::warn!(
                    "[truth-lock] AutoGuard intercepted LLM drift (missing_nums={:?}, missing_terms={:?}, neg_dropped={}); restoring deterministic safe text",
                    initial_audit.missing_numbers,
                    initial_audit.missing_locked_terms,
                    initial_audit.negation_dropped
                );
                polished = deterministic_safe;
                truth_lock_auto_guarded = true;
            }
            stype_intent::audit_truth_lock_and_diff(
                &asr_raw_transcript,
                &polished,
                &locked_terms_for_audit,
                translation_active,
            )
        } else {
            initial_audit
        }
    } else {
        stype_domain::TruthLockAuditResult::default()
    };

    // 原子化最后一次 cancel 检查 + 转 Inserting：
    // 在同一 lock 内决定「丢弃」还是「进入 Inserting」。一旦设到 Inserting，
    // cancel_session 就拒绝介入（Cmd+V 已发出，撤销不掉）。这是 audit HIGH #2 的修复，
    // 之前 check 与 inserter.insert 之间有窗口期。
    //
    // 流式路径例外：`already_streamed = true` 表示字符已经一边流一边落到光标了，
    // 撤销不掉。即使 cancel 旗在中途被立起来，也只能尊重「已经发生」的事实，进入
    // Inserting 状态完成 history / vocab 等收尾工作。
    // 若存在前序后台润色会话尚未完成上屏，等待其先落字以严格保持 FIFO 语句顺序。
    if let Some(prev_rx) = prev_finalize_rx.take() {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(20), prev_rx).await;
    }

    // Stype 2.0 ✦ AI 指令双模式胶囊工作台（Morphing Capsule State 2）：
    // - 有选区：展示红绿对比（SurgicalDiff），支持确认替换 / 继续口述微调 / 复制 / 放弃；
    // - 无选区：展示光标旁微卡片工作台（CommandCard，含可折叠实时联网信源），支持净文填入光标 / 继续口述追问 / 复制 / 关闭，绝不盲灌聊天框！
    if command_track_active
        && !already_streamed
        && polish_error.is_none()
        && inner.prefs.get().surgical_diff_preview_enabled
        && !session_cancel_token.load(Ordering::SeqCst)
        && !polished.trim().is_empty()
    {
        let preview_created_at = Utc::now().to_rfc3339();
        latency.total_ms = Some(elapsed_since(processing_started_at));
        let preview_pack = StylePackSessionSnapshot {
            id: "builtin.ai_command".into(),
            name: if captured_selection_present {
                "✦ AI 选区改写".into()
            } else {
                "✦ AI 指令工作台".into()
            },
            kind: crate::types::StylePackKind::Builtin,
            base_mode: PolishMode::Structured,
            expert_profile_kind: None,
            output_length_level: None,
            tags: vec!["ai-command".into()],
        };
        let preview_usage = ContextUsageSnapshot {
            used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
            used_selection: captured_selection_present,
            used_clipboard: used_clipboard_context || !command_web_citations.is_empty(),
            ..ContextUsageSnapshot::default()
        };
        let preview_evidence = ContextEvidenceSnapshot::default();
        let prepared_session = DictationSession {
            id: history_session_id.clone(),
            created_at: preview_created_at.clone(),
            raw_transcript: asr_raw_transcript.clone(),
            final_text: polished.clone(),
            mode: PolishMode::Structured,
            app_bundle_id: front_app_bundle_id.clone(),
            app_name: front_app_name.clone(),
            window_title: None,
            app_profile_id: Some(app_profile_id.clone()),
            app_profile_label: Some(app_profile_label.clone()),
            insert_status: InsertStatus::Inserted,
            error_code: None,
            duration_ms: Some(raw.duration_ms),
            dictionary_entry_count: Some(0),
            latency: Some(latency.clone()),
            style_pack: Some(preview_pack.clone()),
            style_pack_format_validation: None,
            context_usage: preview_usage.clone(),
            context_evidence: preview_evidence.clone(),
            scene_recognition_route: None,
            personal_term_correction_count,
            personal_term_corrections: personal_term_corrections.clone(),
        };
        let prepared_card = DictationResultCardPayload {
            session_id: history_session_id.clone(),
            created_at: preview_created_at,
            final_text_preview: preview_text(&polished, 120),
            style_pack: Some(preview_pack),
            style_pack_format_validation: None,
            app_name: front_app_name.clone(),
            app_bundle_id: front_app_bundle_id.clone(),
            insert_status: InsertStatus::Inserted,
            error_code: None,
            latency: Some(latency.clone()),
            personal_term_correction_count,
            context_usage: preview_usage,
            context_evidence: preview_evidence,
            scene_recognition_route: None,
        };
        if let Some(orig_sel) = captured_selection
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if orig_sel != polished.trim() {
                {
                    let mut state = inner.state.lock();
                    if state.session_id == current_session_id {
                        state.phase = SessionPhase::Idle;
                        state.focus_target = None;
                    }
                }
                inner.active_air_gap_enforced.store(false, Ordering::SeqCst);
                restore_prepared_windows_ime_session(inner, current_session_id);
                super::capsule_morph::present_surgical_diff_preview(
                    inner,
                    captured_focus_target,
                    front_app_bundle_id,
                    asr_raw_transcript,
                    orig_sel.to_string(),
                    polished,
                    prepared_session,
                    prepared_card,
                );
                return Ok(());
            }
        } else {
            {
                let mut state = inner.state.lock();
                if state.session_id == current_session_id {
                    state.phase = SessionPhase::Idle;
                    state.focus_target = None;
                }
            }
            inner.active_air_gap_enforced.store(false, Ordering::SeqCst);
            restore_prepared_windows_ime_session(inner, current_session_id);
            super::capsule_morph::present_command_card_preview(
                inner,
                captured_focus_target,
                front_app_bundle_id,
                asr_raw_transcript,
                polished,
                command_web_citations,
                prepared_session,
                prepared_card,
            );
            return Ok(());
        }
    }

    let keep_raw_on_esc = clear_keep_raw_after_processing_esc(inner, current_session_id);
    let proceed_to_insert = {
        let mut state = inner.state.lock();
        if session_cancel_token.load(Ordering::SeqCst) && !already_streamed && !keep_raw_on_esc {
            if state.session_id == current_session_id {
                state.phase = SessionPhase::Idle;
                state.focus_target = None;
            }
            false
        } else {
            if state.session_id == current_session_id {
                state.phase = SessionPhase::Inserting;
            }
            true
        }
    };
    if !proceed_to_insert {
        log::info!(
            "[coord] cancel detected before insert — discarding output (chars={})",
            polished.chars().count()
        );
        super::live_cursor::rollback_live_cursor_for_session(inner, current_session_id).await;
        restore_prepared_windows_ime_session(inner, current_session_id);
        return Ok(());
    }

    let mut already_streamed = already_streamed;
    if !already_streamed && has_live_cursor_session {
        if let super::live_cursor::LiveCursorFinalizeOutcome::CommittedOnScreen {
            final_text,
            ..
        } = super::live_cursor::finalize_live_cursor_for_session(
            inner,
            current_session_id,
            &polished,
        )
        .await
        {
            polished = final_text;
            already_streamed = true;
            if latency.first_insert_ms.is_none() {
                latency.first_insert_ms = latency.asr_first_partial_ms;
            }
        }
    }

    let focus_target = captured_focus_target;
    let focus_ready_for_paste = if already_streamed {
        true
    } else {
        log::info!(
            "[coord] restoring insertion focus target: {:?}",
            focus_target
        );
        let ready = restore_focus_target_if_possible(focus_target);
        log::info!("[coord] insertion focus ready: {ready}");
        ready
    };
    let prefs = inner.prefs.get();
    let restore_clipboard = prefs.restore_clipboard_after_paste || captured_live_clipboard_image;
    let allow_non_tsf_insertion_fallback = prefs.allow_non_tsf_insertion_fallback;
    let paste_shortcut = prefs.paste_shortcut;
    let macos_ax_direct = prefs.macos_ax_direct_insert_enabled;
    // 流式路径下，字符已经通过 Unicode keystroke 落到光标处，跳过 inserter.insert。
    if !already_streamed {
        inner.live_clipboard.lock().note_self_clipboard_write(&polished);
    }
    let status = if already_streamed {
        log::info!(
            "[coord] insertion skipped: {} chars already streamed via unicode_keystroke (polish_error={:?})",
            polished.chars().count(),
            polish_error
        );
        InsertStatus::Inserted
    } else if focus_ready_for_paste {
        #[cfg(target_os = "windows")]
        {
            let _ = macos_ax_direct;
            let ime_target = capture_ime_submit_target();
            insert_with_windows_ime_first(
                inner,
                current_session_id,
                &polished,
                restore_clipboard,
                allow_non_tsf_insertion_fallback,
                paste_shortcut,
                ime_target,
            )
            .await
        }
        #[cfg(target_os = "macos")]
        {
            log::info!(
                "[coord] insertion start: chars={} restore_clipboard={restore_clipboard} ax_direct={macos_ax_direct}",
                polished.chars().count()
            );
            inner.inserter.insert_macos_with_ax_preference(
                &polished,
                restore_clipboard,
                macos_ax_direct,
                front_app_bundle_id.as_deref(),
                paste_shortcut,
            )
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let _ = macos_ax_direct;
            log::info!(
                "[coord] insertion start: chars={} restore_clipboard={restore_clipboard}",
                polished.chars().count()
            );
            inner
                .inserter
                .insert(&polished, restore_clipboard, paste_shortcut)
        }
    } else {
        log::warn!(
            "[coord] original insertion target is not foreground; copied output without paste"
        );
        if allow_non_tsf_insertion_fallback {
            inner.inserter.copy_fallback(&polished)
        } else {
            InsertStatus::Failed
        }
    };
    log::info!("[coord] insertion result: {status:?}");
    if matches!(status, InsertStatus::Inserted | InsertStatus::PasteSent)
        && matches_auto_send_enter_app(
            &prefs.auto_send_enter_apps,
            front_app_name.as_deref(),
            front_app_bundle_id.as_deref(),
        )
    {
        tokio::time::sleep(std::time::Duration::from_millis(35)).await;
        if let Err(err) = inner.inserter.simulate_return_key() {
            log::warn!("[insertion] auto-send Return key failed: {err}");
        } else {
            log::info!("[insertion] auto-send Return key dispatched for {:?}", front_app_name);
        }
    }
    restore_prepared_windows_ime_session(inner, current_session_id);
    latency.insert_done_ms = Some(elapsed_since(processing_started_at));
    let inserted_chars = polished.chars().count() as u32;

    // 累计每条 enabled 词条在最终文本中的命中次数。
    // 用 polished（最终插入的文本）扫描，与用户实际看到的输出一致。
    let total_hits: u64 = match inner.vocab.record_hits(&polished) {
        Ok(n) => n,
        Err(e) => {
            log::error!("[coord] record_hits failed: {e}");
            0
        }
    };
    // 词汇本页面在打开时通常需要立即看到 hits 增长，否则用户得手动切走再切回来才刷新。
    // 命中数 > 0 时通知前端：Vocab 页面订阅 vocab:updated 即时 listVocab() 重新加载。
    if total_hits > 0 {
        if let Some(app) = inner.app.lock().clone() {
            let _ = app.emit("vocab:updated", total_hits);
        }
    }

    // polish 失败时在 history 里标记 polishFailed，让用户能在历史详情看到为什么这次输出
    // 不是预期的 mode 风格。即使失败也不丢词 — final_text 仍是原文（保留"用户的话不丢"语义）。
    let error_code = dictation_error_code(
        status,
        polish_error.is_some(),
        focus_ready_for_paste,
        allow_non_tsf_insertion_fallback,
    )
    .map(str::to_string);
    let tsf_required_insert_failed = error_code.as_deref() == Some("windowsImeTsfRequired");

    let history_created_at = Utc::now().to_rfc3339();
    if status == InsertStatus::Inserted && latency.first_insert_ms.is_none() {
        latency.first_insert_ms = latency.insert_done_ms;
    }
    latency.total_ms = Some(elapsed_since(processing_started_at));
    let context_usage = ContextUsageSnapshot {
        used_app_context: front_app_name.is_some() || front_app_bundle_id.is_some(),
        used_selection: command_track_active && captured_selection_present,
        used_clipboard: used_clipboard_context,
        used_history_context: history_context_count > 0 && !command_track_active,
        used_personal_terms: personal_term_correction_count > 0,
        used_style_pack: !command_track_active && (mode != PolishMode::Raw || raw_uses_llm),
        used_scene_recognition: scene_recognition_route.is_some() && !command_track_active,
        used_style_memory: applied_style_memory_count > 0 && !command_track_active,
    };
    let mut context_evidence = build_context_evidence(
        history_context_count,
        polish_context_window_minutes,
        total_hits,
        personal_term_correction_count,
    );
    context_evidence.applied_style_memory_count =
        applied_style_memory_count.min(u32::MAX as usize) as u32;

    let mut trace_dag = build_v2_session_trace_dag(
        &history_session_id,
        warm_stream_hit,
        pre_roll_ms,
        saved_wav_duration_ms.is_some(),
        &latency,
        &style_pack_snapshot,
        scene_recognition_route.as_ref(),
        &personal_term_corrections,
        status,
    );
    if command_track_active {
        trace_dag.track_mode = stype_domain::DictationTrackMode::Command;
    }
    trace_dag.air_gap_enforced = air_gap_eval.enforced;
    trace_dag.air_gap_matched_app = air_gap_eval.matched_pattern.clone();
    trace_dag.workspace_symbols_injected = workspace_symbols_injected;
    trace_dag.truth_lock_status = truth_audit.status;
    trace_dag.meta_commands_applied = inline_cmd_result
        .applied_commands
        .iter()
        .map(|c| c.replacement_summary.clone())
        .collect();
    if !trace_dag.meta_commands_applied.is_empty() {
        trace_dag.stages.insert(
            1,
            stype_domain::PipelineStageSpan {
                stage: stype_domain::PipelineStageKind::SpokenMetaCommand,
                status: stype_domain::StageOutcomeStatus::Applied,
                duration_ms: 0,
                summary: format!("执行 {} 项口头顺嘴微指令", trace_dag.meta_commands_applied.len()),
                details: trace_dag.meta_commands_applied.clone(),
            },
        );
    }
    if prefs.semantic_truth_lock_enabled {
        let mut details = Vec::new();
        if !truth_audit.missing_numbers.is_empty() {
            details.push(format!("数值变动提示: {:?}", truth_audit.missing_numbers));
        }
        if truth_audit.negation_dropped {
            details.push("否定词极性可能被弱化".to_string());
        }
        trace_dag.stages.push(stype_domain::PipelineStageSpan {
            stage: stype_domain::PipelineStageKind::SemanticTruthLock,
            status: if truth_audit.status == stype_domain::TruthLockSummaryStatus::Warning {
                stype_domain::StageOutcomeStatus::Fallback
            } else {
                stype_domain::StageOutcomeStatus::Applied
            },
            duration_ms: 0,
            summary: format!(
                "真值锁状态: {:?} (锚点 {} 处)",
                truth_audit.status,
                truth_audit.locked_anchors.len()
            ),
            details,
        });
    }
    let effective_style_pack_snapshot = if command_track_active {
        StylePackSessionSnapshot {
            id: "builtin.ai_command".into(),
            name: if captured_selection_present {
                "✦ AI 选区改写".into()
            } else {
                "✦ AI 指令生成".into()
            },
            kind: crate::types::StylePackKind::Builtin,
            base_mode: PolishMode::Structured,
            expert_profile_kind: None,
            output_length_level: None,
            tags: vec!["ai-command".into()],
        }
    } else {
        style_pack_snapshot.clone()
    };
    let raw_for_xray = asr_raw_transcript.clone();
    let session = DictationSession {
        id: history_session_id.clone(),
        created_at: history_created_at.clone(),
        raw_transcript: asr_raw_transcript,
        final_text: polished.clone(),
        mode: if command_track_active {
            PolishMode::Structured
        } else {
            mode
        },
        app_bundle_id: front_app_bundle_id.clone(),
        app_name: front_app_name.clone(),
        window_title: None,
        app_profile_id: Some(app_profile_id),
        app_profile_label: Some(app_profile_label),
        insert_status: status,
        error_code: error_code.clone(),
        duration_ms: Some(raw.duration_ms),
        // 历史详情页的"X 个热词"显示：用本次实际命中次数（每个匹配实例算一次），
        // 比"启用词条总数"更能反映本段口述命中了多少。u64 → u32 截断对单段听写足够。
        dictionary_entry_count: Some(total_hits.min(u32::MAX as u64) as u32),
        latency: Some(latency.clone()),
        style_pack: Some(effective_style_pack_snapshot),
        style_pack_format_validation: style_pack_format_validation.clone(),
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
        log::error!("[coord] history append failed: {e}");
    }
    if let Err(e) = crate::persistence::save_session_trace(&trace_dag) {
        log::warn!("[coord] save session trace failed: {e}");
    }
    if status == InsertStatus::Inserted
        && !command_track_active
        && inner.prefs.get().post_insert_edit_learning_enabled
        && polished.trim().chars().count() >= 2
    {
        super::schedule_post_insert_observation(
            inner,
            history_session_id.clone(),
            front_app_name.clone(),
            polished.clone(),
        );
    }
    let xray_session_id = history_session_id.clone();
    if local_failover_used || truth_lock_auto_guarded {
        log::info!(
            "[coord] silent resilience guard active (local_failover={local_failover_used}, truth_auto_guarded={truth_lock_auto_guarded})"
        );
    }
    emit_result_card(
        inner,
        DictationResultCardPayload {
            session_id: history_session_id,
            created_at: history_created_at,
            final_text_preview: preview_text(&polished, 120),
            style_pack: Some(style_pack_snapshot),
            style_pack_format_validation,
            app_name: front_app_name.clone(),
            app_bundle_id: front_app_bundle_id.clone(),
            insert_status: status,
            error_code: error_code.clone(),
            latency: Some(latency.clone()),
            personal_term_correction_count,
            context_usage,
            context_evidence,
            scene_recognition_route,
        },
    );
    inner.active_air_gap_enforced.store(false, Ordering::SeqCst);

    let still_current = {
        let mut state = inner.state.lock();
        if state.session_id == current_session_id {
            state.phase = SessionPhase::Idle;
            state.focus_target = None;
            true
        } else {
            false
        }
    };

    if still_current && !command_track_active && matches!(status, InsertStatus::Inserted | InsertStatus::PasteSent) {
        super::capsule_morph::record_last_reversible_insert(
            inner,
            xray_session_id,
            focus_target,
            front_app_bundle_id,
            raw_for_xray,
            &polished,
        );
    }

    // 落字无痕原则：只要文字已成功上屏到目标输入框，文字本身就是最好的确认，胶囊立即静默收起；
    // 仅在无焦点回退到剪贴板或上屏失败时，短暂提示用户粘贴或排障。
    let quiet_inserted =
        !tsf_required_insert_failed && matches!(status, InsertStatus::Inserted | InsertStatus::PasteSent);
    if quiet_inserted {
        if still_current {
            emit_session_capsule(
                inner,
                current_session_id,
                CapsuleState::Idle,
                0.0,
                elapsed,
                None,
                None,
            );
        }
    } else {
        let fallback_message = if tsf_required_insert_failed {
            Some("TSF 未上屏，已禁止非 TSF 兜底".to_string())
        } else {
            match status {
                InsertStatus::CopiedFallback => Some(if cfg!(target_os = "windows") {
                    "已复制，请 Ctrl+V".to_string()
                } else {
                    "已复制，请 ⌘V 粘贴".to_string()
                }),
                _ => Some("插入失败".to_string()),
            }
        };
        let terminal_state = if matches!(status, InsertStatus::CopiedFallback) && !tsf_required_insert_failed {
            CapsuleState::Done
        } else {
            CapsuleState::Error
        };
        emit_session_capsule(
            inner,
            current_session_id,
            terminal_state,
            0.0,
            elapsed,
            fallback_message,
            Some(inserted_chars),
        );
        if still_current {
            schedule_capsule_idle(inner, 1400);
        }
    }

    schedule_volcengine_warm_standby(inner);

    Ok(())
}

fn elapsed_since(start: std::time::Instant) -> u64 {
    start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

fn matches_auto_send_enter_app(
    patterns: &[String],
    app_name: Option<&str>,
    bundle_id: Option<&str>,
) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let name_l = app_name.unwrap_or_default().trim().to_ascii_lowercase();
    let bundle_l = bundle_id.unwrap_or_default().trim().to_ascii_lowercase();
    patterns.iter().any(|raw| {
        let pat = raw.trim().to_ascii_lowercase();
        !pat.is_empty()
            && ((!name_l.is_empty() && name_l.contains(&pat))
                || (!bundle_l.is_empty() && bundle_l.contains(&pat)))
    })
}

fn persist_session_audio_vault_if_captured(
    inner: &Arc<Inner>,
    session_id: SessionId,
    history_session_id: &str,
) -> Option<u64> {
    let (wav_bytes, duration_ms) = take_session_audio_tap_wav(inner, session_id, 180)?;
    if let Err(err) =
        crate::persistence::save_session_audio_wav(history_session_id, &wav_bytes, duration_ms)
    {
        log::warn!("[audio-vault] failed to save session wav: {err}");
        return None;
    }
    Some(duration_ms)
}

#[cfg(target_os = "macos")]
fn build_session_live_partial_callback(
    inner: &Arc<Inner>,
    session_id: SessionId,
) -> Arc<dyn Fn(String) + Send + Sync> {
    let live_vocab_entries = inner.vocab.list().unwrap_or_default();
    let live_front_app = inner.state.lock().front_app.clone();
    let inner_weak = Arc::downgrade(inner);
    let last_partial = Arc::new(Mutex::new(String::new()));
    Arc::new(move |text: String| {
        let Some(inner_strong) = inner_weak.upgrade() else {
            return;
        };
        let clean = text.trim().to_string();
        if clean.is_empty() {
            return;
        }
        {
            let mut last = last_partial.lock();
            if *last == clean {
                return;
            }
            *last = clean.clone();
        }
        let (display_text, correction_count) =
            live_transcript_preview(&clean, &live_vocab_entries, live_front_app.as_deref());
        emit_live_transcript(
            &inner_strong,
            session_id,
            clean,
            display_text,
            correction_count,
        );
    })
}

#[cfg(target_os = "macos")]
async fn try_failover_starting_bridge_to_local_asr(
    inner: &Arc<Inner>,
    session_id: SessionId,
    bridge: &Arc<DeferredAsrBridge>,
) -> bool {
    let prefs = inner.prefs.get();
    if !prefs.local_asr_auto_failover {
        return false;
    }
    if crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model).is_none() {
        return false;
    }
    let partial_cb = build_session_live_partial_callback(inner, session_id);
    match super::providers::build_local_qwen3_with_partial(inner, Some(partial_cb)).await {
        Ok(local) => {
            store_asr_for_session(inner, session_id, ActiveAsr::Local(Arc::clone(&local)));
            let target: Arc<dyn crate::asr::AudioConsumer> = local;
            let flushed = bridge.attach(target);
            log::info!(
                "[local-failover] cloud ASR connection failed -> seamlessly switched to local offline ASR (flushed {flushed} buffered PCM bytes)"
            );
            finish_starting_session(inner, session_id).await;
            emit_capsule(
                inner,
                CapsuleState::Recording,
                0.0,
                0,
                Some("⚡ 云端受阻 · 已无感切换本机离线识别".to_string()),
                None,
            );
            true
        }
        Err(err) => {
            log::warn!("[local-failover] local ASR startup failover unavailable: {err:#}");
            false
        }
    }
}

#[cfg(target_os = "macos")]
async fn try_failover_saved_wav_to_local_asr(
    inner: &Arc<Inner>,
    history_session_id: &str,
) -> Option<crate::asr::RawTranscript> {
    let prefs = inner.prefs.get();
    if !prefs.local_asr_auto_failover {
        return None;
    }
    let model_id = crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model)?;
    let wav_bytes = crate::persistence::read_session_audio_wav(history_session_id)
        .ok()
        .flatten()?;
    let (pcm_bytes, _samples, duration_ms) = stype_audio::decode_wav_pcm16le(&wav_bytes).ok()?;
    if pcm_bytes.is_empty() {
        return None;
    }
    let app = inner.app.lock().clone()?;
    let dir = crate::asr::local::models::model_dir(model_id).ok()?;
    let prompt = super::providers::build_acllm_prompt_for_session(inner);
    let force_lang =
        super::providers::qwen_force_language_for_working_languages(&prefs.working_languages);
    let sv_lang = if prefs.working_languages.len() == 1 {
        prefs.working_languages.first().cloned()
    } else {
        None
    };
    let cache = Arc::clone(&inner.local_asr_cache);
    let engine = tauri::async_runtime::spawn_blocking(move || {
        cache.get_or_load_model(model_id, &dir, sv_lang.as_deref())
    })
    .await
    .ok()?
    .ok()?;

    emit_capsule(
        inner,
        CapsuleState::Transcribing,
        0.0,
        duration_ms,
        Some("⚡ 云端超时 · 正在由本机离线引擎抢救音频…".to_string()),
        None,
    );

    let text = crate::asr::local::decode_pcm_with_loaded_engine(
        &app,
        model_id,
        engine,
        pcm_bytes,
        prompt,
        force_lang,
        prefs.local_asr_fast_vad_segment,
        None,
    )
    .await
    .ok()?;
    inner.local_asr_cache.touch();
    super::providers::schedule_local_asr_release(inner);

    if text.trim().is_empty() {
        return None;
    }
    log::info!(
        "[local-failover] rescued failed cloud session via local model {} ({} chars)",
        model_id.as_str(),
        text.chars().count()
    );
    Some(crate::asr::RawTranscript {
        text,
        duration_ms,
        asr_first_partial_ms: None,
    })
}

#[cfg(not(target_os = "macos"))]
async fn try_failover_saved_wav_to_local_asr(
    _inner: &Arc<Inner>,
    _history_session_id: &str,
) -> Option<crate::asr::RawTranscript> {
    None
}

fn persist_recoverable_failed_asr_session(
    inner: &Arc<Inner>,
    history_session_id: &str,
    captured_front_app: Option<&str>,
    saved_wav_duration_ms: Option<u64>,
    err_code: &str,
    latency: &DictationLatency,
) {
    let Some(duration_ms) = saved_wav_duration_ms else {
        return;
    };
    let (front_app_name, front_app_bundle_id) = split_front_app_label(captured_front_app);
    let prefs = inner.prefs.get();
    let style_pack_snapshot = active_style_pack_snapshot(inner);
    let session = DictationSession {
        id: history_session_id.to_string(),
        created_at: Utc::now().to_rfc3339(),
        raw_transcript: String::new(),
        final_text: String::new(),
        mode: prefs.default_mode,
        app_bundle_id: front_app_bundle_id.clone(),
        app_name: front_app_name.clone(),
        window_title: None,
        app_profile_id: None,
        app_profile_label: None,
        insert_status: InsertStatus::Failed,
        error_code: Some(err_code.to_string()),
        duration_ms: Some(duration_ms),
        dictionary_entry_count: Some(0),
        latency: Some(latency.clone()),
        style_pack: style_pack_snapshot,
        style_pack_format_validation: None,
        context_usage: ContextUsageSnapshot::default(),
        context_evidence: ContextEvidenceSnapshot::default(),
        scene_recognition_route: None,
        personal_term_correction_count: 0,
        personal_term_corrections: Vec::new(),
    };
    let rescue_focus_target = inner.state.lock().focus_target;
    let rescue_app_name = front_app_name.clone();
    let rescue_app_bundle = front_app_bundle_id.clone();
    if let Err(err) = inner
        .history
        .append_with_retention(session, prefs.history_retention_days)
    {
        log::warn!("[audio-vault] failed to persist recoverable failed session: {err}");
    }
    let rescue_title = match err_code {
        "asrTimeout" => "云端识别超时 · 原声已保护",
        _ => "云端连接受阻 · 原声已保护",
    };
    super::capsule_morph::present_offline_rescue(
        inner,
        history_session_id.to_string(),
        rescue_focus_target,
        rescue_app_name,
        rescue_app_bundle,
        duration_ms,
        rescue_title,
    );
}

#[allow(clippy::too_many_arguments)]
fn build_v2_session_trace_dag(
    history_session_id: &str,
    warm_stream_hit: bool,
    pre_roll_ms: u32,
    audio_archived: bool,
    latency: &DictationLatency,
    style_pack: &StylePackSessionSnapshot,
    scene_route: Option<&SceneRecognitionRouteSnapshot>,
    term_corrections: &[PersonalTermCorrection],
    insert_status: InsertStatus,
) -> stype_domain::SessionTraceDag {
    use stype_domain::{
        DictationTrackMode, PipelineStageKind, PipelineStageSpan, SessionTraceDag,
        StageOutcomeStatus, TruthLockSummaryStatus,
    };

    let lexicon_hits: Vec<String> = term_corrections
        .iter()
        .map(|c| format!("{} -> {}", c.from, c.to))
        .collect();
    let scene_match_reason = scene_route.map(|r| {
        format!(
            "{} ({}% · {})",
            r.selected_style_pack_name,
            r.confidence,
            if r.applied { "auto-applied" } else { "suggested" }
        )
    });
    let skill_badge = if style_pack.expert_profile_kind.is_some()
        || scene_route.map(|r| r.applied).unwrap_or(false)
    {
        Some(style_pack.name.clone())
    } else {
        None
    };

    let stages = vec![
        PipelineStageSpan {
            stage: PipelineStageKind::AudioAndVault,
            status: StageOutcomeStatus::Applied,
            duration_ms: latency.asr_final_ms.unwrap_or(0),
            summary: format!(
                "warm_hit={warm_stream_hit}, pre_roll={pre_roll_ms}ms, audio_vault={audio_archived}"
            ),
            details: Vec::new(),
        },
        PipelineStageSpan {
            stage: PipelineStageKind::PhoneticAndWorkspaceLexicon,
            status: if lexicon_hits.is_empty() {
                StageOutcomeStatus::Bypassed
            } else {
                StageOutcomeStatus::Applied
            },
            duration_ms: latency.correction_ms.unwrap_or(0),
            summary: format!("命中 {} 处个人词条修订", lexicon_hits.len()),
            details: lexicon_hits.clone(),
        },
        PipelineStageSpan {
            stage: PipelineStageKind::DualTrackTransform,
            status: if latency.fast_bypass_reason.is_some() {
                StageOutcomeStatus::Bypassed
            } else {
                StageOutcomeStatus::Applied
            },
            duration_ms: latency.llm_done_ms.unwrap_or(0),
            summary: format!("风格包: {}", style_pack.name),
            details: latency.fast_bypass_reason.iter().cloned().collect(),
        },
        PipelineStageSpan {
            stage: PipelineStageKind::TargetInsertion,
            status: match insert_status {
                InsertStatus::Inserted | InsertStatus::PasteSent => StageOutcomeStatus::Applied,
                InsertStatus::CopiedFallback => StageOutcomeStatus::Fallback,
                InsertStatus::Failed => StageOutcomeStatus::Blocked,
            },
            duration_ms: latency.insert_done_ms.unwrap_or(0),
            summary: format!("上屏状态: {:?}", insert_status),
            details: Vec::new(),
        },
    ];

    SessionTraceDag {
        session_id: history_session_id.to_string(),
        track_mode: DictationTrackMode::Express,
        warm_stream_hit,
        pre_roll_ms,
        audio_archived,
        air_gap_enforced: false,
        air_gap_matched_app: None,
        meta_commands_applied: Vec::new(),
        lexicon_hits,
        workspace_symbols_injected: 0,
        scene_match_reason,
        skill_badge,
        truth_lock_status: TruthLockSummaryStatus::Skipped,
        stages,
    }
}

pub(super) async fn retranscribe_pcm_bytes_prefer_offline(
    inner: &Arc<Inner>,
    pcm_bytes: &[u8],
) -> Result<RawTranscript, String> {
    #[cfg(target_os = "macos")]
    {
        let prefs = inner.prefs.get();
        if let Some(model_id) =
            crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model)
        {
            let app = inner
                .app
                .lock()
                .clone()
                .ok_or_else(|| "应用句柄尚未就绪".to_string())?;
            let dir = crate::asr::local::models::model_dir(model_id).map_err(|e| e.to_string())?;
            let prompt = super::providers::build_acllm_prompt_for_session(inner);
            let force_lang = super::providers::qwen_force_language_for_working_languages(
                &prefs.working_languages,
            );
            let sv_lang = if prefs.working_languages.len() == 1 {
                prefs.working_languages.first().cloned()
            } else {
                None
            };
            let cache = Arc::clone(&inner.local_asr_cache);
            let engine = tauri::async_runtime::spawn_blocking(move || {
                cache.get_or_load_model(model_id, &dir, sv_lang.as_deref())
            })
            .await
            .map_err(|e| format!("加载离线模型线程异常: {e}"))?
            .map_err(|e| format!("加载本机离线语音模型失败: {e}"))?;

            let duration_ms = (pcm_bytes.len() as u64 / 32).max(1);
            let text = crate::asr::local::decode_pcm_with_loaded_engine(
                &app,
                model_id,
                engine,
                pcm_bytes.to_vec(),
                prompt,
                force_lang,
                prefs.local_asr_fast_vad_segment,
                None,
            )
            .await
            .map_err(|e| format!("本机离线识别失败: {e}"))?;
            inner.local_asr_cache.touch();
            schedule_local_asr_release(inner);
            return Ok(RawTranscript {
                text,
                duration_ms,
                asr_first_partial_ms: None,
            });
        }
        return Err("尚未下载端侧离线语音模型，请前往「离线语音引擎」一键下载 228MB 极速版".into());
    }
    #[cfg(target_os = "windows")]
    {
        let prefs = inner.prefs.get();
        let lang = prefs.foundry_local_asr_language_hint.trim().to_string();
        let local = Arc::new(FoundryLocalWhisperAsr::new(
            Arc::clone(&inner.foundry_local_runtime),
            prefs.foundry_local_asr_model.clone(),
            prefs.foundry_local_runtime_source.clone(),
            if lang.is_empty() { None } else { Some(lang) },
        ));
        crate::recorder::AudioConsumer::consume_pcm_chunk(local.as_ref(), pcm_bytes);
        return local
            .transcribe(foundry_audio_transcribe_timeout_duration())
            .await
            .map_err(|e| format!("本地离线识别失败: {e}"));
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = (inner, pcm_bytes);
        Err("当前平台暂未内置离线重识别引擎".into())
    }
}

pub(super) async fn retranscribe_pcm_bytes(
    inner: &Arc<Inner>,
    pcm_bytes: &[u8],
) -> Result<RawTranscript, String> {
    let active_asr = inner.prefs.get().active_asr_provider;

    #[cfg(target_os = "macos")]
    if crate::asr::local::is_local_qwen3(&active_asr) {
        let local = build_local_qwen3(inner)
            .await
            .map_err(|e| format!("本地模型初始化失败: {e}"))?;
        crate::recorder::AudioConsumer::consume_pcm_chunk(local.as_ref(), pcm_bytes);
        let audio_secs = (local.buffer_duration_ms() as f64) / 1000.0;
        let timeout_duration = local_qwen_transcribe_timeout(audio_secs);
        let res = tokio::time::timeout(timeout_duration, local.transcribe())
            .await
            .map_err(|_| "本地重新识别超时".to_string())?
            .map_err(|e| format!("本地重新识别失败: {e}"))?;
        inner.local_asr_cache.touch();
        schedule_local_asr_release(inner);
        return Ok(res);
    }

    #[cfg(target_os = "windows")]
    if crate::asr::local::foundry::is_foundry_local_provider(&active_asr) {
        let prefs = inner.prefs.get();
        let lang = prefs.foundry_local_asr_language_hint.trim().to_string();
        let local = Arc::new(FoundryLocalWhisperAsr::new(
            Arc::clone(&inner.foundry_local_runtime),
            prefs.foundry_local_asr_model.clone(),
            prefs.foundry_local_runtime_source.clone(),
            if lang.is_empty() { None } else { Some(lang) },
        ));
        crate::recorder::AudioConsumer::consume_pcm_chunk(local.as_ref(), pcm_bytes);
        return local
            .transcribe(foundry_audio_transcribe_timeout_duration())
            .await
            .map_err(|e| format!("本地重新识别失败: {e}"));
    }

    if is_whisper_compatible_provider(&active_asr) {
        let (api_key, base_url, model) = read_whisper_credentials();
        let whisper_prompt =
            crate::asr::whisper::build_prompt_from_phrases(&asr_guidance_phrases(inner));
        let whisper = WhisperBatchASR::new(api_key, base_url, model, whisper_prompt);
        crate::recorder::AudioConsumer::consume_pcm_chunk(&whisper, pcm_bytes);
        return tokio::time::timeout(
            std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS),
            whisper.transcribe(),
        )
        .await
        .map_err(|_| "Whisper 重新识别超时".to_string())?
        .map_err(|e| format!("Whisper 重新识别失败: {e}"));
    }

    if is_bailian_provider(&active_asr) {
        let asr = Arc::new(BailianRealtimeASR::new(read_bailian_credentials()));
        asr.open_session()
            .await
            .map_err(|e| format!("百炼 ASR 连接失败: {e}"))?;
        for chunk in pcm_bytes.chunks(3_200) {
            crate::asr::AudioConsumer::consume_pcm_chunk(asr.as_ref(), chunk);
        }
        let _ = asr.send_last_frame().await;
        return tokio::time::timeout(
            std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS),
            asr.await_final_result(),
        )
        .await
        .map_err(|_| "百炼重新识别超时".to_string())?
        .map_err(|e| format!("百炼重新识别失败: {e}"));
    }

    let hotwords = enabled_dictation_hotwords(inner);
    let creds = read_volc_credentials();
    let asr = Arc::new(VolcengineStreamingASR::new(creds, hotwords));
    asr.open_session()
        .await
        .map_err(|e| format!("火山 ASR 连接失败: {e}"))?;
    for chunk in pcm_bytes.chunks(3_200) {
        crate::asr::AudioConsumer::consume_pcm_chunk(asr.as_ref(), chunk);
    }
    let _ = asr.send_last_frame().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS),
        asr.await_final_result(),
    )
    .await
    .map_err(|_| "火山重新识别超时".to_string())?
    .map_err(|e| format!("火山重新识别失败: {e}"))
}

pub(super) fn split_front_app_label(front_app: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(label) = front_app.map(str::trim).filter(|label| !label.is_empty()) else {
        return (None, None);
    };
    if let Some((name, bundle_with_suffix)) = label.rsplit_once(" (") {
        if let Some(bundle_id) = bundle_with_suffix.strip_suffix(')') {
            let app_name = name.trim();
            let bundle_id = bundle_id.trim();
            return (
                (!app_name.is_empty()).then(|| app_name.to_string()),
                (!bundle_id.is_empty()).then(|| bundle_id.to_string()),
            );
        }
    }
    (Some(label.to_string()), None)
}

pub(super) fn dictation_error_code(
    status: InsertStatus,
    polish_failed: bool,
    focus_ready_for_paste: bool,
    allow_non_tsf_insertion_fallback: bool,
) -> Option<&'static str> {
    if !focus_ready_for_paste && status == InsertStatus::Failed {
        Some("focusRestoreFailed")
    } else if cfg!(target_os = "windows")
        && focus_ready_for_paste
        && !allow_non_tsf_insertion_fallback
        && status == InsertStatus::Failed
    {
        Some("windowsImeTsfRequired")
    } else if polish_failed {
        Some("polishFailed")
    } else {
        None
    }
}

pub(super) fn cancel_session(inner: &Arc<Inner>) {
    inner
        .translation_hotkey_session_active
        .store(false, Ordering::SeqCst);
    let Some(decision) = ({
        let mut state = inner.state.lock();
        let phase = state.phase;
        // D1 铁律：普通听写停录后进入 Processing（转圈等云端）时按 Esc，用户意图是“别转圈了”，
        // 立即中断云端等待并原位保留已说出的原话上屏，绝不擦除或丢弃用户语音！
        if phase == SessionPhase::Processing && !inner.command_modifier_seen.load(Ordering::SeqCst) {
            let sid = state.session_id;
            *inner.skip_cloud_wait_keep_raw_session.lock() = Some(sid);
            state.cancel_token.store(true, Ordering::SeqCst);
            drop(state);
            inner.skip_cloud_wait_notify.notify_waiters();
            log::info!("[coord] Esc during Processing — skipping cloud wait and preserving transcript (session={sid})");
            return;
        }
        let decision = begin_cancel_session_state(&mut state);
        if phase == SessionPhase::Inserting {
            log::info!("[coord] cancel ignored — already in Inserting phase, can't undo paste");
        }
        decision
    }) else {
        // 当处于 Idle 且 AI 生成浮窗 / 选区对比预览处于悬停展示态时，按 Esc 立即关闭浮窗
        if super::capsule_morph::dismiss_active_morph_if_holding(inner) {
            log::info!("[coord] Esc dismissed active capsule morph sheet");
        }
        return;
    };

    inner
        .active_live_clipboard_attached
        .store(false, Ordering::SeqCst);
    inner
        .active_live_clipboard_image_attached
        .store(false, Ordering::SeqCst);
    inner
        .live_clipboard
        .lock()
        .clear_if_session(decision.session_id);
    stop_recorder_for_session(inner, decision.session_id);
    cancel_asr_for_session(inner, decision.session_id);
    {
        let inner_for_rb = Arc::clone(inner);
        let cancel_sid = decision.session_id;
        tauri::async_runtime::spawn(async move {
            super::live_cursor::rollback_live_cursor_for_session(&inner_for_rb, cancel_sid).await;
        });
    }
    restore_prepared_windows_ime_session(inner, decision.session_id);
    // Processing 阶段保持 phase=Processing 让 end_session 自己走完检查 + 收尾；
    // 其他阶段直接转 Idle。
    if decision.phase != SessionPhase::Processing {
        let mut state = inner.state.lock();
        finish_cancel_session_state(&mut state, decision);
    }
    emit_capsule(inner, CapsuleState::Idle, 0.0, 0, None, None);
    schedule_volcengine_warm_standby(inner);
    log::info!("[coord] session cancelled (was {:?})", decision.phase);
}

fn append_typed_prefix(target: &mut String, delta: &str, typed_chars: usize) -> usize {
    let mut end = 0;
    let mut appended = 0;
    for (idx, ch) in delta.char_indices().take(typed_chars) {
        end = idx + ch.len_utf8();
        appended += 1;
    }
    target.push_str(&delta[..end]);
    appended
}

#[cfg(test)]
mod tests {
    use super::{
        append_style_memory_to_style_prompt, append_typed_prefix,
        apply_personal_term_corrections_to_text, decide_streaming_insert, finalize_polished_text,
        live_transcript_preview, should_check_snippets_after_dictation, should_use_context_notes,
        should_use_polish_history, should_use_streaming_insert, should_use_style_memory,
    };
    use crate::types::{
        append_project_context_capsule_to_style_prompt, builtin_style_pack_for_mode,
        builtin_style_packs, ChineseScriptPreference, CorrectionRule, DictionaryEntry, PolishMode,
        ProjectContextCapsule, StyleMemoryProfile, StyleMemoryScopedSummary, StylePack,
        TermPriority,
    };

    fn correction_rule(pattern: &str, replacement: &str) -> CorrectionRule {
        CorrectionRule {
            id: "test".into(),
            pattern: pattern.into(),
            replacement: replacement.into(),
            enabled: true,
            created_at: String::new(),
        }
    }

    fn dictionary_entry(phrase: &str, wrong_transcripts: Vec<&str>) -> DictionaryEntry {
        DictionaryEntry {
            id: phrase.into(),
            phrase: phrase.into(),
            note: None,
            enabled: true,
            hits: 0,
            created_at: String::new(),
            pronunciation_aliases: Vec::new(),
            wrong_transcripts: wrong_transcripts
                .into_iter()
                .map(std::string::ToString::to_string)
                .collect(),
            app_matchers: Vec::new(),
            priority: TermPriority::Normal,
        }
    }

    #[test]
    fn final_text_personal_terms_correct_llm_output() {
        let entries = vec![dictionary_entry("Claude", vec!["Cloud"])];

        let (text, corrections) =
            apply_personal_term_corrections_to_text("Open Cloud", &entries, None, None);

        assert_eq!(text, "Open Claude");
        assert_eq!(corrections.len(), 1);
        assert_eq!(corrections[0].from, "Cloud");
        assert_eq!(corrections[0].to, "Claude");
    }

    #[test]
    fn live_transcript_preview_applies_repeated_personal_terms_case_insensitively() {
        let entries = vec![dictionary_entry("Claude", vec!["Cloud"])];

        let (text, correction_count) = live_transcript_preview(
            "我说的是 cloud code, the cloud code",
            &entries,
            Some("ChatGPT (com.openai.codex)"),
        );

        assert_eq!(text, "我说的是 Claude code, the Claude code");
        assert_eq!(correction_count, 2);
    }

    #[test]
    fn streamed_output_skips_postprocessing_mutations() {
        let rules = vec![correction_rule("Open AI", "OpenAI")];

        let result = finalize_polished_text(
            "Open AI".into(),
            false,
            false,
            PolishMode::Raw,
            &None,
            ChineseScriptPreference::Auto,
            &rules,
            true,
        );

        assert_eq!(result, "Open AI");
    }

    #[test]
    fn streaming_insert_is_allowed_when_no_exact_local_correction_is_needed() {
        let result =
            should_use_streaming_insert(true, false, PolishMode::Structured, false, false, &[]);

        assert!(result);
    }

    #[test]
    fn streaming_insert_remains_enabled_with_lookahead_when_personal_terms_can_apply() {
        let result =
            should_use_streaming_insert(true, false, PolishMode::Structured, false, true, &[]);

        assert!(result);
    }

    #[test]
    fn streaming_insert_allows_literal_rules_and_buffers_only_parameterized_num_rules() {
        let literal_rules = vec![correction_rule("Open AI", "OpenAI")];
        assert!(should_use_streaming_insert(
            true,
            false,
            PolishMode::Structured,
            false,
            false,
            &literal_rules
        ));

        let param_rules = vec![correction_rule("第{num}章", "Chapter {num}")];
        assert!(!should_use_streaming_insert(
            true,
            false,
            PolishMode::Structured,
            false,
            false,
            &param_rules
        ));
    }

    #[test]
    fn streaming_guard_allows_scene_route_and_blocks_expert_pack() {
        let scene = decide_streaming_insert(
            true,
            false,
            PolishMode::Structured,
            false,
            false,
            &[],
            true,
            false,
        );
        assert!(scene.eligible);
        assert_eq!(scene.reason, "scene-route-applied");

        let expert = decide_streaming_insert(
            true,
            false,
            PolishMode::Structured,
            false,
            false,
            &[],
            false,
            true,
        );
        assert!(!expert.eligible);
        assert_eq!(expert.reason, "expert-pack");
    }

    #[test]
    fn raw_llm_output_still_applies_script_preference() {
        let result = finalize_polished_text(
            "繁體".into(),
            false,
            true,
            PolishMode::Raw,
            &None,
            ChineseScriptPreference::Simplified,
            &[],
            false,
        );

        assert_eq!(result, "繁体");
    }

    #[test]
    fn non_streamed_output_still_applies_correction_rules() {
        let rules = vec![correction_rule("Open AI", "OpenAI")];

        let result = finalize_polished_text(
            "Open AI".into(),
            false,
            false,
            PolishMode::Raw,
            &None,
            ChineseScriptPreference::Auto,
            &rules,
            false,
        );

        assert_eq!(result, "OpenAI");
    }

    #[test]
    fn append_typed_prefix_keeps_unicode_char_boundaries() {
        let mut typed = String::from("前");

        let appended = append_typed_prefix(&mut typed, "a你🙂b", 3);

        assert_eq!(appended, 3);
        assert_eq!(typed, "前a你🙂");
    }

    #[test]
    fn append_typed_prefix_caps_at_delta_length() {
        let mut typed = String::new();

        let appended = append_typed_prefix(&mut typed, "好", 10);

        assert_eq!(appended, 1);
        assert_eq!(typed, "好");
    }

    #[test]
    fn expert_style_pack_does_not_inherit_polish_history() {
        let pack = builtin_style_packs()
            .into_iter()
            .find(|pack| pack.id == "builtin.expert.coding_agent")
            .expect("coding expert pack");

        assert!(!should_use_polish_history(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
        assert!(should_use_context_notes(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
    }

    #[test]
    fn custom_agent_brief_pack_does_not_inherit_polish_history() {
        let pack = StylePack {
            id: "custom.agent_brief".into(),
            name: "Agent Brief".into(),
            base_mode: PolishMode::Structured,
            tags: vec!["Agent Brief".into()],
            ..Default::default()
        };

        assert!(!should_use_polish_history(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
        assert!(should_use_context_notes(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
    }

    #[test]
    fn normal_structured_pack_can_use_polish_history() {
        let pack = builtin_style_pack_for_mode(PolishMode::Structured);

        assert!(should_use_polish_history(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
        assert!(!should_use_context_notes(
            false,
            PolishMode::Structured,
            false,
            5,
            &pack,
        ));
    }

    #[test]
    fn raw_default_pack_does_not_use_polish_history() {
        let pack = builtin_style_pack_for_mode(PolishMode::Raw);

        assert!(!should_use_polish_history(
            false,
            PolishMode::Raw,
            false,
            5,
            &pack,
        ));
    }

    #[test]
    fn style_memory_skips_raw_and_translation_paths() {
        assert!(!should_use_style_memory(true, PolishMode::Structured));
        assert!(!should_use_style_memory(false, PolishMode::Raw));
        assert!(should_use_style_memory(false, PolishMode::Structured));
    }

    #[test]
    fn snippets_after_dictation_require_user_switch_and_skip_translation() {
        assert!(!should_check_snippets_after_dictation(
            false,
            false,
            PolishMode::Structured,
        ));
        assert!(!should_check_snippets_after_dictation(
            true,
            true,
            PolishMode::Structured,
        ));
        assert!(should_check_snippets_after_dictation(
            true,
            false,
            PolishMode::Raw,
        ));
        assert!(should_check_snippets_after_dictation(
            true,
            false,
            PolishMode::Structured,
        ));
    }

    #[test]
    fn expert_context_notes_are_background_not_format_examples() {
        let capsule = ProjectContextCapsule::from_recent_notes(
            &[
                "我刚才测试正式表达，看起来只是普通句子整理。".into(),
                "我希望编程语料能变成规范任务说明。".into(),
            ],
            0,
        );
        let prompt = append_project_context_capsule_to_style_prompt(
            "# 任务（编程 Agent Brief）\n固定使用以下标题。",
            &capsule,
        );

        assert!(prompt.contains("ProjectContextCapsule"));
        assert!(prompt.contains("不是输出格式示例"));
        assert!(prompt.contains("输出合同、标题结构和格式要求拥有最高优先级"));
        assert!(prompt.contains("我希望编程语料能变成规范任务说明"));
    }

    #[test]
    fn style_memory_prompt_is_confirmed_preference_not_fact_source() {
        let pack = StylePack {
            id: "builtin.expert.coding_agent".into(),
            name: "编程 Agent Brief".into(),
            tags: vec!["Agent Brief".into()],
            ..Default::default()
        };
        let profile = StyleMemoryProfile {
            enabled: true,
            global_summary: "偏好把口述整理成可执行 brief，保留目标、边界和验收。".into(),
            app_summaries: vec![StyleMemoryScopedSummary {
                id: "Cursor".into(),
                label: "Cursor".into(),
                summary: "在 Cursor 中优先输出工程推进口吻。".into(),
            }],
            style_pack_summaries: vec![StyleMemoryScopedSummary {
                id: "builtin.expert.coding_agent".into(),
                label: "编程 Agent Brief".into(),
                summary: "需要补齐测试方式和 Done When。".into(),
            }],
            blocked_expressions: vec!["以下是".into()],
            ..StyleMemoryProfile::default()
        };

        let prompt = append_style_memory_to_style_prompt(
            "# 任务（编程 Agent Brief）\n固定使用以下标题。",
            &profile,
            Some("Cursor (com.todesktop.codex)"),
            &pack,
        );

        assert!(prompt.contains("用户确认保存，当前生效 4 条"));
        assert!(prompt.contains("不是事实来源"));
        assert!(prompt.contains("不得覆盖本次用户输入、专家包输出合同"));
        assert!(prompt.contains("偏好把口述整理成可执行 brief"));
        assert!(prompt.contains("在 Cursor 中优先输出工程推进口吻"));
        assert!(prompt.contains("需要补齐测试方式和 Done When"));
        assert!(prompt.contains("尽量避免这些表达：以下是"));
    }

    #[test]
    fn buffered_stream_preview_collapses_whitespace_and_skips_blank() {
        assert_eq!(super::format_buffered_stream_preview("   \n\t  "), None);
        let preview = super::format_buffered_stream_preview("## 结论\n\n先把  ActiveAsr  统一落地")
            .expect("non-empty preview");
        assert_eq!(preview, "生成中：## 结论 先把 ActiveAsr 统一落地");
    }

    #[test]
    fn short_utterance_bypass_accepts_clean_short_phrases_and_rejects_fillers_or_expert_packs() {
        let light_pack = StylePack {
            id: "builtin.light".into(),
            name: "顺畅润色".into(),
            base_mode: PolishMode::Light,
            prompt: crate::types::StyleSystemPrompts::default().light,
            ..Default::default()
        };
        assert!(super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "收到，谢谢",
        ));
        assert!(!super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "嗯好的",
        ));
        assert!(!super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "明天下午三点半我们开个评审会",
        ));
        assert!(!super::should_fast_bypass_short_utterance(
            true,
            6,
            true,
            PolishMode::Light,
            false,
            &light_pack,
            "好的",
        ));
        assert!(!super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            true,
            &light_pack,
            "好的",
        ));
        assert!(super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "好的",
        ));
        // Short homophone-prone phrases MUST NOT bypass contextual rectification!
        assert!(!super::should_fast_bypass_short_utterance(
            true,
            6,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "初字速度",
        ));
    }

    #[test]
    fn fast_light_rectifier_handles_conversational_homophones_while_raw_mode_stays_zero_llm() {
        let light_pack = StylePack {
            id: "builtin.light".into(),
            name: "顺畅润色".into(),
            base_mode: PolishMode::Light,
            prompt: crate::types::StyleSystemPrompts::default().light,
            ..Default::default()
        };
        // Conversational sentences in Light mode MUST NOT skip LLM; they route to fast_light_rectifier!
        assert!(!super::should_fast_bypass_clean_conversational(
            true,
            56,
            false,
            PolishMode::Light,
            false,
            &light_pack,
            "初字速度好像真的比之前要快了。",
        ));
        assert!(super::should_use_fast_light_rectifier(
            false,
            false,
            PolishMode::Light,
            false,
            false,
            &light_pack,
            "初字速度好像真的比之前要快了。",
        ));
        assert!(super::should_use_fast_light_rectifier(
            false,
            false,
            PolishMode::Light,
            false,
            false,
            &light_pack,
            "但是整体的视觉得准确率好低啊。",
        ));
        // Raw mode keeps 0ms zero-LLM bypass
        assert!(super::should_fast_bypass_clean_conversational(
            true,
            56,
            false,
            PolishMode::Raw,
            false,
            &light_pack,
            "原样直出文本",
        ));
    }

    #[tokio::test]
    async fn live_stopwatch_warm_ws_and_direct_cursor_pipeline() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::Message;

        // Spin up a local SAUC v3 binary-frame streaming server to benchmark WarmVolcWsPool + 80ms streaming + LCP cursor diff
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind local ws");
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                let _ = stream.set_nodelay(true);
                let mut ws = tokio_tungstenite::accept_async(stream)
                    .await
                    .expect("ws handshake");
                let partials = [
                    "那个讲话。",
                    "那个讲话，实时。",
                    "那个讲话，实时输出。",
                    "那个讲话，实时输出，字体为什么。",
                    "那个讲话，实时输出，字体为什么会这么慢。",
                ];
                let mut audio_frames = 0usize;
                while let Some(Ok(Message::Binary(data))) = ws.next().await {
                    let Some(parsed) = crate::asr::frame::parse(&data) else {
                        continue;
                    };
                    if parsed.message_type == Some(crate::asr::frame::MessageType::AudioOnlyRequest)
                    {
                        if parsed.is_final() {
                            let final_json = serde_json::to_vec(&serde_json::json!({
                                "result": {
                                    "text": "那个讲话，实时输出，字体为什么会这么慢？",
                                    "utterances": [{ "text": "那个讲话，实时输出，字体为什么会这么慢？", "definite": true }]
                                }
                            }))
                            .unwrap();
                            let resp = crate::asr::frame::build(
                                crate::asr::frame::MessageType::FullServerResponse,
                                crate::asr::frame::Flags::NegativeSequence,
                                crate::asr::frame::Serialization::Json,
                                &final_json,
                                Some(-1),
                            );
                            let _ = ws.send(Message::Binary(resp)).await;
                            break;
                        } else {
                            let idx = audio_frames.min(partials.len() - 1);
                            audio_frames += 1;
                            let p_json = serde_json::to_vec(&serde_json::json!({
                                "result": {
                                    "text": partials[idx],
                                    "utterances": [{ "text": partials[idx], "definite": false }]
                                }
                            }))
                            .unwrap();
                            let resp = crate::asr::frame::build(
                                crate::asr::frame::MessageType::FullServerResponse,
                                crate::asr::frame::Flags::None,
                                crate::asr::frame::Serialization::Json,
                                &p_json,
                                None,
                            );
                            let _ = ws.send(Message::Binary(resp)).await;
                        }
                    }
                }
            }
        });

        let creds = crate::asr::volcengine::VolcengineCredentials {
            endpoint: format!("ws://{addr}"),
            api_key: "bench-token".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: "volc.seedasr.sauc.duration".into(),
        };

        // 1. Pre-warm WebSocket tunnel in background before user presses hotkey
        crate::asr::volcengine::prewarm_volcengine_ws_in_background(creds.clone());
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;

        // 2. Measure warm open_session handshake (must hit warm WS in ~0-2ms!)
        let asr = std::sync::Arc::new(crate::asr::volcengine::VolcengineStreamingASR::new(
            creds,
            Vec::new(),
        ));
        let session_t0 = std::time::Instant::now();
        let partial_events: std::sync::Arc<
            parking_lot::Mutex<Vec<(u64, usize, usize, usize)>>,
        > = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let on_screen_sim = std::sync::Arc::new(parking_lot::Mutex::new(String::new()));
        let partial_events_cb = std::sync::Arc::clone(&partial_events);
        let on_screen_cb = std::sync::Arc::clone(&on_screen_sim);

        asr.set_partial_callback(std::sync::Arc::new(move |text: String| {
            let at_ms = session_t0.elapsed().as_millis() as u64;
            let stabilized = super::super::live_cursor::stabilize_live_partial(&text);
            if !stabilized.is_empty() {
                let mut screen = on_screen_cb.lock();
                if let Some((del, add)) =
                    super::super::live_cursor::compute_lcp_edit(&screen, stabilized, 16)
                {
                    for _ in 0..del {
                        screen.pop();
                    }
                    screen.push_str(&add);
                    partial_events_cb.lock().push((
                        at_ms,
                        screen.chars().count(),
                        del,
                        add.chars().count(),
                    ));
                }
            }
        }));

        let open_t0 = std::time::Instant::now();
        asr.open_session().await.expect("warm open_session");
        let warm_open_ms = open_t0.elapsed().as_millis();

        // 3. Stream 5 frames of 100ms PCM (3200 bytes each, matching official SAUC V3 packet stride)
        use crate::asr::AudioConsumer;
        let pcm_frame = vec![0u8; 3_200];
        for _ in 0..5 {
            asr.consume_pcm_chunk(&pcm_frame);
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
        }

        // 4. Stop -> Finalize -> Route to Fast Light Rectifier + LCP Tail Punctuation Append!
        let stop_t0 = std::time::Instant::now();
        asr.send_last_frame().await.expect("send_last_frame");
        let final_transcript = asr.await_final_result().await.expect("final transcript");

        let light_pack = StylePack {
            id: "builtin.light".into(),
            name: "顺畅润色".into(),
            base_mode: PolishMode::Light,
            prompt: crate::types::StyleSystemPrompts::default().light,
            ..Default::default()
        };
        let uses_fast_rectifier = super::should_use_fast_light_rectifier(
            false,
            false,
            PolishMode::Light,
            false,
            false,
            &light_pack,
            &final_transcript.text,
        );
        let (final_del, final_add, final_screen) = {
            let mut screen = on_screen_sim.lock();
            let (del, add) = super::super::live_cursor::compute_lcp_edit(
                &screen,
                final_transcript.text.trim(),
                120,
            )
            .unwrap_or((0, String::new()));
            for _ in 0..del {
                screen.pop();
            }
            screen.push_str(&add);
            (del, add.chars().count(), screen.clone())
        };
        let post_stop_total_ms = stop_t0.elapsed().as_millis();

        let events = partial_events.lock().clone();
        println!(
            "[BENCHMARK] warm_open_session_ms={warm_open_ms} partial_updates={} first_partial_ms={:?} uses_fast_rectifier={uses_fast_rectifier} final_reconcile=(del={final_del},add={final_add}) post_stop_total_ms={post_stop_total_ms}",
            events.len(),
            events.first().map(|e| e.0),
        );
        assert!(warm_open_ms <= 5, "warm WS handshake must be <=5ms, got {warm_open_ms}ms");
        assert_eq!(events.len(), 5);
        // Zero backspaces across all 5 progressive partial updates AND final punctuation!
        assert!(events.iter().all(|e| e.2 == 0), "progressive partials must incur 0 backspaces: {events:?}");
        assert!(uses_fast_rectifier);
        assert_eq!(final_del, 0);
        assert_eq!(final_add, 1); // Only appends '？' at the end!
        assert_eq!(final_screen, "那个讲话，实时输出，字体为什么会这么慢？");
    }

    #[test]
    fn watchdog_budgets_protect_light_dictation_and_exempt_long_form_tracks() {
        assert_eq!(
            super::dictation_polish_watchdog_budgets(false, false, false, PolishMode::Light),
            Some((1_400, 2_200))
        );
        // AI Command, Translation, Expert Pack, and Structured mode keep full 30s generation headroom
        assert_eq!(
            super::dictation_polish_watchdog_budgets(true, false, false, PolishMode::Light),
            None
        );
        assert_eq!(
            super::dictation_polish_watchdog_budgets(false, true, false, PolishMode::Light),
            None
        );
        assert_eq!(
            super::dictation_polish_watchdog_budgets(false, false, true, PolishMode::Light),
            None
        );
        assert_eq!(
            super::dictation_polish_watchdog_budgets(false, false, false, PolishMode::Structured),
            None
        );
    }

    #[test]
    fn unspoken_accidental_tap_is_dismissed_quietly_while_real_speech_keeps_diagnostics() {
        // Pure room silence / accidental 1-key click (< 6 voiced frames) -> quiet dismiss!
        assert!(super::should_silently_dismiss_unspoken_tap(0, false));
        assert!(super::should_silently_dismiss_unspoken_tap(3, false));
        assert!(super::should_silently_dismiss_unspoken_tap(5, false));
        // Real vocal energy (>= 6 voiced frames) or explicit AI command mode -> show diagnostic if ASR empty
        assert!(!super::should_silently_dismiss_unspoken_tap(6, false));
        assert!(!super::should_silently_dismiss_unspoken_tap(42, false));
        assert!(!super::should_silently_dismiss_unspoken_tap(0, true));
    }

    #[tokio::test]
    async fn hanging_20s_local_proxy_is_cut_off_by_1400ms_ttft_watchdog_preserving_raw_speech() {
        use tokio::net::TcpListener;

        // Replica of 2026-12-04T14:08:07 production freeze: local proxy accepts TCP and stalls 20s!
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((_socket, _)) = listener.accept().await {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            }
        });

        let provider = crate::polish::OpenAICompatibleLLMProvider::new(
            crate::polish::OpenAICompatibleConfig::new(
                "ark",
                "StalledProxy",
                format!("http://{addr}/v1"),
                "test-key",
                "doubao-seed-2-0-mini-260428",
            ),
        );

        let first_tok = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let first_tok_cb = std::sync::Arc::clone(&first_tok);
        let first_tok_wd = std::sync::Arc::clone(&first_tok);
        let t0 = std::time::Instant::now();

        let langs = ["简体中文".to_string()];
        let stream_fut = provider.polish_streaming(
            "这十个字绝对不能卡二十秒",
            PolishMode::Light,
            &[],
            crate::polish::prompts::fast_light_rectify_system_prompt(),
            &langs,
            crate::types::ChineseScriptPreference::Simplified,
            crate::types::OutputLanguagePreference::Auto,
            None,
            &[],
            move |_| {
                first_tok_cb.store(1, std::sync::atomic::Ordering::SeqCst);
            },
            || false,
        );

        let outcome = tokio::select! {
            biased;
            reason = async move {
                tokio::time::sleep(std::time::Duration::from_millis(super::DICTATION_RECTIFY_TTFT_BUDGET_MS)).await;
                if first_tok_wd.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                    return "rectifyTtftWatchdog";
                }
                tokio::time::sleep(std::time::Duration::from_millis(
                    super::DICTATION_RECTIFY_TOTAL_BUDGET_MS - super::DICTATION_RECTIFY_TTFT_BUDGET_MS
                )).await;
                "rectifyTotalWatchdog"
            } => Err(reason),
            res = stream_fut => Ok(res),
        };

        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!(outcome.unwrap_err(), "rectifyTtftWatchdog");
        assert!(
            (1_380..=1_650).contains(&elapsed_ms),
            "20s proxy stall must abort at ~1400ms TTFT watchdog, got {elapsed_ms}ms"
        );
    }

    #[test]
    fn micro_ack_pareto_boundary_bypasses_closed_set_acks_and_rectifies_homophones() {
        let light_pack = StylePack {
            id: "builtin.light".into(),
            name: "顺畅润色".into(),
            base_mode: PolishMode::Light,
            prompt: crate::types::StyleSystemPrompts::default().light,
            ..Default::default()
        };
        for fast_ack in ["好的，谢谢", "辛苦了！", "稍等。", "好的没问题", "OK!"] {
            assert!(
                super::should_fast_bypass_short_utterance(
                    true,
                    6,
                    false,
                    PolishMode::Light,
                    false,
                    &light_pack,
                    fast_ack,
                ),
                "closed-set micro-ack `{fast_ack}` must bypass cloud LLM in 0ms"
            );
        }
        for homophone_prone in ["初字速度", "把哥说", "语音输入法", "帮我看一下"] {
            assert!(
                !super::should_fast_bypass_short_utterance(
                    true,
                    6,
                    false,
                    PolishMode::Light,
                    false,
                    &light_pack,
                    homophone_prone,
                ),
                "open-vocab phrase `{homophone_prone}` must route to fast contextual rectifier"
            );
        }
    }
}
