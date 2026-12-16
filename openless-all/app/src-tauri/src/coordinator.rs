//! Dictation coordinator.
//!
//! Mirrors the Swift `DictationCoordinator` state machine. Single owner of
//! session state. Receives hotkey edges, drives recorder + ASR + polish +
//! insertion, persists history, emits `capsule:state` events to the capsule
//! window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use ferrous_opencc::{config::BuiltinConfig, OpenCC};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{async_runtime, AppHandle, Emitter, Manager};
use uuid::Uuid;

#[cfg(target_os = "windows")]
use crate::asr::local::{foundry, FoundryLocalRuntime, FoundryLocalWhisperAsr};
use crate::asr::{
    BailianCredentials, BailianRealtimeASR, DictionaryHotword, RawTranscript,
    VolcengineCredentials, VolcengineStreamingASR, WhisperBatchASR,
};
use crate::assistant::tools::AssistantRuntime;
use crate::assistant_hotkey::{AssistantHotkeyEvent, AssistantHotkeyMonitor};
use crate::combo_hotkey::{ComboHotkeyError, ComboHotkeyEvent, ComboHotkeyMonitor};
use crate::coordinator_state::{
    begin_cancel_session_state, begin_recording_abort_before_restore, begin_session_state,
    finish_cancel_session_state, finish_starting_session_state, new_session_id,
    publish_abort_idle_after_restore, start_processing_if_listening, startup_race_status,
    BeginOutcome, SessionId, SessionPhase, SessionState, StartupRaceStatus,
};
use crate::hotkey::{HotkeyEvent, HotkeyMonitor};
use crate::insertion::TextInserter;
use crate::persistence::{
    sync_style_pack_preferences, CorrectionRuleStore, CredentialAccount, CredentialsVault,
    DictionaryStore, HistoryStore, PreferencesStore, SnippetStore, StyleMemoryStore,
    StylePackStore, ARK_DEFAULT_LLM_MODEL,
};

use crate::llm_gemini::{GeminiConfig, GeminiProvider};
use crate::polish::{
    app_profile_summary_for, ActiveLLMProvider, CodexOAuthConfig, CodexOAuthLLMProvider,
    OpenAICompatibleConfig, OpenAICompatibleLLMProvider, CODEX_DEFAULT_MODEL,
    CODEX_OAUTH_PROVIDER_ID,
};
use crate::qa_hotkey::{QaHotkeyEvent, QaHotkeyMonitor};
use crate::recorder::{Recorder, RecorderError};
use crate::selection::capture_selection;
#[cfg(target_os = "windows")]
use crate::types::PasteShortcut;
use crate::types::{
    CapsulePayload, CapsuleState, ChineseScriptPreference, ContextEvidenceSnapshot,
    ContextUsageSnapshot, DictationLatency, DictationResultCardPayload, DictationSession,
    HotkeyCapability, HotkeyMode, HotkeyStatus, HotkeyStatusState, InsertStatus,
    OutputLanguagePreference, PersonalTermCorrection, PolishMode, SceneRecognitionMode,
    SceneRecognitionRouteSnapshot, ShortcutBinding, Snippet, SnippetConfirmationPayload,
    StyleMemoryCandidate, StylePack, StylePackSessionSnapshot, BUILTIN_STYLE_PACK_RAW_ID,
};
#[cfg(target_os = "windows")]
use crate::windows_ime_ipc::ImeSubmitTarget;
#[cfg(target_os = "windows")]
use crate::windows_ime_session::{PreparedWindowsImeSession, WindowsImeSessionController};

mod assistant_panel;
mod capsule_morph;
mod dictation;
mod hotkey_actions;
mod hotkey_registry;
mod live_cursor;
mod mcp_voice;
mod providers;
mod qa;
mod qa_session;
mod resources;

use assistant_panel::{
    close_assistant_panel, handle_assistant_hotkey_event, handle_assistant_hotkey_pressed,
    insert_assistant_current_answer, open_assistant_panel, start_new_assistant_conversation,
    submit_assistant_text_question, AssistantPanelState, AssistantPhase,
};
use dictation::{
    active_style_pack_snapshot, apply_personal_term_corrections_to_text, begin_session,
    cancel_session, dictation_error_code, emit_result_card, emit_scene_recognition_notice,
    end_session, finalize_polished_text, handle_pressed_edge, handle_pressed_edge_routed,
    handle_released_edge, preview_text, record_remote_asr_usage, request_stop_during_starting,
    split_front_app_label,
};
#[cfg(any(debug_assertions, test))]
use dictation::{handle_pressed, handle_released};
use hotkey_actions::*;
#[cfg(test)]
pub(crate) use hotkey_actions::snippet_body_for_insert;
use hotkey_registry::*;
use providers::*;
use qa::{close_qa_panel, handle_qa_hotkey_pressed, QaPhase, QaRewritePreview, QaSessionState};
use qa_session::*;
#[cfg(test)]
use resources::discard_startup_resources_for_session;
use resources::{
    acquire_recording_mute, cancel_active_asr, release_recording_mute,
    selected_microphone_device_name, stop_microphone_preview_monitor, stop_qa_recorder,
    SessionResource, SharedRecordingMuteState, WarmMicPoolState,
};

enum ActiveAsr {
    Volcengine(Arc<VolcengineStreamingASR>),
    Whisper(Arc<WhisperBatchASR>),
    Bailian(Arc<BailianRealtimeASR>),
    #[cfg(target_os = "windows")]
    FoundryLocalWhisper(Arc<FoundryLocalWhisperAsr>),
    /// 本地 Qwen3-ASR；只在 macOS + 模型已下载时可达。
    #[cfg(target_os = "macos")]
    Local(Arc<crate::asr::local::LocalQwenAsr>),
}

fn asr_transcribe_uses_global_timeout(asr: &ActiveAsr) -> bool {
    match asr {
        #[cfg(target_os = "windows")]
        ActiveAsr::FoundryLocalWhisper(_) => false,
        _ => true,
    }
}

pub struct Coordinator {
    inner: Arc<Inner>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantPanelSnapshot {
    pub session_id: Option<String>,
    pub last_answer: String,
}

struct Inner {
    app: Mutex<Option<AppHandle>>,
    history: HistoryStore,
    prefs: PreferencesStore,
    style_packs: StylePackStore,
    vocab: DictionaryStore,
    correction_rules: CorrectionRuleStore,
    snippets: SnippetStore,
    pending_snippet_confirmation: Mutex<Option<PendingSnippetConfirmation>>,
    pending_snippet_confirm_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    pending_snippet_dismiss_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    style_memory: StyleMemoryStore,
    inserter: TextInserter,
    #[cfg(target_os = "windows")]
    windows_ime: WindowsImeSessionController,
    #[cfg(target_os = "windows")]
    prepared_windows_ime_session: Arc<Mutex<Vec<PreparedWindowsImeSessionSlot>>>,
    state: Mutex<SessionState>,
    asr: Mutex<Option<SessionResource<ActiveAsr>>>,
    /// 本地 Qwen3-ASR 引擎缓存。跨会话复用，避免每次重加载 1.2GB+ 模型。
    /// 释放时机由 prefs.local_asr_keep_loaded_secs 决定。
    local_asr_cache: Arc<crate::asr::local::LocalAsrCache>,
    #[cfg(target_os = "windows")]
    foundry_local_runtime: Arc<FoundryLocalRuntime>,
    recorder: Mutex<Option<SessionResource<Recorder>>>,
    warm_mic_pool: Mutex<WarmMicPoolState>,
    session_audio_tap: Mutex<Option<SessionResource<Arc<stype_audio::SessionAudioTap>>>>,
    session_warm_meta: Mutex<Option<(SessionId, bool, u32)>>,
    background_polishing_count: std::sync::atomic::AtomicU32,
    live_keystroke_streaming_active: AtomicBool,
    active_live_cursor_enabled: AtomicBool,
    live_cursor: Mutex<Option<live_cursor::LiveCursorHandle>>,
    active_preceding_field_tail: Mutex<Option<(SessionId, String)>>,
    active_voiced_frames: std::sync::atomic::AtomicU32,
    skip_cloud_wait_keep_raw_session: Mutex<Option<SessionId>>,
    skip_cloud_wait_notify: tokio::sync::Notify,
    active_live_clipboard_attached: AtomicBool,
    active_live_clipboard_image_attached: AtomicBool,
    active_air_gap_enforced: AtomicBool,
    selection_probe_in_flight: AtomicBool,
    live_clipboard: Mutex<crate::live_clipboard::LiveClipboardTracker>,
    post_insert_learning: Mutex<crate::post_insert_learner::PostInsertLearningStore>,
    symbol_radar: stype_lexicon::WorkspaceSymbolRadar,
    capsule_morph: Mutex<capsule_morph::CapsuleMorphStore>,
    mcp_voice: mcp_voice::McpVoiceCaptureControl,
    last_finalize_done_rx: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    recording_mute: Mutex<SharedRecordingMuteState>,
    hotkey: Mutex<Option<HotkeyMonitor>>,
    hotkey_status: Mutex<HotkeyStatus>,
    hotkey_trigger_held: AtomicBool,
    /// 防抖时间戳：handle_pressed_edge 入口检查与本字段的距离，< 250ms 的边沿直接
    /// 丢弃（误触双击 / 微动开关回弹 / 用户连点过快造成的空转写报错）。
    /// 与 `hotkey_trigger_held` 互补 —— held 防 press-without-release，本字段防
    /// press-release-press 三连过快。
    last_hotkey_dispatch_at: Mutex<Option<std::time::Instant>>,
    shortcut_recording_active: AtomicBool,
    /// 自定义组合键监听器（global-hotkey crate）。当 `prefs.hotkey.trigger == Custom` 时
    /// 代替 modifier-only 的 hotkey monitor。`None` 表示不使用自定义组合键或还没成功安装。
    combo_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    translation_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    switch_style_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    open_app_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    scene_recognition_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    output_length_level_hotkeys: Vec<Mutex<Option<ComboHotkeyMonitor>>>,
    paste_last_result_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    accept_scene_suggestion_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    raw_mode_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    ai_command_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    read_aloud_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    assistant_hotkey: Mutex<Option<AssistantHotkeyMonitor>>,
    screenshot_area_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    screenshot_full_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    output_length_override_level: Mutex<Option<u8>>,
    skip_scene_recognition_once: AtomicBool,
    /// 翻译模式触发标志。每次 begin_session 重置为 false；modifier-only 翻译键
    /// 在会话早期阶段 toggle 这个 flag；end_session 在调 polish/translate 前读
    /// 这个 flag + translation_target_language 决定走哪条管线。详见 issue #4。
    translation_modifier_seen: AtomicBool,
    translation_modifier_pending_at: Mutex<Option<Instant>>,
    /// Stype 2.0 四合一「双按 / 显式 ✦ AI 指令」状态标记。
    command_modifier_seen: AtomicBool,
    /// Stype 2.0 独立 ✦ AI 指令热键触发的新会话预置标记。
    command_modifier_pending: AtomicBool,
    /// Stype 2.0 四合一「长按快说 (≥280ms)」状态标记。
    hold_gesture_active: AtomicBool,
    /// Stype 2.0 本轮启动时无损读取到的目标应用选区快照。
    active_selection_attached: AtomicBool,
    active_dictation_selection: Mutex<Option<String>>,
    /// Stype 2.0 双按升级为 ✦ AI 指令的时间点（用于支持双按后第二下长按松手即发）。
    double_tap_elevated_at: Mutex<Option<Instant>>,
    /// 独立 ✦ AI 指令快捷键按下时间点（支持轻点免提与按住松手双模式）。
    ai_command_hotkey_pressed_at: Mutex<Option<Instant>>,
    /// 当前会话已收到的实时 ASR 字数（用于在用户尚未开口时放宽双按升级识别窗口）。
    active_live_asr_chars: std::sync::atomic::AtomicUsize,
    /// 自定义翻译快捷键是否启动了当前听写会话。用于让独立翻译快捷键复用主听写
    /// 状态机，同时避免用户在普通听写中途按翻译键时被意外停止录音。
    translation_hotkey_session_active: AtomicBool,
    /// 划词语音问答（issue #118）：与 dictation hotkey 平行的全局快捷键
    /// 监听器（global-hotkey crate）。`None` 表示功能关闭或还没成功安装。
    qa_hotkey: Mutex<Option<QaHotkeyMonitor>>,
    /// QA 单独的 session 状态，与 dictation 的 SessionPhase 不冲突。
    qa_state: Mutex<QaSessionState>,
    /// 最近一次应用到 capsule 窗口的几何状态。避免录音 level tick 反复触发
    /// resize / reposition。
    capsule_layout: Mutex<Option<CapsuleLayoutState>>,
    /// QA 用的 ASR 句柄（与主听写统一复用 ActiveAsr 全供应商通路）。
    qa_asr: Mutex<Option<ActiveAsr>>,
    /// QA 用的 Recorder 句柄。
    qa_recorder: Mutex<Option<Recorder>>,
    /// QA SSE 流取消标志。begin_qa_session 重置为 false；cancel_qa_session 设 true；
    /// polish::chat_completion_history_streaming 的 loop 每帧检查，true 时 break loop
    /// 避免取消后 LLM 仍 drain HTTP body 烧 token。详见 issue #161。
    qa_stream_cancelled: Arc<AtomicBool>,
    assistant_state: Mutex<AssistantPanelState>,
    assistant_asr: Mutex<Option<ActiveAsr>>,
    assistant_recorder: Mutex<Option<Recorder>>,
    assistant_stream_cancelled: Arc<AtomicBool>,
    /// Coordinator 退出信号。各 hotkey supervisor loop 在每轮重试 sleep 之前会检查
    /// 此 flag；为 true 时 loop 立刻 return。生产场景里 process exit 一并 reap 所有
    /// supervisor 线程，但 integration test 和未来 RunEvent::Exit 钩子需要这条
    /// 显式退出路径。审计 3.1.2。
    hotkey_registry: HotkeyRegistryControl,
    shutdown: AtomicBool,
}

#[derive(Clone)]
pub(super) struct PendingSnippetConfirmation {
    pub payload: SnippetConfirmationPayload,
    pub raw_transcript: String,
    pub base_style_pack_id: String,
    pub mode: PolishMode,
    pub front_app_name: Option<String>,
    pub front_app_bundle_id: Option<String>,
    pub app_profile_id: String,
    pub app_profile_label: String,
    pub duration_ms: u64,
    pub focus_target: Option<usize>,
    pub personal_term_correction_count: usize,
    pub personal_term_corrections: Vec<PersonalTermCorrection>,
    pub created_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionHotkeyKind {
    SwitchStyle,
    OpenApp,
    SceneRecognition,
    OutputLengthLevel(u8),
    PasteLastResult,
    AcceptSceneSuggestion,
    RawMode,
    AiCommand,
    ReadAloud,
    ScreenshotArea,
    ScreenshotFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingSnippetHotkeyAction {
    Confirm,
    Dismiss,
}

#[cfg(target_os = "windows")]
#[derive(Debug)]
struct PreparedWindowsImeSessionSlot {
    session_id: SessionId,
    prepared: PreparedWindowsImeSession,
}

impl Coordinator {
    pub fn new() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::new_with_foundry_runtime(Arc::new(FoundryLocalRuntime::new()))
        }

        #[cfg(not(target_os = "windows"))]
        {
            let history = HistoryStore::new().unwrap_or_else(|e| {
                log::error!("[coord] HistoryStore init failed: {e}; falling back to empty");
                HistoryStore::new().expect("history store init")
            });
            let prefs = PreferencesStore::new().expect("preferences store init");
            let style_packs = StylePackStore::new(&prefs).expect("style pack store init");
            let vocab = DictionaryStore::new().expect("dictionary store init");
            let correction_rules = CorrectionRuleStore::new().expect("correction rule store init");
            let snippets = SnippetStore::new().expect("snippet store init");
            let style_memory = StyleMemoryStore::new().expect("style memory store init");

            Self {
                inner: Arc::new(Inner {
                    app: Mutex::new(None),
                    history,
                    prefs,
                    style_packs,
                    vocab,
                    correction_rules,
                    snippets,
                    pending_snippet_confirmation: Mutex::new(None),
                    pending_snippet_confirm_hotkey: Mutex::new(None),
                    pending_snippet_dismiss_hotkey: Mutex::new(None),
                    style_memory,
                    inserter: TextInserter::new(),
                    state: Mutex::new(SessionState::default()),
                    asr: Mutex::new(None),
                    recorder: Mutex::new(None),
                    warm_mic_pool: Mutex::new(WarmMicPoolState::new()),
                    session_audio_tap: Mutex::new(None),
                    session_warm_meta: Mutex::new(None),
                    recording_mute: Mutex::new(SharedRecordingMuteState::new()),
                    hotkey: Mutex::new(None),
                    hotkey_status: Mutex::new(HotkeyStatus::default()),
                    hotkey_trigger_held: AtomicBool::new(false),
                    last_hotkey_dispatch_at: Mutex::new(None),
                    shortcut_recording_active: AtomicBool::new(false),
                    combo_hotkey: Mutex::new(None),
                    translation_hotkey: Mutex::new(None),
                    switch_style_hotkey: Mutex::new(None),
                    open_app_hotkey: Mutex::new(None),
                    scene_recognition_hotkey: Mutex::new(None),
                    output_length_level_hotkeys: empty_output_length_level_hotkey_slots(),
                    paste_last_result_hotkey: Mutex::new(None),
                    accept_scene_suggestion_hotkey: Mutex::new(None),
                    raw_mode_hotkey: Mutex::new(None),
                    ai_command_hotkey: Mutex::new(None),
                    read_aloud_hotkey: Mutex::new(None),
                    assistant_hotkey: Mutex::new(None),
                    screenshot_area_hotkey: Mutex::new(None),
                    screenshot_full_hotkey: Mutex::new(None),
                    output_length_override_level: Mutex::new(None),
                skip_scene_recognition_once: AtomicBool::new(false),
                    translation_modifier_seen: AtomicBool::new(false),
                    translation_modifier_pending_at: Mutex::new(None),
                    command_modifier_seen: AtomicBool::new(false),
                command_modifier_pending: AtomicBool::new(false),
                    hold_gesture_active: AtomicBool::new(false),
                    active_selection_attached: AtomicBool::new(false),
                    active_dictation_selection: Mutex::new(None),
                    double_tap_elevated_at: Mutex::new(None),
                    ai_command_hotkey_pressed_at: Mutex::new(None),
                    active_live_asr_chars: std::sync::atomic::AtomicUsize::new(0),
                    translation_hotkey_session_active: AtomicBool::new(false),
                    qa_hotkey: Mutex::new(None),
                    qa_state: Mutex::new(QaSessionState::default()),
                    capsule_layout: Mutex::new(None),
                    qa_asr: Mutex::new(None),
                    qa_recorder: Mutex::new(None),
                    qa_stream_cancelled: Arc::new(AtomicBool::new(false)),
                    assistant_state: Mutex::new(AssistantPanelState::default()),
                    assistant_asr: Mutex::new(None),
                    assistant_recorder: Mutex::new(None),
                    assistant_stream_cancelled: Arc::new(AtomicBool::new(false)),
                    local_asr_cache: Arc::new(crate::asr::local::LocalAsrCache::new()),
                    background_polishing_count: std::sync::atomic::AtomicU32::new(0),
                    live_keystroke_streaming_active: AtomicBool::new(false),
                    active_live_cursor_enabled: AtomicBool::new(false),
                    live_cursor: Mutex::new(None),
                    active_preceding_field_tail: Mutex::new(None),
                    active_voiced_frames: std::sync::atomic::AtomicU32::new(0),
                    skip_cloud_wait_keep_raw_session: Mutex::new(None),
                    skip_cloud_wait_notify: tokio::sync::Notify::new(),
                    active_live_clipboard_attached: AtomicBool::new(false),
                    active_live_clipboard_image_attached: AtomicBool::new(false),
                    active_air_gap_enforced: AtomicBool::new(false),
                    selection_probe_in_flight: AtomicBool::new(false),
                    live_clipboard: Mutex::new(crate::live_clipboard::LiveClipboardTracker::new()),
                    post_insert_learning: Mutex::new(
                        crate::post_insert_learner::PostInsertLearningStore::new(),
                    ),
                    symbol_radar: stype_lexicon::WorkspaceSymbolRadar::new(),
                    capsule_morph: Mutex::new(capsule_morph::CapsuleMorphStore::default()),
                    mcp_voice: mcp_voice::McpVoiceCaptureControl::default(),
                    last_finalize_done_rx: Mutex::new(None),
                    hotkey_registry: HotkeyRegistryControl::new(),
                    shutdown: AtomicBool::new(false),
                }),
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn new_with_foundry_runtime(foundry_local_runtime: Arc<FoundryLocalRuntime>) -> Self {
        let history = HistoryStore::new().unwrap_or_else(|e| {
            log::error!("[coord] HistoryStore init failed: {e}; falling back to empty");
            HistoryStore::new().expect("history store init")
        });
        let prefs = PreferencesStore::new().expect("preferences store init");
        let style_packs = StylePackStore::new(&prefs).expect("style pack store init");
        let vocab = DictionaryStore::new().expect("dictionary store init");
        let correction_rules = CorrectionRuleStore::new().expect("correction rule store init");
        let snippets = SnippetStore::new().expect("snippet store init");
        let style_memory = StyleMemoryStore::new().expect("style memory store init");

        Self {
            inner: Arc::new(Inner {
                app: Mutex::new(None),
                history,
                prefs,
                style_packs,
                vocab,
                correction_rules,
                snippets,
                pending_snippet_confirmation: Mutex::new(None),
                pending_snippet_confirm_hotkey: Mutex::new(None),
                pending_snippet_dismiss_hotkey: Mutex::new(None),
                style_memory,
                inserter: TextInserter::new(),
                windows_ime: WindowsImeSessionController::new(),
                prepared_windows_ime_session: Arc::new(Mutex::new(Vec::new())),
                state: Mutex::new(SessionState::default()),
                asr: Mutex::new(None),
                recorder: Mutex::new(None),
                warm_mic_pool: Mutex::new(WarmMicPoolState::new()),
                session_audio_tap: Mutex::new(None),
                session_warm_meta: Mutex::new(None),
                recording_mute: Mutex::new(SharedRecordingMuteState::new()),
                hotkey: Mutex::new(None),
                hotkey_status: Mutex::new(HotkeyStatus::default()),
                hotkey_trigger_held: AtomicBool::new(false),
                last_hotkey_dispatch_at: Mutex::new(None),
                shortcut_recording_active: AtomicBool::new(false),
                combo_hotkey: Mutex::new(None),
                translation_hotkey: Mutex::new(None),
                switch_style_hotkey: Mutex::new(None),
                open_app_hotkey: Mutex::new(None),
                scene_recognition_hotkey: Mutex::new(None),
                output_length_level_hotkeys: empty_output_length_level_hotkey_slots(),
                paste_last_result_hotkey: Mutex::new(None),
                accept_scene_suggestion_hotkey: Mutex::new(None),
                raw_mode_hotkey: Mutex::new(None),
                ai_command_hotkey: Mutex::new(None),
                read_aloud_hotkey: Mutex::new(None),
                assistant_hotkey: Mutex::new(None),
                screenshot_area_hotkey: Mutex::new(None),
                screenshot_full_hotkey: Mutex::new(None),
                output_length_override_level: Mutex::new(None),
                skip_scene_recognition_once: AtomicBool::new(false),
                translation_modifier_seen: AtomicBool::new(false),
                translation_modifier_pending_at: Mutex::new(None),
                command_modifier_seen: AtomicBool::new(false),
                command_modifier_pending: AtomicBool::new(false),
                hold_gesture_active: AtomicBool::new(false),
                active_selection_attached: AtomicBool::new(false),
                active_dictation_selection: Mutex::new(None),
                double_tap_elevated_at: Mutex::new(None),
                ai_command_hotkey_pressed_at: Mutex::new(None),
                active_live_asr_chars: std::sync::atomic::AtomicUsize::new(0),
                translation_hotkey_session_active: AtomicBool::new(false),
                qa_hotkey: Mutex::new(None),
                qa_state: Mutex::new(QaSessionState::default()),
                capsule_layout: Mutex::new(None),
                qa_asr: Mutex::new(None),
                qa_recorder: Mutex::new(None),
                qa_stream_cancelled: Arc::new(AtomicBool::new(false)),
                assistant_state: Mutex::new(AssistantPanelState::default()),
                assistant_asr: Mutex::new(None),
                assistant_recorder: Mutex::new(None),
                assistant_stream_cancelled: Arc::new(AtomicBool::new(false)),
                local_asr_cache: Arc::new(crate::asr::local::LocalAsrCache::new()),
                foundry_local_runtime,
                background_polishing_count: std::sync::atomic::AtomicU32::new(0),
                live_keystroke_streaming_active: AtomicBool::new(false),
                active_live_cursor_enabled: AtomicBool::new(false),
                live_cursor: Mutex::new(None),
                active_preceding_field_tail: Mutex::new(None),
                active_voiced_frames: std::sync::atomic::AtomicU32::new(0),
                skip_cloud_wait_keep_raw_session: Mutex::new(None),
                skip_cloud_wait_notify: tokio::sync::Notify::new(),
                active_live_clipboard_attached: AtomicBool::new(false),
                active_live_clipboard_image_attached: AtomicBool::new(false),
                active_air_gap_enforced: AtomicBool::new(false),
                selection_probe_in_flight: AtomicBool::new(false),
                live_clipboard: Mutex::new(crate::live_clipboard::LiveClipboardTracker::new()),
                post_insert_learning: Mutex::new(
                    crate::post_insert_learner::PostInsertLearningStore::new(),
                ),
                symbol_radar: stype_lexicon::WorkspaceSymbolRadar::new(),
                capsule_morph: Mutex::new(capsule_morph::CapsuleMorphStore::default()),
                mcp_voice: mcp_voice::McpVoiceCaptureControl::default(),
                last_finalize_done_rx: Mutex::new(None),
                hotkey_registry: HotkeyRegistryControl::new(),
                shutdown: AtomicBool::new(false),
            }),
        }
    }

    pub fn prewarm_asr_standby(&self) {
        dictation::schedule_volcengine_warm_standby(&self.inner);
    }

    /// 后台预加载本地 ASR 引擎；当用户在 UI 切到 local-qwen3 provider 时调一次。
    /// 加载是阻塞且数秒，所以放 spawn_blocking 里，不影响 UI 响应。
    /// 模型未下载或不在 macOS 上时静默跳过。
    pub fn preload_local_asr_in_background(self: &Arc<Self>) {
        #[cfg(target_os = "macos")]
        {
            let inner = Arc::clone(&self.inner);
            tauri::async_runtime::spawn(async move {
                let prefs = inner.prefs.get();
                let Some(model_id) =
                    crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model)
                else {
                    log::info!(
                        "[coord] local ASR preload skipped: no downloaded model ready (preferred={})",
                        prefs.local_asr_active_model
                    );
                    return;
                };
                let dir = match crate::asr::local::models::model_dir(model_id) {
                    Ok(d) => d,
                    Err(_) => return,
                };
                let cache = Arc::clone(&inner.local_asr_cache);
                let two_pass = prefs.local_asr_two_pass_synergy && model_id.is_qwen();
                let lang_hint = prefs.working_languages.first().cloned();
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = cache.get_or_load_model(model_id, &dir, lang_hint.as_deref()) {
                        log::warn!("[coord] local ASR preload failed: {e:#}");
                    }
                    if two_pass {
                        let _ = cache.get_or_load_live_preview_sensevoice(lang_hint.as_deref());
                    }
                })
                .await;
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            // no-op
        }
    }

    pub fn local_asr_two_pass_preview_loaded(&self) -> bool {
        self.inner.local_asr_cache.is_two_pass_preview_loaded()
    }

    /// 释放当前缓存的本地 ASR 引擎（用户主动点 / 或 删除模型时调）。
    pub fn release_local_asr_engine(&self) {
        self.inner.local_asr_cache.release_now();
    }

    pub fn local_asr_loaded_model(&self) -> Option<String> {
        self.inner.local_asr_cache.loaded_model_id()
    }

    pub fn bind_app(&self, handle: AppHandle) {
        *self.inner.app.lock() = Some(handle);
        self.inner.hotkey_registry.signal.notify_all();
    }

    /// 让所有 hotkey supervisor loop（dictation / qa / combo / translation /
    /// switch_style / open_app）在下一轮 sleep / poll 后退出。生产场景下进程退出
    /// 一并 reap 所有线程，但 integration test 和未来 RunEvent::Exit 钩子需要
    /// 显式退出路径。审计 3.1.2。
    #[allow(dead_code)]
    pub fn request_shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::SeqCst);
        self.inner.hotkey_registry.signal.notify_all();
    }

    pub fn start_hotkey_listener(&self) {
        // 起一个守护线程，反复尝试安装 hotkey hook。Accessibility 一被授予，
        // 下一轮检查会自动安装监听。
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-hotkey-supervisor".into())
            .spawn(move || hotkey_supervisor_loop(inner))
            .ok();
    }

    pub fn stop_hotkey_listener(&self) {
        self.inner.hotkey.lock().take();
    }

    /// 启用 QA 快捷键（纳入统一事件驱动 HotkeyRegistry，空闲零轮询）。
    pub fn start_qa_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, HOTKEY_MASK_QA);
    }

    pub fn stop_qa_hotkey_listener(&self) {
        self.inner.hotkey_registry.disable_mask(HOTKEY_MASK_QA);
        take_qa_hotkey_on_main_thread(&self.inner);
    }

    /// 启用自定义组合键监听器（纳入统一事件驱动 HotkeyRegistry）。
    pub fn start_combo_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, HOTKEY_MASK_COMBO);
    }

    pub fn stop_combo_hotkey_listener(&self) {
        self.inner.hotkey_registry.disable_mask(HOTKEY_MASK_COMBO);
        take_combo_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_translation_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, HOTKEY_MASK_TRANSLATION);
    }

    pub fn stop_translation_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(HOTKEY_MASK_TRANSLATION);
        take_translation_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_switch_style_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, action_hotkey_mask(ActionHotkeyKind::SwitchStyle));
    }

    pub fn stop_switch_style_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::SwitchStyle));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::SwitchStyle);
    }

    pub fn start_open_app_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, action_hotkey_mask(ActionHotkeyKind::OpenApp));
    }

    pub fn stop_open_app_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::OpenApp));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::OpenApp);
    }

    pub fn start_scene_recognition_hotkey_listener(&self) {
        self.inner.hotkey_registry.enable_mask(
            &self.inner,
            action_hotkey_mask(ActionHotkeyKind::SceneRecognition),
        );
    }

    pub fn stop_scene_recognition_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::SceneRecognition));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::SceneRecognition);
    }

    pub fn start_output_length_level_hotkey_listeners(&self) {
        let mut mask = 0u32;
        for level in 1..=7 {
            mask |= action_hotkey_mask(ActionHotkeyKind::OutputLengthLevel(level));
        }
        self.inner.hotkey_registry.enable_mask(&self.inner, mask);
    }

    pub fn stop_output_length_level_hotkey_listeners(&self) {
        let mut mask = 0u32;
        for level in 1..=7 {
            mask |= action_hotkey_mask(ActionHotkeyKind::OutputLengthLevel(level));
        }
        self.inner.hotkey_registry.disable_mask(mask);
        for level in 1..=7 {
            take_action_hotkey_on_main_thread(
                &self.inner,
                ActionHotkeyKind::OutputLengthLevel(level),
            );
        }
    }

    pub fn start_paste_last_result_hotkey_listener(&self) {
        self.inner.hotkey_registry.enable_mask(
            &self.inner,
            action_hotkey_mask(ActionHotkeyKind::PasteLastResult),
        );
    }

    pub fn stop_paste_last_result_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::PasteLastResult));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::PasteLastResult);
    }

    pub fn start_accept_scene_suggestion_hotkey_listener(&self) {
        self.inner.hotkey_registry.enable_mask(
            &self.inner,
            action_hotkey_mask(ActionHotkeyKind::AcceptSceneSuggestion),
        );
    }

    pub fn stop_accept_scene_suggestion_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::AcceptSceneSuggestion));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::AcceptSceneSuggestion);
    }

    pub fn start_raw_mode_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, action_hotkey_mask(ActionHotkeyKind::RawMode));
    }

    pub fn start_ai_command_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, action_hotkey_mask(ActionHotkeyKind::AiCommand));
    }

    pub fn stop_ai_command_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::AiCommand));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::AiCommand);
    }

    pub fn start_read_aloud_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, action_hotkey_mask(ActionHotkeyKind::ReadAloud));
    }

    pub fn stop_read_aloud_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::ReadAloud));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ReadAloud);
    }

    pub fn start_assistant_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .enable_mask(&self.inner, HOTKEY_MASK_ASSISTANT);
    }

    pub fn stop_assistant_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(HOTKEY_MASK_ASSISTANT);
        take_assistant_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_screenshot_hotkey_listeners(&self) {
        let mask = action_hotkey_mask(ActionHotkeyKind::ScreenshotArea)
            | action_hotkey_mask(ActionHotkeyKind::ScreenshotFull);
        self.inner.hotkey_registry.enable_mask(&self.inner, mask);
    }

    pub fn stop_screenshot_hotkey_listeners(&self) {
        let mask = action_hotkey_mask(ActionHotkeyKind::ScreenshotArea)
            | action_hotkey_mask(ActionHotkeyKind::ScreenshotFull);
        self.inner.hotkey_registry.disable_mask(mask);
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ScreenshotArea);
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ScreenshotFull);
    }

    pub fn stop_raw_mode_hotkey_listener(&self) {
        self.inner
            .hotkey_registry
            .disable_mask(action_hotkey_mask(ActionHotkeyKind::RawMode));
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::RawMode);
    }

    /// 用户在设置里改了自定义组合键时调用。
    pub fn update_combo_hotkey_binding(&self) {
        let prefs = self.inner.prefs.get();
        if crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey).is_some() {
            // 修饰键单键由 HotkeyMonitor 处理，组合键 monitor 要释放。
            take_combo_hotkey_on_main_thread(&self.inner);
            log::info!("[coord] combo hotkey 已关闭（modifier-only）");
            return;
        }
        let binding = prefs.dictation_hotkey.clone();
        if is_unconfigured_shortcut(&binding) {
            // Custom 但没录到有效主键：清掉旧 monitor，避免旧快捷键继续生效。
            take_combo_hotkey_on_main_thread(&self.inner);
            log::info!("[coord] combo hotkey 已关闭（无绑定）");
            return;
        };
        {
            let guard = self.inner.combo_hotkey.lock();
            if let Some(monitor) = guard.as_ref() {
                if monitor.matches_binding(&binding) {
                    return;
                }
            } else {
                drop(guard);
                if self.inner.hotkey_registry.is_enabled(HOTKEY_MASK_COMBO) {
                    self.inner.hotkey_registry.signal.notify_all();
                }
                return;
            }
        }
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update combo hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = inner_clone.combo_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding_for_main) {
                    log::warn!("[coord] update combo hotkey binding 失败: {e}");
                }
            }
        });
    }

    /// 用户在设置里改了 QA 组合键时调用。先持久化（由 prefs.set 完成），
    /// 然后通知活着的 monitor 重新注册；monitor 不存在时唤醒统一 registry 安装。
    pub fn update_qa_hotkey_binding(&self) {
        let prefs = self.inner.prefs.get();
        let Some(binding) = prefs.qa_hotkey.clone() else {
            take_qa_hotkey_on_main_thread(&self.inner);
            log::info!("[coord] QA hotkey 已关闭");
            self.update_modifier_shortcut_bindings();
            return;
        };
        if is_unconfigured_shortcut(&binding) {
            take_qa_hotkey_on_main_thread(&self.inner);
            self.update_modifier_shortcut_bindings();
            return;
        }
        if crate::shortcut_binding::legacy_modifier_trigger(&binding).is_some() {
            take_qa_hotkey_on_main_thread(&self.inner);
            self.update_modifier_shortcut_bindings();
            log::info!("[coord] QA hotkey uses modifier-only listener");
            return;
        }
        self.update_modifier_shortcut_bindings();
        {
            let guard = self.inner.qa_hotkey.lock();
            if let Some(monitor) = guard.as_ref() {
                if monitor.matches_binding(&binding) {
                    return;
                }
            } else {
                drop(guard);
                if self.inner.hotkey_registry.is_enabled(HOTKEY_MASK_QA) {
                    self.inner.hotkey_registry.signal.notify_all();
                }
                return;
            }
        }
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update QA hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = inner_clone.qa_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding_for_main) {
                    log::warn!("[coord] update QA hotkey binding 失败: {e}");
                }
            }
        });
    }

    pub fn update_translation_hotkey_binding(&self) {
        if let Err(e) = self.try_update_translation_hotkey_binding() {
            log::warn!("[coord] update translation hotkey binding 失败: {e}");
        }
    }

    pub fn try_update_translation_hotkey_binding(&self) -> Result<(), String> {
        let prefs = self.inner.prefs.get();
        if is_builtin_translation_shift(&prefs.translation_hotkey)
            || crate::shortcut_binding::legacy_modifier_trigger(&prefs.translation_hotkey).is_some()
            || is_unconfigured_shortcut(&prefs.translation_hotkey)
        {
            take_translation_hotkey_on_main_thread(&self.inner);
            self.update_modifier_shortcut_bindings();
            log::info!("[coord] translation hotkey uses modifier-only or unconfigured listener");
            return Ok(());
        }
        self.update_modifier_shortcut_bindings();
        if self
            .inner
            .translation_hotkey
            .lock()
            .as_ref()
            .is_some_and(|m| m.matches_binding(&prefs.translation_hotkey))
        {
            return Ok(());
        }
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            return Err("AppHandle 未 bind，无法注册翻译快捷键".into());
        };
        let inner_clone = Arc::clone(&self.inner);
        let binding_for_main = prefs.translation_hotkey.clone();
        let (result_tx, result_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let _ = app.run_on_main_thread(move || {
            let result = update_translation_hotkey_on_main_thread(inner_clone, binding_for_main);
            let _ = result_tx.send(result.map_err(|e| e.to_string()));
        });
        match result_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => Err("注册翻译快捷键超时".into()),
        }
    }

    pub fn update_switch_style_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::SwitchStyle);
    }

    pub fn update_open_app_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::OpenApp);
    }

    pub fn update_scene_recognition_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::SceneRecognition);
    }

    pub fn update_output_length_level_hotkey_binding(&self, level: u8) {
        self.update_action_hotkey_binding(ActionHotkeyKind::OutputLengthLevel(level));
    }

    pub fn update_output_length_level_hotkey_bindings(&self) {
        for level in 1..=7 {
            self.update_output_length_level_hotkey_binding(level);
        }
    }

    pub fn update_paste_last_result_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::PasteLastResult);
    }

    pub fn update_accept_scene_suggestion_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::AcceptSceneSuggestion);
    }

    pub fn update_raw_mode_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::RawMode);
    }

    pub fn update_ai_command_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::AiCommand);
    }

    pub fn update_read_aloud_hotkey_binding(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::ReadAloud);
    }

    pub fn update_assistant_hotkey_binding(&self) {
        let binding = match self.inner.prefs.get().assistant_hotkey {
            Some(binding) => binding,
            None => {
                take_assistant_hotkey_on_main_thread(&self.inner);
                log::info!("[coord] assistant hotkey 已关闭");
                return;
            }
        };
        if is_unconfigured_shortcut(&binding) {
            take_assistant_hotkey_on_main_thread(&self.inner);
            return;
        }
        if is_modifier_only_shortcut(&binding) {
            take_assistant_hotkey_on_main_thread(&self.inner);
            log::warn!("[coord] assistant hotkey 使用了不支持的 modifier-only 绑定，已关闭");
            return;
        }
        {
            let guard = self.inner.assistant_hotkey.lock();
            if let Some(monitor) = guard.as_ref() {
                if monitor.matches_binding(&binding) {
                    return;
                }
            } else {
                drop(guard);
                if self.inner.hotkey_registry.is_enabled(HOTKEY_MASK_ASSISTANT) {
                    self.inner.hotkey_registry.signal.notify_all();
                }
                return;
            }
        }
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update assistant hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = inner_clone.assistant_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding) {
                    log::warn!("[coord] update assistant hotkey binding 失败: {e}");
                }
            }
        });
    }

    pub fn update_screenshot_hotkey_bindings(&self) {
        self.update_action_hotkey_binding(ActionHotkeyKind::ScreenshotArea);
        self.update_action_hotkey_binding(ActionHotkeyKind::ScreenshotFull);
    }

    fn update_action_hotkey_binding(&self, kind: ActionHotkeyKind) {
        let binding = action_hotkey_binding(&self.inner, kind);
        if is_unconfigured_shortcut(&binding) {
            take_action_hotkey_on_main_thread(&self.inner, kind);
            return;
        }
        if is_modifier_only_shortcut(&binding) {
            take_action_hotkey_on_main_thread(&self.inner, kind);
            log::warn!("[coord] action hotkey {kind:?} 使用了不支持的 modifier-only 绑定，已关闭");
            return;
        }
        {
            let guard = action_hotkey_slot(&self.inner, kind).lock();
            if let Some(monitor) = guard.as_ref() {
                if monitor.matches_binding(&binding) {
                    return;
                }
            } else {
                drop(guard);
                if self
                    .inner
                    .hotkey_registry
                    .is_enabled(action_hotkey_mask(kind))
                {
                    self.inner.hotkey_registry.signal.notify_all();
                }
                return;
            }
        }

        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update action hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = action_hotkey_slot(&inner_clone, kind).lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding) {
                    log::warn!("[coord] update action hotkey {kind:?} binding 失败: {e}");
                }
            }
        });
    }

    /// 给前端 Settings 渲染当前 QA 快捷键 label（如 "Cmd+Shift+;"）。
    /// `qa_hotkey == None` 时返回空串，UI 据此显示「未启用」。
    pub fn qa_hotkey_label(&self) -> String {
        self.inner
            .prefs
            .get()
            .qa_hotkey
            .as_ref()
            .map(|b| b.display_label())
            .unwrap_or_default()
    }

    /// 用户点 ✕ / 按 Esc 关 QA 浮窗时调。等价于：取消任何进行中的录音 +
    /// 清空多轮对话历史 + 隐藏窗口。详见 issue #118 v2。
    /// 文字指令直接提问(快捷动作/追问 chips/关联词下钻):跳过录音识别,
    /// 复用 run_qa_question_turn 走同一套消息/流式/事件管线。仅 QA 空闲时接受,
    /// 避免与语音回合抢状态。
    pub async fn submit_qa_text_question(&self, question: String) -> Result<(), String> {
        let q = question.trim().to_string();
        if q.is_empty() {
            return Err("问题为空".to_string());
        }
        begin_qa_text_question_state(&self.inner)?;
        run_qa_question_turn(&self.inner, q, None).await
    }

    pub fn qa_window_dismiss(&self) {
        close_qa_panel(&self.inner);
    }

    /// 用户点 📌 切换 pinned 状态。pinned=true 时浮窗不自动隐藏。
    pub fn qa_window_pin(&self, pinned: bool) {
        self.inner.qa_state.lock().pinned = pinned;
        log::info!("[coord] QA window pinned={pinned}");
    }

    pub async fn submit_assistant_text_question(
        &self,
        question: String,
        force_new: bool,
    ) -> Result<(), String> {
        submit_assistant_text_question(&self.inner, question, force_new).await
    }

    pub fn assistant_window_dismiss(&self) {
        close_assistant_panel(&self.inner);
    }

    pub fn assistant_cancel_current(&self) {
        cancel_assistant_session(&self.inner);
    }

    pub fn assistant_new_panel_session(&self) {
        start_new_assistant_conversation(&self.inner);
        open_assistant_panel(&self.inner, false);
    }

    pub fn assistant_panel_snapshot(&self) -> AssistantPanelSnapshot {
        let state = self.inner.assistant_state.lock();
        AssistantPanelSnapshot {
            session_id: state.assistant_session_id.clone(),
            last_answer: state.last_answer.clone(),
        }
    }

    pub fn assistant_insert_current_answer(&self) -> Result<InsertStatus, String> {
        insert_assistant_current_answer(&self.inner)
    }

    pub fn qa_replace_rewrite_preview(&self) -> Result<InsertStatus, String> {
        let pending = self
            .inner
            .qa_state
            .lock()
            .pending_rewrite_preview
            .clone()
            .ok_or_else(|| "没有可替换的改写预览".to_string())?;

        emit_qa_replace_state(&self.inner, "replace_requested", None);

        let current_selection = capture_selection();
        let prefs = self.inner.prefs.get();
        let status = if selection_matches_rewrite_preview(
            current_selection
                .as_ref()
                .map(|selection| selection.text.as_str()),
            &pending.original_selection,
        ) {
            self.inner.inserter.insert(
                &pending.preview_text,
                prefs.restore_clipboard_after_paste,
                prefs.paste_shortcut,
            )
        } else {
            self.inner.inserter.copy_fallback(&pending.preview_text)
        };

        match status {
            InsertStatus::Inserted | InsertStatus::PasteSent => {
                self.inner.qa_state.lock().pending_rewrite_preview = None;
                emit_qa_replace_state(&self.inner, "replace_inserted", None);
            }
            InsertStatus::CopiedFallback => {
                self.inner.qa_state.lock().pending_rewrite_preview = None;
                emit_qa_replace_state(
                    &self.inner,
                    "replace_copied",
                    Some("原选区已变化，已复制改写预览。".to_string()),
                );
            }
            InsertStatus::Failed => {
                emit_qa_replace_state(
                    &self.inner,
                    "replace_failed",
                    Some("替换失败，请手动复制预览。".to_string()),
                );
            }
        }

        Ok(status)
    }

    pub fn history(&self) -> &HistoryStore {
        &self.inner.history
    }

    pub fn insert_reusable_text(&self, text: String) -> Result<InsertStatus, String> {
        insert_reusable_text(&self.inner, &text)
    }

    pub fn insert_snippet(&self, id: String) -> Result<InsertStatus, String> {
        let text = reusable_snippet_text_by_id(&self.inner, &id)?;
        insert_reusable_text(&self.inner, &text)
    }

    pub fn confirm_pending_snippet(&self, id: String) -> Result<InsertStatus, String> {
        confirm_pending_snippet(&self.inner, &id)
    }

    pub fn dismiss_pending_snippet(&self, id: String) -> Result<(), String> {
        dismiss_pending_snippet(&self.inner, &id)
    }

    pub fn insert_history_entry(&self, id: String) -> Result<InsertStatus, String> {
        let text = reusable_history_text_by_id(&self.inner, &id)?;
        insert_reusable_text(&self.inner, &text)
    }

    pub fn paste_last_result(&self) -> Result<InsertStatus, String> {
        let text = latest_reusable_history_text(&self.inner)?;
        insert_reusable_text(&self.inner, &text)
    }

    pub fn prefs(&self) -> &PreferencesStore {
        &self.inner.prefs
    }
    pub fn style_packs(&self) -> &StylePackStore {
        &self.inner.style_packs
    }
    pub fn vocab(&self) -> &DictionaryStore {
        &self.inner.vocab
    }
    pub fn correction_rules(&self) -> &CorrectionRuleStore {
        &self.inner.correction_rules
    }
    pub fn snippets(&self) -> &SnippetStore {
        &self.inner.snippets
    }
    pub fn style_memory(&self) -> &StyleMemoryStore {
        &self.inner.style_memory
    }

    pub fn update_history_final_text(
        &self,
        id: &str,
        final_text: &str,
    ) -> anyhow::Result<crate::types::UpdateHistoryFinalTextResult> {
        let trimmed = final_text.trim();
        if trimmed.is_empty() {
            anyhow::bail!("修改后的文本不能为空");
        }
        let (session, previous) = self.history().update_final_text(id, trimmed)?;
        let candidates = crate::style_diff_learner::analyze_user_edit_diff(
            &previous,
            &session.final_text,
            session.app_name.as_deref(),
        );
        Ok(crate::types::UpdateHistoryFinalTextResult {
            session,
            candidates,
        })
    }

    pub fn list_pending_style_learning(&self) -> Vec<crate::types::ObservedPostInsertEdit> {
        self.inner.post_insert_learning.lock().list()
    }

    pub fn dismiss_pending_style_learning(&self, id: &str) -> bool {
        let removed = self.inner.post_insert_learning.lock().dismiss(id);
        if removed {
            emit_style_learning_updated(&self.inner);
        }
        removed
    }

    pub fn clear_pending_style_learning(&self) {
        self.inner.post_insert_learning.lock().clear();
        emit_style_learning_updated(&self.inner);
    }

    pub async fn run_speed_doctor(&self, include_live_network_probe: bool) -> crate::types::SpeedDoctorReport {
        let prefs = self.prefs().get();
        let active_asr = CredentialsVault::get_active_asr();
        let active_llm = CredentialsVault::get_active_llm();
        let snap = CredentialsVault::snapshot();

        let asr_is_local = crate::asr::local::is_local_qwen3(&active_asr)
            || crate::asr::local::foundry::is_foundry_local_whisper(&active_asr);

        let asr_probe_url = if asr_is_local {
            None
        } else if active_asr == crate::asr::bailian::PROVIDER_ID {
            Some(read_bailian_credentials().endpoint)
        } else if is_whisper_compatible_provider(&active_asr) {
            let (_, base_url, _) = read_whisper_credentials();
            let resolved = if !base_url.trim().is_empty() {
                base_url
            } else {
                match active_asr.as_str() {
                    "siliconflow" => "https://api.siliconflow.cn/v1".to_string(),
                    "zhipu" => "https://open.bigmodel.cn/api/paas/v4".to_string(),
                    "groq" => "https://api.groq.com/openai/v1".to_string(),
                    _ => "https://api.openai.com/v1".to_string(),
                }
            };
            Some(resolved)
        } else {
            Some(read_volc_credentials().endpoint().to_string())
        };

        let asr_bypasses_system_proxy = if asr_is_local {
            true
        } else if is_whisper_compatible_provider(&active_asr) {
            asr_probe_url
                .as_deref()
                .is_some_and(crate::polish::should_bypass_proxy_for_base_url)
        } else {
            // tokio-tungstenite WebSocket 连接直走 OS TCP，不读取 HTTP_PROXY 环境变量
            true
        };

        let llm_api_key = snap.ark_api_key.clone().filter(|s| !s.trim().is_empty());
        let llm_model = snap
            .ark_model_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if active_llm == "ark" {
                    ARK_DEFAULT_LLM_MODEL.to_string()
                } else if active_llm == "gemini" {
                    "gemini-2.5-flash".to_string()
                } else if active_llm == CODEX_OAUTH_PROVIDER_ID {
                    CODEX_DEFAULT_MODEL.to_string()
                } else {
                    "deepseek-v3-2".to_string()
                }
            });

        let llm_base_url = if active_llm == "gemini" {
            Some(
                snap.ark_endpoint
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".into()),
            )
        } else if active_llm == CODEX_OAUTH_PROVIDER_ID {
            Some(crate::polish::CODEX_DEFAULT_BASE_URL.to_string())
        } else {
            resolve_ark_endpoint_with_policy(
                llm_api_key.as_deref().unwrap_or(""),
                snap.ark_endpoint.clone().filter(|s| !s.trim().is_empty()),
            )
            .ok()
        };

        let llm_upstream_probe_url = llm_base_url.as_deref().and_then(|url| {
            let is_loop = crate::network_doctor::normalize_probe_http_url(url)
                .is_some_and(|(_, h)| crate::types::is_loopback_host(&h));
            if is_loop && active_llm == "ark" {
                Some("https://ark.cn-beijing.volces.com/api/v3".to_string())
            } else {
                None
            }
        });

        let llm_bypasses_system_proxy = llm_base_url
            .as_deref()
            .is_some_and(crate::polish::should_bypass_proxy_for_base_url);

        let asr_configured = asr_is_local
            || snap.asr_api_key.as_deref().is_some_and(|s| !s.trim().is_empty())
            || (snap.volcengine_app_key.as_deref().is_some_and(|s| !s.trim().is_empty())
                && snap.volcengine_access_key.as_deref().is_some_and(|s| !s.trim().is_empty()));
        let llm_configured = active_llm == CODEX_OAUTH_PROVIDER_ID
            || llm_api_key.is_some()
            || llm_upstream_probe_url.is_some();

        let recent_sessions = self.history().list().unwrap_or_default();

        let input = crate::types::SpeedDoctorInput {
            active_asr_provider: active_asr,
            asr_configured,
            asr_probe_url,
            asr_is_local,
            asr_bypasses_system_proxy,
            active_llm_provider: active_llm,
            llm_configured,
            llm_base_url,
            llm_upstream_probe_url,
            llm_api_key,
            llm_model,
            llm_thinking_enabled: prefs.llm_thinking_enabled,
            llm_bypasses_system_proxy,
            short_utterance_bypass_enabled: prefs.short_utterance_bypass,
            include_live_network_probe,
            recent_sessions,
        };

        crate::network_doctor::run_speed_doctor(input).await
    }

    /// 语音叮嘱 → LLM 整理成候选条目(不落库,前端确认后再写)。
    pub async fn organize_style_memory_instruction(
        &self,
        instruction: String,
    ) -> anyhow::Result<Vec<StyleMemoryCandidate>> {
        let trimmed = instruction.trim().to_string();
        if trimmed.is_empty() {
            anyhow::bail!("叮嘱内容为空");
        }
        let prefs = self.prefs().get();
        let messages = [crate::types::QaChatMessage {
            role: "user".to_string(),
            content: build_style_memory_organize_prompt(&trimmed),
        }];
        let reply = answer_chat_dispatch(
            &messages,
            &prefs.working_languages,
            prefs.chinese_script_preference,
            prefs.output_language_preference,
            prefs.llm_thinking_enabled,
            None,
            |_| {},
            || false,
        )
        .await?;
        let candidates = parse_style_memory_candidates(&reply);
        log::info!(
            "[style-memory] organize instruction chars={} -> {} candidates",
            trimmed.chars().count(),
            candidates.len()
        );
        Ok(candidates)
    }

    pub fn update_hotkey_binding(&self) {
        let prefs = self.inner.prefs.get();
        let dictation_trigger =
            crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey);
        let binding = crate::types::HotkeyBinding {
            trigger: dictation_trigger.unwrap_or(crate::types::HotkeyTrigger::Custom),
            mode: prefs.hotkey.mode,
            keys: None,
        };
        if dictation_trigger.is_some() {
            take_combo_hotkey_on_main_thread(&self.inner);
        } else {
            self.update_combo_hotkey_binding();
        }
        self.ensure_modifier_hotkey_monitor(binding);
        self.update_modifier_shortcut_bindings();
    }

    fn ensure_modifier_hotkey_monitor(&self, binding: crate::types::HotkeyBinding) {
        let exclusive_takeover = self.inner.prefs.get().exclusive_hotkey_takeover;
        if let Some(monitor) = self.inner.hotkey.lock().as_ref() {
            monitor.update_binding(binding);
            monitor.set_exclusive_double_tap_takeover(exclusive_takeover);
            return;
        }
        let (tx, rx) = mpsc::channel::<HotkeyEvent>();
        match HotkeyMonitor::start(binding, tx) {
            Ok(monitor) => {
                monitor.set_exclusive_double_tap_takeover(exclusive_takeover);
                let adapter = monitor.kind();
                *self.inner.hotkey.lock() = Some(monitor);
                *self.inner.hotkey_status.lock() = HotkeyStatus {
                    adapter,
                    state: HotkeyStatusState::Installed,
                    message: Some(format!("{} 已安装", adapter.display_name())),
                    last_error: None,
                };
                let inner_clone = Arc::clone(&self.inner);
                std::thread::Builder::new()
                    .name("openless-hotkey-bridge".into())
                    .spawn(move || hotkey_bridge_loop(inner_clone, rx))
                    .ok();
            }
            Err(e) => {
                *self.inner.hotkey_status.lock() = HotkeyStatus {
                    adapter: HotkeyMonitor::capability().adapter,
                    state: HotkeyStatusState::Failed,
                    message: Some(e.message.clone()),
                    last_error: Some(e),
                };
            }
        }
    }

    pub fn update_modifier_shortcut_bindings(&self) {
        if let Some(monitor) = self.inner.hotkey.lock().as_ref() {
            let (qa_trigger, translation_trigger) = modifier_shortcut_triggers(&self.inner);
            monitor.update_modifier_shortcuts(qa_trigger, translation_trigger);
        }
    }

    pub fn hotkey_status(&self) -> HotkeyStatus {
        self.inner.hotkey_status.lock().clone()
    }

    pub fn hotkey_capability(&self) -> HotkeyCapability {
        HotkeyMonitor::capability()
    }

    pub async fn start_dictation(&self) -> Result<(), String> {
        begin_session(&self.inner).await
    }

    pub async fn stop_dictation(&self) -> Result<(), String> {
        if self.try_intercept_capsule_for_mcp_voice(true) {
            return Ok(());
        }
        if self.inner.capsule_morph.lock().pending_surgical.is_some() {
            let _ = self.capsule_apply_surgical_edit().await?;
            return Ok(());
        }
        if self.inner.state.lock().phase == SessionPhase::Starting {
            request_stop_during_starting(&self.inner, "manual stop");
            return Ok(());
        }
        end_session(&self.inner).await
    }

    pub fn cancel_dictation(&self) {
        if self.try_intercept_capsule_for_mcp_voice(false) {
            return;
        }
        if self.inner.capsule_morph.lock().is_holding_capsule_open() {
            self.capsule_discard_surgical_edit();
            return;
        }
        cancel_session(&self.inner);
    }

    /// 检查当前是否存在活跃前台口述/转写/润色任务，供自动更新重启确认弹窗提示用户。
    pub fn active_foreground_task_summary(&self) -> Option<String> {
        let phase = self.inner.state.lock().phase;
        match phase {
            SessionPhase::Idle => None,
            SessionPhase::Starting | SessionPhase::Listening => {
                Some("当前正在录音听写中，确认重启前会自动将已录音频安全保存至本地音频黑匣子。".into())
            }
            SessionPhase::Processing | SessionPhase::Inserting => {
                Some("当前有一段语音正在后台转写/上屏中，建议稍候 1–2 秒完成或确认保存后重启。".into())
            }
        }
    }

    /// 自动更新覆盖安装前：释放 TTS 播放子进程、本地离线引擎 mmap/子服务与暖麦设备占用，并刷盘 SQLite WAL。
    pub async fn quiesce_before_update_install(&self) {
        crate::speech::stop();
        self.inner.local_asr_cache.release_now();
        #[cfg(target_os = "windows")]
        {
            let _ = self.inner.foundry_local_runtime.release_now().await;
        }
        resources::evict_warm_mic_pool(&self.inner, "updater-install-quiesce");
        crate::persistence::flush_and_checkpoint_for_shutdown(
            &self.inner.history,
            &self.inner.vocab,
        );
    }

    /// 最终重启进入新版本前：若仍有进行中的录音先抢救落盘至 AudioVault，随后关闭热键钩子、音频流、子进程并完成 WAL 检查点。
    pub async fn quiesce_for_final_restart(&self) {
        let active_sid = {
            let st = self.inner.state.lock();
            if st.phase != SessionPhase::Idle {
                Some(st.session_id)
            } else {
                None
            }
        };
        if let Some(sid) = active_sid {
            if let Some((wav_bytes, dur_ms)) =
                resources::take_session_audio_tap_wav(&self.inner, sid, 150)
            {
                let rescue_id = uuid::Uuid::new_v4().to_string();
                if crate::persistence::save_session_audio_wav(&rescue_id, &wav_bytes, dur_ms).is_ok()
                {
                    log::info!(
                        "[updater] saved in-flight dictation audio ({dur_ms}ms) to AudioVault id={rescue_id} before restart"
                    );
                }
            }
            cancel_session(&self.inner);
        }
        flush_active_post_insert_observation(&self.inner, None);
        self.quiesce_before_update_install().await;
        self.stop_hotkey_listener();
        self.request_shutdown();
    }

    /// 返回当前听写阶段（read-only 快照），供 CLI 入口在 dispatch toggle 时决策。
    /// 与原热键边沿走的 `handle_pressed` 分支完全相同的判定逻辑：Idle → start，
    /// Listening → stop。Linux/Wayland 下桌面快捷键 → CLI 转发是唯一触发路径，
    /// 必须复用这套语义。
    pub fn dictation_phase_for_cli(&self) -> SessionPhase {
        self.inner.state.lock().phase
    }

    /// CLI 入口的 QA toggle：直接复用 modifier-only QA 热键边沿的处理函数。
    /// 与 `handle_qa_hotkey_pressed` 同语义 — Idle → 开浮窗 / Recording → 收尾 /
    /// Processing → 忽略。Wayland 下没有 modifier-only / global-hotkey 监听，CLI
    /// 是唯一进入点。
    pub async fn cli_toggle_qa_panel(&self) {
        handle_qa_hotkey_pressed(&self.inner).await;
    }

    pub async fn cli_toggle_assistant_panel(&self) {
        handle_assistant_hotkey_pressed(&self.inner).await;
    }

    pub fn set_shortcut_recording_active(&self, active: bool) {
        self.inner
            .shortcut_recording_active
            .store(active, Ordering::SeqCst);
        if active {
            reset_shortcut_held_state(&self.inner);
        }
        log::info!("[coord] shortcut recording active={active}");
    }

    pub async fn handle_window_hotkey_event(
        &self,
        event_type: String,
        key: String,
        code: String,
        repeat: bool,
    ) -> Result<(), String> {
        handle_window_hotkey_event(&self.inner, event_type, key, code, repeat).await
    }

    #[cfg(any(debug_assertions, test))]
    pub async fn inject_hotkey_click_for_dev(&self) -> Result<(), String> {
        log::info!("[coord] dev hotkey injection started");
        handle_pressed(&self.inner).await;
        handle_released(&self.inner).await;
        cancel_session(&self.inner);
        Ok(())
    }

    pub async fn repolish(&self, raw_text: String, mode: PolishMode) -> Result<String, String> {
        self.repolish_with_style_pack(
            raw_text,
            mode,
            None,
            crate::types::RepolishStrategy::CurrentStylePack,
        )
        .await
    }

    pub async fn repolish_with_style_pack(
        &self,
        raw_text: String,
        mode: PolishMode,
        style_pack_id: Option<String>,
        strategy: crate::types::RepolishStrategy,
    ) -> Result<String, String> {
        let hotwords = enabled_phrases(&self.inner);
        let prefs = self.inner.prefs.get();
        let pack = match strategy {
            crate::types::RepolishStrategy::CurrentStylePack => self
                .inner
                .style_packs
                .get_or_default_active(&prefs.active_style_pack_id)
                .map_err(|e| e.to_string())?,
            crate::types::RepolishStrategy::OriginalStylePack => {
                let id = style_pack_id
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| "stylePackUnavailable".to_string())?;
                let pack = self
                    .inner
                    .style_packs
                    .get(id)
                    .map_err(|_| "stylePackUnavailable".to_string())?;
                if !pack.enabled {
                    return Err("stylePackUnavailable".to_string());
                }
                pack
            }
        };
        let style_system_prompt = crate::types::style_pack_runtime_prompt(&pack);
        let working_languages = prefs.working_languages;
        let chinese_script_preference = prefs.chinese_script_preference;
        let output_language_preference = prefs.output_language_preference;
        let llm_thinking_enabled = prefs.llm_thinking_enabled;
        let effective_mode = pack.base_mode;
        log::info!(
            "[style-pack] repolish dispatch active_pack={} kind={:?} effective_mode={:?} legacy_mode={:?} strategy={:?} raw_chars={} prompt_chars={} hotwords={} thinking={}",
            pack.id,
            pack.kind,
            effective_mode,
            mode,
            strategy,
            raw_text.chars().count(),
            style_system_prompt.chars().count(),
            hotwords.len(),
            llm_thinking_enabled
        );
        if effective_mode == PolishMode::Raw && !raw_style_pack_uses_llm(&pack) {
            log::info!(
                "[style-pack] repolish bypass llm active_pack={} reason=default_builtin_raw",
                pack.id
            );
            return Ok(raw_text);
        }
        // repolish 是历史记录里手动重新润色，不再绑定原 session 的前台 app；
        // 当下用户调起的 app 才是相关上下文（如果可拿）。
        let front_app = capture_frontmost_app();
        // repolish 是用户主动对单条历史"重新润色"，不应该被对话感知上下文影响——
        // 用户改的就是这一条本身，不要把别的会话拿进来。所以始终走单轮路径。
        polish_text(
            &raw_text,
            effective_mode,
            &hotwords,
            &style_system_prompt,
            &working_languages,
            chinese_script_preference,
            output_language_preference,
            llm_thinking_enabled,
            front_app.as_deref(),
            &[],
        )
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn retranscribe_history_entry(
        &self,
        session_id: String,
    ) -> Result<DictationSession, String> {
        let wav_path = crate::persistence::recording_path_for_session(&session_id)
            .map_err(|e| e.to_string())?;
        if !wav_path.is_file() {
            return Err("未找到该会话的本地录音缓存（可能已超过24小时清理期）".into());
        }
        let wav_bytes = tokio::fs::read(&wav_path)
            .await
            .map_err(|e| format!("读取本地录音失败: {e}"))?;
        let (pcm_bytes, _samples, wav_duration_ms) =
            stype_audio::decode_wav_pcm16le(&wav_bytes).map_err(|e| format!("解析WAV失败: {e}"))?;

        let existing = self
            .inner
            .history
            .list()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| "未找到对应的历史记录".to_string())?;

        let raw_res = dictation::retranscribe_pcm_bytes(&self.inner, &pcm_bytes).await?;
        let raw_transcript = raw_res.text.trim().to_string();
        if raw_transcript.is_empty() {
            return Err("重新识别未检出有效语音内容".into());
        }

        let vocab_entries = self.inner.vocab.list().unwrap_or_default();
        let (after_terms, _) = apply_personal_term_corrections_to_text(
            &raw_transcript,
            &vocab_entries,
            existing.app_name.as_deref(),
            existing.app_bundle_id.as_deref(),
        );
        let rules = self.inner.correction_rules.list().unwrap_or_default();
        let corrected = crate::correction::apply_correction_rules(&after_terms, &rules);

        let pack_id = existing.style_pack.as_ref().map(|sp| sp.id.clone());
        let strategy = if pack_id.is_some() {
            crate::types::RepolishStrategy::OriginalStylePack
        } else {
            crate::types::RepolishStrategy::CurrentStylePack
        };
        let final_text = match self
            .repolish_with_style_pack(corrected.clone(), existing.mode, pack_id, strategy)
            .await
        {
            Ok(text) if !text.trim().is_empty() => text,
            _ => corrected,
        };

        let duration_ms = if raw_res.duration_ms > 0 {
            raw_res.duration_ms
        } else {
            wav_duration_ms
        };
        self.inner
            .history
            .update_recovered_transcript(&session_id, &raw_transcript, &final_text, duration_ms)
            .map_err(|e| e.to_string())
    }

    /// Chatterfly-inspired `✦` AI Command Track:
    /// - With `selected_text`: performs surgical selection rewrite with strict fact/number preservation + X-Ray diff.
    /// - Without `selected_text`: performs concise cursor-ready drafting/answering without markdown wrapper fluff.
    pub fn toggle_dictation_command_mode(&self) -> bool {
        let phase = self.inner.state.lock().phase;
        if !can_toggle_translation_for_phase(phase) {
            return self.inner.command_modifier_seen.load(Ordering::SeqCst);
        }
        let next = !self.inner.command_modifier_seen.load(Ordering::SeqCst);
        self.inner
            .command_modifier_seen
            .store(next, Ordering::SeqCst);
        refresh_active_capsule_snapshot(&self.inner);
        next
    }

    pub fn cli_toggle_ai_command(&self) {
        handle_action_hotkey_pressed(&self.inner, ActionHotkeyKind::AiCommand);
    }

    pub fn inspect_workspace_symbol_radar(&self) -> stype_lexicon::WorkspaceRadarInspection {
        let prefs = self.inner.prefs.get();
        let (detected_app, active_root, active_file, symbols) =
            collect_active_workspace_symbols_for_inner(&self.inner, None, None);
        stype_lexicon::WorkspaceRadarInspection {
            enabled: prefs.workspace_symbol_radar_enabled,
            detected_app,
            active_root: active_root.map(|p| p.to_string_lossy().to_string()),
            active_file: active_file.map(|p| p.to_string_lossy().to_string()),
            symbols,
            configured_roots: prefs.workspace_symbol_roots,
        }
    }

    pub fn test_phonetic_lexicon(
        &self,
        sample_text: String,
    ) -> crate::types::PhoneticLexiconTestResult {
        let prefs = self.inner.prefs.get();
        let vocab_entries = self.inner.vocab.list().unwrap_or_default();
        let mut hits = Vec::new();
        let (after_exact, exact_matches) = apply_personal_term_corrections_to_text(
            &sample_text,
            &vocab_entries,
            None,
            None,
        );
        for m in exact_matches {
            hits.push(crate::types::PhoneticLexiconHitWire {
                from: m.from,
                to: m.to,
                match_kind: "personalTerm".to_string(),
            });
        }
        let mut canonical: Vec<String> = vocab_entries
            .iter()
            .filter(|e| e.enabled && !e.phrase.trim().is_empty())
            .map(|e| e.phrase.clone())
            .collect();
        let dict_count = canonical.len();
        if prefs.workspace_symbol_radar_enabled {
            let (_, _, _, ws_syms) =
                collect_active_workspace_symbols_for_inner(&self.inner, None, None);
            for sym in ws_syms {
                if !canonical.iter().any(|c| c.eq_ignore_ascii_case(&sym)) {
                    canonical.push(sym);
                }
            }
        }
        let (final_out, phonetic_hits) = stype_lexicon::apply_phonetic_lexicon_pass_with_fuzzy(
            &after_exact,
            &canonical,
            prefs.phonetic_fuzzy_enabled,
        );
        for ph in phonetic_hits {
            hits.push(crate::types::PhoneticLexiconHitWire {
                from: ph.from,
                to: ph.to,
                match_kind: ph.match_kind,
            });
        }
        crate::types::PhoneticLexiconTestResult {
            input_text: sample_text,
            output_text: final_out,
            hits,
            dictionary_count: dict_count,
        }
    }

    pub async fn execute_inline_voice_command(
        &self,
        instruction: String,
        selected_text: Option<String>,
    ) -> Result<crate::types::InlineCommandExecutionResult, String> {
        let trimmed_inst = instruction.trim();
        if trimmed_inst.is_empty() {
            return Err("指令内容不能为空".into());
        }
        let prefs = self.inner.prefs.get();
        let front_app = capture_frontmost_app();
        let (app_name, bundle_id) = split_front_app_label(front_app.as_deref());
        let air_gap = stype_domain::evaluate_privacy_air_gap(
            &prefs.privacy_air_gap,
            app_name.as_deref(),
            bundle_id.as_deref(),
        );
        if air_gap.enforced && air_gap.block_cloud_llm {
            return Err("🔒 当前应用处于隐私气隙保护模式，已拦截云端 AI 指令请求".into());
        }

        let hotwords = enabled_phrases(&self.inner);
        let sel_clean = selected_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (mode_label, diff_base) = if let Some(sel) = sel_clean {
            ("selectionRewrite", Some(sel.to_string()))
        } else {
            ("cursorGenerate", None)
        };

        let output_text = execute_ai_command_text(
            trimmed_inst,
            sel_clean,
            None,
            &hotwords,
            prefs.chinese_script_preference,
            prefs.llm_thinking_enabled,
        )
        .await
        .map_err(|e| e.to_string())?;

        let diff_segments = match diff_base {
            Some(base) => stype_intent::compute_compact_diff(&base, &output_text),
            None => Vec::new(),
        };

        Ok(crate::types::InlineCommandExecutionResult {
            mode: mode_label.to_string(),
            output_text,
            diff_segments,
        })
    }

    pub fn preview_style_pack_runtime(
        &self,
        style_pack: &crate::types::StylePack,
    ) -> crate::types::StylePackRuntimeDiagnostics {
        let prefs = self.inner.prefs.get();
        let hotwords = enabled_phrases(&self.inner);
        let pack_prompt = crate::types::style_pack_runtime_prompt(style_pack);
        let single_turn = crate::polish::assemble_polish_system_prompt(
            &pack_prompt,
            &hotwords,
            &prefs.working_languages,
            prefs.chinese_script_preference,
            prefs.output_language_preference,
            None,
            false,
        );
        let multi_turn = crate::polish::assemble_polish_system_prompt(
            &pack_prompt,
            &hotwords,
            &prefs.working_languages,
            prefs.chinese_script_preference,
            prefs.output_language_preference,
            None,
            true,
        );
        crate::types::StylePackRuntimeDiagnostics {
            pack_id: style_pack.id.clone(),
            pack_name: style_pack.name.clone(),
            pack_prompt: pack_prompt.clone(),
            pack_prompt_chars: pack_prompt.chars().count(),
            context_premise: single_turn.context_premise.clone(),
            context_premise_chars: single_turn.context_premise.chars().count(),
            hotword_block: single_turn.hotword_block.clone(),
            hotword_block_chars: single_turn.hotword_block.chars().count(),
            history_instruction: multi_turn.history_instruction.clone(),
            history_instruction_chars: multi_turn.history_instruction.chars().count(),
            single_turn_prompt: single_turn.effective_system_prompt.clone(),
            single_turn_prompt_chars: single_turn.effective_system_prompt.chars().count(),
            multi_turn_prompt: multi_turn.effective_system_prompt.clone(),
            multi_turn_prompt_chars: multi_turn.effective_system_prompt.chars().count(),
            working_languages: prefs.working_languages,
            hotwords,
            context_window_minutes: prefs.polish_context_window_minutes,
            includes_context_premise: single_turn.includes_context_premise,
            includes_hotword_block: single_turn.includes_hotword_block,
            includes_history_instruction: multi_turn.includes_history_instruction,
            preview_omits_front_app: true,
        }
    }
}

fn raw_style_pack_uses_llm(pack: &crate::types::StylePack) -> bool {
    !(pack.kind == crate::types::StylePackKind::Builtin
        && pack.id == crate::types::BUILTIN_STYLE_PACK_RAW_ID
        && pack.prompt == crate::types::StyleSystemPrompts::default().raw
        && pack.app_profile_ids.is_empty()
        && pack
            .tone_instruction
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
        && pack
            .format_instruction
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty())
}

fn raw_mode_uses_llm(style_system_prompt: &str) -> bool {
    style_system_prompt != crate::types::StyleSystemPrompts::default().raw
}

const TRANSLATION_PENDING_GRACE: Duration = Duration::from_millis(1500);

fn reset_translation_modifier_for_new_session(inner: &Arc<Inner>) {
    inner
        .translation_modifier_seen
        .store(false, Ordering::SeqCst);
    let pending_at = inner.translation_modifier_pending_at.lock().take();
    if pending_at
        .map(|seen_at| seen_at.elapsed() <= TRANSLATION_PENDING_GRACE)
        .unwrap_or(false)
    {
        inner
            .translation_modifier_seen
            .store(true, Ordering::SeqCst);
        log::info!("[coord] translation modifier carried into new session");
    }
}

fn can_toggle_translation_for_phase(phase: SessionPhase) -> bool {
    matches!(
        phase,
        SessionPhase::Starting | SessionPhase::Listening | SessionPhase::Processing
    )
}

fn set_translation_modifier_seen(inner: &Arc<Inner>) {
    let phase = inner.state.lock().phase;
    if can_toggle_translation_for_phase(phase) {
        inner
            .translation_modifier_seen
            .store(true, Ordering::SeqCst);
        *inner.translation_modifier_pending_at.lock() = None;
        log::info!("[coord] translation modifier seen during {phase:?}");
    } else if phase == SessionPhase::Idle
        && !inner
            .prefs
            .get()
            .translation_target_language
            .trim()
            .is_empty()
    {
        *inner.translation_modifier_pending_at.lock() = Some(Instant::now());
        log::debug!("[coord] translation modifier pending before next session");
    }
}

fn toggle_translation_modifier_seen(inner: &Arc<Inner>) {
    let phase = inner.state.lock().phase;
    if can_toggle_translation_for_phase(phase) {
        let next = !inner.translation_modifier_seen.load(Ordering::SeqCst);
        inner
            .translation_modifier_seen
            .store(next, Ordering::SeqCst);
        *inner.translation_modifier_pending_at.lock() = None;
        log::info!("[coord] translation modifier toggled during {phase:?}: active={next}");
    } else if phase == SessionPhase::Idle
        && !inner
            .prefs
            .get()
            .translation_target_language
            .trim()
            .is_empty()
    {
        let mut pending_at = inner.translation_modifier_pending_at.lock();
        let pending_is_fresh = pending_at
            .as_ref()
            .map(|seen_at| seen_at.elapsed() <= TRANSLATION_PENDING_GRACE)
            .unwrap_or(false);
        if pending_is_fresh {
            *pending_at = None;
            log::debug!("[coord] translation modifier pending cancelled before next session");
        } else {
            *pending_at = Some(Instant::now());
            log::debug!("[coord] translation modifier pending before next session");
        }
    }
}

async fn handle_translation_hotkey_pressed_edge(inner: &Arc<Inner>) {
    let phase = inner.state.lock().phase;
    let mode = inner.prefs.get().hotkey.mode;
    let launched_by_translation = inner
        .translation_hotkey_session_active
        .load(Ordering::SeqCst);

    if phase == SessionPhase::Idle {
        if inner
            .prefs
            .get()
            .translation_target_language
            .trim()
            .is_empty()
        {
            emit_capsule(
                inner,
                CapsuleState::Error,
                0.0,
                0,
                Some("请先在翻译设置中选择目标语言".to_string()),
                None,
            );
            schedule_capsule_idle(inner, 1500);
            return;
        }
        inner
            .translation_hotkey_session_active
            .store(true, Ordering::SeqCst);
        handle_pressed_edge_routed(inner, false).await;
        set_translation_modifier_seen(inner);
        return;
    }

    if launched_by_translation {
        handle_pressed_edge_routed(inner, false).await;
        if matches!(mode, HotkeyMode::Toggle | HotkeyMode::TapOrHold)
            && matches!(phase, SessionPhase::Starting | SessionPhase::Listening)
        {
            inner
                .translation_hotkey_session_active
                .store(false, Ordering::SeqCst);
        }
        set_translation_modifier_seen(inner);
        return;
    }

    // 兼容旧行为：普通听写已在进行时，翻译快捷键只给本次会话打翻译标记，
    // 不抢主听写热键的停止/释放语义。
    set_translation_modifier_seen(inner);
}

async fn handle_translation_hotkey_released_edge(inner: &Arc<Inner>) {
    if !inner
        .translation_hotkey_session_active
        .load(Ordering::SeqCst)
    {
        return;
    }
    let mode = inner.prefs.get().hotkey.mode;
    handle_released_edge(inner).await;
    if matches!(mode, HotkeyMode::Hold | HotkeyMode::TapOrHold) {
        inner
            .translation_hotkey_session_active
            .store(false, Ordering::SeqCst);
    }
}

fn hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<HotkeyEvent>) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        let inner_cloned = Arc::clone(&inner);
        match evt {
            HotkeyEvent::Pressed => {
                async_runtime::spawn(async move { handle_pressed_edge(&inner_cloned).await });
            }
            HotkeyEvent::Released => {
                async_runtime::spawn(async move { handle_released_edge(&inner_cloned).await });
            }
            HotkeyEvent::Cancelled => {
                cancel_session(&inner_cloned);
            }
            HotkeyEvent::TranslationModifierPressed => {
                let translation_hotkey = inner_cloned.prefs.get().translation_hotkey;
                if is_builtin_translation_shift(&translation_hotkey)
                    || crate::shortcut_binding::legacy_modifier_trigger(&translation_hotkey)
                        .is_some()
                {
                    toggle_translation_modifier_seen(&inner_cloned);
                    refresh_active_capsule_snapshot(&inner_cloned);
                }
            }
            HotkeyEvent::QaShortcutPressed => {
                async_runtime::spawn(async move { handle_qa_hotkey_pressed(&inner_cloned).await });
            }
        }
    }
}

fn reset_shortcut_held_state(inner: &Arc<Inner>) {
    inner.hotkey_trigger_held.store(false, Ordering::SeqCst);
    inner
        .translation_hotkey_session_active
        .store(false, Ordering::SeqCst);
    if let Some(monitor) = inner.hotkey.lock().as_ref() {
        monitor.reset_held_state();
    }
    let prefs = inner.prefs.get();
    if let Some(binding) = prefs.qa_hotkey.as_ref() {
        if crate::shortcut_binding::legacy_modifier_trigger(binding).is_none() {
            if let Some(monitor) = inner.qa_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding.clone()) {
                    log::warn!("[coord] reset QA hotkey latch failed: {e}");
                }
            }
        }
    }
    if !is_builtin_translation_shift(&prefs.translation_hotkey)
        && crate::shortcut_binding::legacy_modifier_trigger(&prefs.translation_hotkey).is_none()
    {
        if let Some(monitor) = inner.translation_hotkey.lock().as_ref() {
            if let Err(e) = monitor.update_binding(prefs.translation_hotkey.clone()) {
                log::warn!("[coord] reset translation hotkey latch failed: {e}");
            }
        }
    }
    if !is_modifier_only_shortcut(&prefs.switch_style_hotkey) {
        if let Some(monitor) = inner.switch_style_hotkey.lock().as_ref() {
            if let Err(e) = monitor.update_binding(prefs.switch_style_hotkey.clone()) {
                log::warn!("[coord] reset switch-style hotkey latch failed: {e}");
            }
        }
    }
    if !is_modifier_only_shortcut(&prefs.open_app_hotkey) {
        if let Some(monitor) = inner.open_app_hotkey.lock().as_ref() {
            if let Err(e) = monitor.update_binding(prefs.open_app_hotkey.clone()) {
                log::warn!("[coord] reset open-app hotkey latch failed: {e}");
            }
        }
    }
}

async fn handle_window_hotkey_event(
    inner: &Arc<Inner>,
    event_type: String,
    key: String,
    code: String,
    repeat: bool,
) -> Result<(), String> {
    if inner.shortcut_recording_active.load(Ordering::SeqCst) {
        return Ok(());
    }
    if event_type == "keydown" && key == "Escape" {
        // Esc 路由（issue #161）：QA 浮窗可见时优先取消 QA（不动 dictation）；
        // 否则走 dictation 取消通路。之前无条件 cancel_session 导致 QA 浮窗
        // 按 Esc 杀的是 dictation 而 QA 流还在烧 token。
        let qa_active = {
            let st = inner.qa_state.lock();
            st.panel_visible || st.phase != QaPhase::Idle
        };
        if qa_active {
            close_qa_panel(inner);
        } else {
            cancel_session(inner);
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (inner, event_type, key, code, repeat);
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        if !window_hotkey_fallback_enabled() {
            if event_type == "keydown" && !repeat {
                log::info!(
                    "[window-hotkey] ignored because Windows lifecycle owner is the low-level hook"
                );
            }
            return Ok(());
        }

        let Some(trigger) =
            crate::shortcut_binding::legacy_modifier_trigger(&inner.prefs.get().dictation_hotkey)
        else {
            return Ok(());
        };
        if !window_key_matches_trigger(trigger, &key, &code) {
            return Ok(());
        }

        match event_type.as_str() {
            "keydown" => {
                if repeat {
                    return Ok(());
                }
                log::info!(
                    "[window-hotkey] pressed trigger={trigger:?} code={code} repeat={repeat}"
                );
                handle_pressed_edge(inner).await;
            }
            "keyup" => {
                log::info!("[window-hotkey] released trigger={trigger:?} code={code}");
                handle_released_edge(inner).await;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(any(target_os = "windows", test))]
fn window_hotkey_fallback_enabled() -> bool {
    crate::types::HotkeyCapability::current().explicit_fallback_available
}

#[cfg(any(target_os = "windows", test))]
fn window_key_matches_trigger(trigger: crate::types::HotkeyTrigger, key: &str, code: &str) -> bool {
    use crate::types::HotkeyTrigger;

    match trigger {
        HotkeyTrigger::RightControl => key == "Control" && code == "ControlRight",
        HotkeyTrigger::LeftControl => key == "Control" && code == "ControlLeft",
        HotkeyTrigger::RightOption | HotkeyTrigger::RightAlt => {
            (key == "Alt" || key == "AltGraph") && code == "AltRight"
        }
        HotkeyTrigger::LeftOption => (key == "Alt" || key == "AltGraph") && code == "AltLeft",
        HotkeyTrigger::RightCommand => key == "Meta" && code == "MetaRight",
        HotkeyTrigger::Fn => key == "Control" && code == "ControlRight",
        HotkeyTrigger::MouseMiddle | HotkeyTrigger::MouseBack | HotkeyTrigger::MouseForward => false,
        // Custom 走 global-hotkey crate，不走 window hotkey fallback
        HotkeyTrigger::Custom => false,
    }
}

// ─────────────────────────── session lifecycle ───────────────────────────

/// QA 录音 runtime error 监听器。镜像 `spawn_recorder_error_monitor` 的语义但走 QA
/// 收尾路径（`finish_qa_with_error` 替代 `abort_recording_with_error`）。
/// 用 qa_state.session_id 守卫 stale 事件。详见 issue #168。
fn spawn_qa_recorder_error_monitor(inner: &Arc<Inner>, rx: mpsc::Receiver<RecorderError>) {
    let captured_session_id = inner.qa_state.lock().session_id;
    let inner = Arc::clone(inner);
    std::thread::Builder::new()
        .name("openless-qa-recorder-error-monitor".into())
        .spawn(move || {
            if let Ok(err) = rx.recv() {
                let current_session_id = inner.qa_state.lock().session_id;
                if captured_session_id != current_session_id {
                    log::warn!(
                        "[coord] QA recorder error from stale session {} dropped (current={}, err={})",
                        captured_session_id,
                        current_session_id,
                        err
                    );
                    return;
                }
                log::error!("[coord] QA recorder runtime error: {err}");
                finish_qa_with_error(&inner, format!("录音设备异常: {err}"));
            }
        })
        .ok();
}

fn spawn_assistant_recorder_error_monitor(inner: &Arc<Inner>, rx: mpsc::Receiver<RecorderError>) {
    let captured_session_id = inner.assistant_state.lock().session_id;
    let inner = Arc::clone(inner);
    std::thread::Builder::new()
        .name("openless-assistant-recorder-error-monitor".into())
        .spawn(move || {
            if let Ok(err) = rx.recv() {
                let current_session_id = inner.assistant_state.lock().session_id;
                if captured_session_id != current_session_id {
                    log::warn!(
                        "[assistant] recorder error from stale session {} dropped (current={}, err={})",
                        captured_session_id,
                        current_session_id,
                        err
                    );
                    return;
                }
                log::error!("[assistant] recorder runtime error: {err}");
                finish_assistant_with_error(&inner, format!("录音设备异常: {err}"));
            }
        })
        .ok();
}

#[cfg(target_os = "windows")]
fn store_prepared_windows_ime_session(
    slots: &mut Vec<PreparedWindowsImeSessionSlot>,
    session_id: SessionId,
    prepared: PreparedWindowsImeSession,
) {
    slots.retain(|slot| slot.session_id != session_id);
    slots.push(PreparedWindowsImeSessionSlot {
        session_id,
        prepared,
    });
}

#[cfg(target_os = "windows")]
fn take_matching_prepared_windows_ime_session(
    slots: &mut Vec<PreparedWindowsImeSessionSlot>,
    session_id: SessionId,
) -> Option<PreparedWindowsImeSession> {
    let index = slots
        .iter()
        .position(|slot| slot.session_id == session_id)?;
    Some(slots.remove(index).prepared)
}

#[cfg(target_os = "windows")]
fn take_current_prepared_windows_ime_session_for_restore(
    slots: &mut Vec<PreparedWindowsImeSessionSlot>,
    session_id: SessionId,
    current_session_id: SessionId,
) -> Option<PreparedWindowsImeSession> {
    let prepared = take_matching_prepared_windows_ime_session(slots, session_id)?;
    if current_session_id == session_id {
        Some(prepared)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn restore_prepared_windows_ime_session(inner: &Arc<Inner>, session_id: SessionId) {
    let state = inner.state.lock();
    let prepared = {
        let mut slot = inner.prepared_windows_ime_session.lock();
        take_current_prepared_windows_ime_session_for_restore(
            &mut slot,
            session_id,
            state.session_id,
        )
    };
    if let Some(prepared) = prepared {
        inner.windows_ime.restore_session(prepared);
    }
}

#[cfg(not(target_os = "windows"))]
fn restore_prepared_windows_ime_session(_inner: &Arc<Inner>, _session_id: SessionId) {}

#[cfg(target_os = "windows")]
async fn insert_with_windows_ime_first(
    inner: &Arc<Inner>,
    session_id: SessionId,
    polished: &str,
    restore_clipboard: bool,
    allow_non_tsf_insertion_fallback: bool,
    paste_shortcut: PasteShortcut,
    ime_target: Option<ImeSubmitTarget>,
) -> InsertStatus {
    let prepared = {
        let mut slot = inner.prepared_windows_ime_session.lock();
        take_matching_prepared_windows_ime_session(&mut slot, session_id)
    };
    let Some(prepared) = prepared else {
        log::warn!("[windows-ime] no prepared TSF session for this dictation");
        if should_try_non_tsf_insertion_fallback(
            allow_non_tsf_insertion_fallback,
            InsertStatus::Failed,
        ) {
            return insert_via_non_tsf_fallback(inner, polished, restore_clipboard, paste_shortcut);
        }
        log::warn!("[windows-ime] non-TSF insertion fallback is disabled; failing insert");
        return InsertStatus::Failed;
    };

    let request = crate::windows_ime_ipc::ImeSubmitRequest {
        session_id: Uuid::new_v4().to_string(),
        text: polished.to_string(),
        created_at: Utc::now().to_rfc3339(),
        target: ime_target,
    };

    let ime_status = match inner.windows_ime.submit_prepared(&prepared, request).await {
        Ok(status) => status,
        Err(error) => {
            log::warn!("[windows-ime] TSF submit failed: {error}");
            InsertStatus::Failed
        }
    };
    inner.windows_ime.restore_session(prepared);

    if ime_status == InsertStatus::Inserted {
        ime_status
    } else if should_try_non_tsf_insertion_fallback(allow_non_tsf_insertion_fallback, ime_status) {
        insert_via_non_tsf_fallback(inner, polished, restore_clipboard, paste_shortcut)
    } else {
        log::warn!("[windows-ime] TSF did not insert; non-TSF insertion fallback is disabled");
        InsertStatus::Failed
    }
}

#[cfg(target_os = "windows")]
fn should_try_non_tsf_insertion_fallback(
    allow_non_tsf_insertion_fallback: bool,
    ime_status: InsertStatus,
) -> bool {
    allow_non_tsf_insertion_fallback && ime_status != InsertStatus::Inserted
}

#[cfg(target_os = "windows")]
fn insert_via_non_tsf_fallback(
    inner: &Arc<Inner>,
    polished: &str,
    restore_clipboard: bool,
    paste_shortcut: PasteShortcut,
) -> InsertStatus {
    if inner.inserter.insert_via_unicode_keystrokes(polished) == InsertStatus::Inserted {
        log::info!("[windows-ime] TSF unavailable; inserted via Unicode SendInput");
        InsertStatus::Inserted
    } else {
        inner
            .inserter
            .insert_via_clipboard_fallback(polished, restore_clipboard, paste_shortcut)
    }
}

// ─────────────────────────── helpers ───────────────────────────

#[cfg(any(debug_assertions, test))]
fn hotkey_injection_dry_run_enabled() -> bool {
    std::env::var_os("OPENLESS_HOTKEY_INJECTION_DRY_RUN").is_some()
}

#[cfg(any(debug_assertions, test))]
fn debug_transcript_override_text() -> Option<String> {
    let path = std::env::var_os("OPENLESS_DEBUG_TRANSCRIPT_FILE")?;
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn ensure_microphone_permission(_inner: &Arc<Inner>) -> Result<(), String> {
    use crate::permissions::{self, PermissionStatus};

    #[cfg(target_os = "windows")]
    {
        if permissions::windows_microphone_access_explicitly_denied() {
            return Err("需要麦克风权限，当前状态: Denied".to_string());
        }
        return Ok(());
    }

    let status = permissions::check_microphone();
    if matches!(
        status,
        PermissionStatus::Granted | PermissionStatus::NotApplicable
    ) {
        return Ok(());
    }

    // 听写路径不抢前台焦点：缺 mic 权限时直接请求系统授权，不再先 show_main_window。
    // 用户在设置页手动点“请求权限”仍走 request_microphone_from_foreground，那是显式操作。
    // 这里若系统不弹框，后续会通过 capsule error 引导用户主动去权限页处理。详见 #166。
    let requested = permissions::request_microphone();
    if matches!(
        requested,
        PermissionStatus::Granted | PermissionStatus::NotApplicable
    ) {
        Ok(())
    } else {
        Err(format!("需要麦克风权限，当前状态: {requested:?}"))
    }
}

fn ensure_asr_credentials() -> Result<(), String> {
    let active_asr = CredentialsVault::get_active_asr();

    // 本地 Qwen3-ASR 没有"凭据"概念，但需要：(a) macOS 平台 (b) 模型已下载。
    if crate::asr::local::is_local_qwen3(&active_asr) {
        #[cfg(not(target_os = "macos"))]
        {
            return Err("本地 ASR 当前仅支持 macOS（Windows 见 issue #256）".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            return ensure_local_qwen3_model_ready();
        }
    }

    if crate::asr::local::foundry::is_foundry_local_whisper(&active_asr) {
        #[cfg(not(target_os = "windows"))]
        {
            return Err("Foundry Local Whisper 当前仅支持 Windows".to_string());
        }
        #[cfg(target_os = "windows")]
        {
            return Ok(());
        }
    }

    if is_whisper_compatible_provider(&active_asr) || is_bailian_provider(&active_asr) {
        let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
            .ok()
            .flatten()
            .unwrap_or_default();
        if api_key.trim().is_empty() {
            return Err("请先在设置中填写 ASR 服务商 API Key".to_string());
        }
        return Ok(());
    }

    let creds = read_volc_credentials();
    if !creds.is_configured() {
        Err("请先在设置中填写火山引擎 ASR API Key（新版控制台）或 App Key + Access Key（旧版控制台）".to_string())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::dictation::abort_recording_with_error;
    use super::*;
    use crate::types::{
        builtin_style_pack_for_mode, builtin_style_packs, default_scene_recognition_rules,
        HotkeyMode, HotkeyTrigger, PolishMode, SceneRecognitionPrefs,
        BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID,
    };
    use once_cell::sync::Lazy;

    static ENV_LOCK: Lazy<tokio::sync::Mutex<()>> = Lazy::new(|| tokio::sync::Mutex::new(()));

    fn session_id(n: u128) -> SessionId {
        Uuid::from_u128(n)
    }

    #[test]
    fn scene_recognition_hotkey_toggles_auto_and_off() {
        assert_eq!(
            scene_recognition_hotkey_target_mode(SceneRecognitionMode::Off),
            SceneRecognitionMode::Auto
        );
        assert_eq!(
            scene_recognition_hotkey_target_mode(SceneRecognitionMode::Suggest),
            SceneRecognitionMode::Auto
        );
        assert_eq!(
            scene_recognition_hotkey_target_mode(SceneRecognitionMode::Auto),
            SceneRecognitionMode::Off
        );
    }

    #[test]
    fn pending_snippet_fallback_auto_route_selects_expert_without_persisting_base() {
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: default_scene_recognition_rules(),
            use_window_title: false,
        };
        let base_pack = builtin_style_pack_for_mode(PolishMode::Raw);
        let enabled_packs = builtin_style_packs();
        let route = crate::scene_recognition::route_scene_recognition(
            crate::scene_recognition::SceneRecognitionInput {
                prefs: &prefs,
                base_style_pack_id: &base_pack.id,
                raw_text: "这个常用片段不需要了，帮我实现接口并写测试方式和验收标准",
                front_app: Some("Codex (com.todesktop.codex)"),
                app_profile_id: Some("coding"),
                enabled_packs: &enabled_packs,
            },
        )
        .expect("coding expert should be routed after snippet fallback");

        let selected = pending_snippet_selected_pack(&base_pack, &enabled_packs, Some(&route));

        assert!(route.applied);
        assert_eq!(selected.id, BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID);
        assert_eq!(
            base_pack.id,
            crate::types::BUILTIN_STYLE_PACK_RAW_ID,
            "fallback routing must not mutate the user's persisted base pack"
        );
    }

    #[test]
    fn pending_snippet_fallback_suggest_route_does_not_force_expert_pack() {
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Suggest,
            rules: default_scene_recognition_rules(),
            use_window_title: false,
        };
        let base_pack = builtin_style_pack_for_mode(PolishMode::Light);
        let enabled_packs = builtin_style_packs();
        let route = crate::scene_recognition::route_scene_recognition(
            crate::scene_recognition::SceneRecognitionInput {
                prefs: &prefs,
                base_style_pack_id: &base_pack.id,
                raw_text: "帮我排查这个工程里的触发逻辑和测试方式",
                front_app: Some("Codex (com.todesktop.codex)"),
                app_profile_id: Some("coding"),
                enabled_packs: &enabled_packs,
            },
        )
        .expect("coding expert should be suggested after snippet fallback");

        let selected = pending_snippet_selected_pack(&base_pack, &enabled_packs, Some(&route));

        assert!(route.suggested);
        assert!(!route.applied);
        assert_eq!(
            selected.id, base_pack.id,
            "suggest mode may notify the user but must not auto-switch packs"
        );
    }

    #[test]
    fn pending_snippet_fallback_uses_original_app_context_for_rewrite_and_personal_terms() {
        let source = DictationSession {
            id: "source".into(),
            created_at: "2026-07-04T00:00:00Z".into(),
            raw_transcript: "帮我继续自动识别".into(),
            final_text: "帮我继续自动识别".into(),
            mode: PolishMode::Raw,
            app_bundle_id: Some("com.todesktop.codex".into()),
            app_name: Some("Codex".into()),
            window_title: None,
            app_profile_id: Some("coding".into()),
            app_profile_label: Some("编程".into()),
            insert_status: InsertStatus::Inserted,
            error_code: None,
            duration_ms: Some(1200),
            dictionary_entry_count: None,
            latency: None,
            style_pack: None,
            style_pack_format_validation: None,
            context_usage: ContextUsageSnapshot::default(),
            context_evidence: ContextEvidenceSnapshot::default(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        };

        assert_eq!(
            source_front_app_label(&source),
            Some("Codex (com.todesktop.codex)".into())
        );
        assert_eq!(
            source_recorded_app_context(&source),
            Some((Some("Codex".into()), Some("com.todesktop.codex".into()))),
            "personal-term correction must keep the original target app scope after snippet fallback"
        );
    }

    #[test]
    fn scene_recognition_asr_guidance_adds_expert_route_terms_without_llm() {
        let prefs = crate::types::SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: crate::types::default_scene_recognition_rules(),
            use_window_title: false,
        };
        let packs = crate::types::builtin_style_packs();
        let mut phrases = vec!["Codex".to_string()];

        append_scene_recognition_asr_guidance_from_prefs(&prefs, &packs, &mut phrases);

        assert!(phrases.iter().any(|phrase| phrase == "Codex"));
        assert!(phrases.iter().any(|phrase| phrase == "逻辑架构"));
        assert!(phrases.iter().any(|phrase| phrase == "运镜"));
        assert!(phrases.iter().any(|phrase| phrase == "产品需求"));
        assert!(phrases.iter().any(|phrase| phrase == "拍摄"));
        assert!(phrases.iter().any(|phrase| phrase == "不要跪舔"));
        assert!(phrases.len() <= SCENE_ASR_GUIDANCE_LIMIT);
    }

    #[test]
    fn scene_recognition_asr_guidance_stays_off_when_global_off() {
        let prefs = crate::types::SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Off,
            rules: crate::types::default_scene_recognition_rules(),
            use_window_title: false,
        };
        let packs = crate::types::builtin_style_packs();
        let mut phrases = vec!["用户词".to_string()];

        append_scene_recognition_asr_guidance_from_prefs(&prefs, &packs, &mut phrases);

        assert_eq!(phrases, vec!["用户词".to_string()]);
    }

    #[tokio::test]
    async fn hotkey_injection_gate_logs_pressed_and_cancels() {
        let _ = env_logger::builder()
            .filter_level(log::LevelFilter::Info)
            .is_test(false)
            .try_init();
        let _guard = ENV_LOCK.lock().await;
        std::env::set_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN", "1");

        let coordinator = Coordinator::new();
        coordinator.inject_hotkey_click_for_dev().await.unwrap();

        assert_eq!(coordinator.inner.state.lock().phase, SessionPhase::Idle);
        std::env::remove_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN");
    }

    #[tokio::test]
    async fn begin_session_dry_run_enters_listening_and_clears_stale_edges() {
        let _guard = ENV_LOCK.lock().await;
        std::env::set_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN", "1");

        let coordinator = Coordinator::new();
        let old_session_id = coordinator.inner.state.lock().session_id;
        {
            let mut state = coordinator.inner.state.lock();
            state.pending_stop = true;
            state.cancelled = true;
        }

        coordinator.start_dictation().await.unwrap();

        let state = coordinator.inner.state.lock();
        assert_eq!(state.phase, SessionPhase::Listening);
        assert!(!state.pending_stop);
        assert!(!state.cancelled);
        assert_ne!(state.session_id, old_session_id);

        std::env::remove_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN");
    }

    #[tokio::test]
    async fn begin_session_ignores_non_idle_phase() {
        let _guard = ENV_LOCK.lock().await;
        std::env::set_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN", "1");

        let coordinator = Coordinator::new();
        let old_session_id = {
            let mut state = coordinator.inner.state.lock();
            state.phase = SessionPhase::Processing;
            state.session_id = session_id(99);
            state.session_id
        };

        coordinator.start_dictation().await.unwrap();

        let state = coordinator.inner.state.lock();
        assert_eq!(state.phase, SessionPhase::Processing);
        assert_eq!(state.session_id, old_session_id);

        std::env::remove_var("OPENLESS_HOTKEY_INJECTION_DRY_RUN");
    }

    #[test]
    fn window_key_matcher_mirrors_windows_trigger_aliases() {
        let cases = [
            (HotkeyTrigger::RightControl, "Control", "ControlRight"),
            (HotkeyTrigger::LeftControl, "Control", "ControlLeft"),
            (HotkeyTrigger::RightOption, "Alt", "AltRight"),
            (HotkeyTrigger::RightAlt, "AltGraph", "AltRight"),
            (HotkeyTrigger::RightCommand, "Meta", "MetaRight"),
            (HotkeyTrigger::LeftOption, "Alt", "AltLeft"),
            // Mirrors Windows trigger_to_vk_code aliases.
            (HotkeyTrigger::Fn, "Control", "ControlRight"),
        ];
        for (trigger, key, code) in cases {
            assert!(
                window_key_matches_trigger(trigger, key, code),
                "{trigger:?} should match {key}/{code}"
            );
        }

        assert!(!window_key_matches_trigger(
            HotkeyTrigger::RightControl,
            "Control",
            "ControlLeft"
        ));
        assert!(!window_key_matches_trigger(
            HotkeyTrigger::LeftOption,
            "Alt",
            "AltRight"
        ));
        assert!(!window_key_matches_trigger(HotkeyTrigger::Fn, "Fn", "Fn"));
    }

    #[test]
    fn foundry_local_provider_is_keyless_and_not_whisper_compatible() {
        #[cfg(target_os = "windows")]
        assert!(is_keyless_local_asr_provider(
            crate::asr::local::foundry::PROVIDER_ID
        ));
        #[cfg(not(target_os = "windows"))]
        assert!(!is_keyless_local_asr_provider(
            crate::asr::local::foundry::PROVIDER_ID
        ));
        assert!(!is_whisper_compatible_provider(
            crate::asr::local::foundry::PROVIDER_ID
        ));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn coordinator_shares_app_foundry_runtime() {
        let runtime = Arc::new(crate::asr::local::FoundryLocalRuntime::new());
        let coordinator = Coordinator::new_with_foundry_runtime(Arc::clone(&runtime));

        assert!(Arc::ptr_eq(
            &runtime,
            &coordinator.inner.foundry_local_runtime
        ));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn foundry_transcribe_skips_global_timeout_for_first_run_provisioning() {
        let provider = Arc::new(crate::asr::local::FoundryLocalWhisperAsr::new(
            Arc::new(crate::asr::local::FoundryLocalRuntime::new()),
            crate::asr::local::foundry::DEFAULT_MODEL_ALIAS.to_string(),
            "auto".to_string(),
            None,
        ));
        let active_asr = ActiveAsr::FoundryLocalWhisper(provider);

        assert!(!asr_transcribe_uses_global_timeout(&active_asr));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn foundry_audio_transcribe_timeout_is_separate_from_prepare() {
        let timeout = foundry_audio_transcribe_timeout_duration();

        assert_eq!(
            timeout,
            std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS)
        );
    }

    #[test]
    fn local_qwen_timeout_floors_at_global_timeout_for_short_audio() {
        // 5s 录音：5 × 0.6 = 3, +10 = 13, max(15) = 15。短录音保留 15s 兜底。
        assert_eq!(
            local_qwen_transcribe_timeout(5.0),
            std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS)
        );
    }

    #[test]
    fn local_qwen_timeout_scales_with_audio_duration() {
        // 60s 录音：60 × 0.6 = 36, +10 = 46s。覆盖 RTF ≈ 0.5 的边界。
        assert_eq!(
            local_qwen_transcribe_timeout(60.0),
            std::time::Duration::from_secs(46)
        );
    }

    #[test]
    fn local_qwen_timeout_ceils_partial_seconds() {
        // 10.1s 录音：10.1 × 0.6 = 6.06, ceil = 7, +10 = 17, max(15) = 17。
        assert_eq!(
            local_qwen_transcribe_timeout(10.1),
            std::time::Duration::from_secs(17)
        );
    }

    #[test]
    fn local_qwen_timeout_handles_zero_duration() {
        // 0 时长（空 buffer 边界）：0 × 0.6 = 0, +10 = 10, max(15) = 15。
        assert_eq!(
            local_qwen_transcribe_timeout(0.0),
            std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn foundry_release_uses_foundry_keep_loaded_preference() {
        let runtime = Arc::new(crate::asr::local::FoundryLocalRuntime::new());
        let coordinator = Coordinator::new_with_foundry_runtime(runtime);
        let mut prefs = coordinator.inner.prefs.get();
        prefs.local_asr_keep_loaded_secs = 3;
        prefs.foundry_local_asr_keep_loaded_secs = 7;
        coordinator.inner.prefs.set(prefs).unwrap();

        assert_eq!(foundry_local_asr_release_keep_secs(&coordinator.inner), 7);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn foundry_release_guard_rejects_stale_session() {
        let runtime = Arc::new(crate::asr::local::FoundryLocalRuntime::new());
        let coordinator = Coordinator::new_with_foundry_runtime(runtime);
        let old_session_id = coordinator.inner.state.lock().session_id;

        assert!(foundry_release_session_is_current(
            &coordinator.inner,
            old_session_id
        ));

        coordinator.inner.state.lock().session_id = new_session_id();

        assert!(!foundry_release_session_is_current(
            &coordinator.inner,
            old_session_id
        ));
    }

    #[test]
    fn resolve_ark_endpoint_rejects_blank_key_without_custom_endpoint() {
        assert_eq!(
            resolve_ark_endpoint_with_policy("", None)
                .unwrap_err()
                .to_string(),
            "API Key 为空"
        );
    }

    #[test]
    fn resolve_ark_endpoint_allows_blank_key_with_custom_endpoint() {
        let endpoint = resolve_ark_endpoint_with_policy(
            "",
            Some("https://example.com/v1/chat/completions".to_string()),
        )
        .unwrap();
        assert_eq!(endpoint, "https://example.com/v1/chat/completions");
    }

    #[test]
    fn qa_rewrite_preview_prompt_is_used_for_first_turn_selection_rewrite() {
        // Stype v0.2 的目标：选中文本后说“帮我润色”，应该得到可替换正文预览，
        // 而不是普通问答式解释。
        let content = compose_qa_user_content(
            true,
            "这个方案有点乱，需要重新说一下",
            "",
            "帮我润色得更正式",
        );

        assert!(content.contains("# 选区原文"));
        assert!(content.contains("# 语音改写指令"));
        assert!(content.contains("# 输出要求"));
        assert!(content.contains("只输出可以替换选区的正文"));
        assert!(content.contains("不要自动写入目标应用"));
        assert!(!content.contains("# 我的问题"));
    }

    #[test]
    fn qa_rewrite_preview_keeps_plain_question_flow_for_explain_intent() {
        // 普通“解释/总结/指出问题”仍应保持划词追问语义，避免把所有选区问题都误判为改写。
        let content = compose_qa_user_content(true, "Rust 的所有权说明", "", "帮我解释这段");

        assert!(content.contains("# 选区原文"));
        assert!(content.contains("# 我的问题"));
        assert!(content.contains("帮我解释这段"));
        assert!(!content.contains("# 语音改写指令"));
    }

    #[test]
    fn qa_rewrite_preview_requires_first_turn_selection() {
        // 没有选区或多轮追问时不要强行切换为改写预览；这些路径沿用原 QA 对话上下文。
        assert_eq!(
            compose_qa_user_content(true, "", "", "帮我改写一下"),
            "帮我改写一下"
        );
        assert_eq!(
            compose_qa_user_content(false, "已有上文选区", "", "帮我改写一下"),
            "帮我改写一下"
        );
    }

    #[test]
    fn qa_rewrite_preview_detection_is_narrow() {
        assert!(qa_should_preview_rewrite(
            true,
            "这段要更短",
            "帮我改写一下"
        ));
        assert!(qa_should_preview_rewrite(
            true,
            "This is too long",
            "make it shorter"
        ));
        assert!(!qa_should_preview_rewrite(true, "", "帮我改写一下"));
        assert!(!qa_should_preview_rewrite(
            false,
            "已有选区",
            "帮我改写一下"
        ));
        assert!(!qa_should_preview_rewrite(true, "已有选区", "帮我解释一下"));
    }

    #[test]
    fn qa_rewrite_intent_accepts_english_voice_commands() {
        assert!(qa_question_requests_rewrite("make it more concise"));
        assert!(qa_question_requests_rewrite(
            "Rewrite this in a warmer tone"
        ));
        assert!(!qa_question_requests_rewrite("what does this mean?"));
    }

    #[test]
    fn qa_text_question_clears_stale_stream_cancel_flag() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .qa_stream_cancelled
            .store(true, Ordering::SeqCst);
        {
            let mut state = coordinator.inner.qa_state.lock();
            state.phase = QaPhase::Idle;
            state.cancelled = true;
        }

        begin_qa_text_question_state(&coordinator.inner).unwrap();

        assert_eq!(coordinator.inner.qa_state.lock().phase, QaPhase::Processing);
        assert!(
            !coordinator.inner.qa_state.lock().cancelled,
            "新的文字 QA 回合不能继承上一轮取消状态"
        );
        assert!(
            !coordinator.inner.qa_stream_cancelled.load(Ordering::SeqCst),
            "一键即答/文字提问必须清掉上一轮关闭浮窗留下的 SSE cancel flag"
        );
    }

    #[test]
    fn selection_matches_rewrite_preview_requires_same_trimmed_text() {
        assert!(selection_matches_rewrite_preview(
            Some("  原来的选区  "),
            "原来的选区"
        ));
        assert!(!selection_matches_rewrite_preview(
            Some("用户已经改了选区"),
            "原来的选区"
        ));
        assert!(!selection_matches_rewrite_preview(None, "原来的选区"));
    }

    #[test]
    fn deferred_asr_bridge_flushes_startup_audio_before_live_chunks() {
        #[derive(Default)]
        struct RecordingConsumer {
            bytes: Mutex<Vec<u8>>,
        }

        impl crate::asr::AudioConsumer for RecordingConsumer {
            fn consume_pcm_chunk(&self, pcm: &[u8]) {
                self.bytes.lock().extend_from_slice(pcm);
            }
        }

        let bridge = DeferredAsrBridge::new();
        crate::recorder::AudioConsumer::consume_pcm_chunk(&bridge, &[1, 2]);
        crate::recorder::AudioConsumer::consume_pcm_chunk(&bridge, &[3, 4]);

        let target = Arc::new(RecordingConsumer::default());
        let target_for_attach: Arc<dyn crate::asr::AudioConsumer> = target.clone();
        assert_eq!(bridge.attach(target_for_attach), 4);

        crate::recorder::AudioConsumer::consume_pcm_chunk(&bridge, &[5, 6]);
        assert_eq!(&*target.bytes.lock(), &[1, 2, 3, 4, 5, 6]);
    }

    #[tokio::test]
    async fn manual_stop_during_starting_is_queued() {
        let coordinator = Coordinator::new();
        {
            let mut state = coordinator.inner.state.lock();
            state.phase = SessionPhase::Starting;
            state.pending_stop = false;
        }

        coordinator.stop_dictation().await.unwrap();

        let state = coordinator.inner.state.lock();
        assert_eq!(state.phase, SessionPhase::Starting);
        assert!(state.pending_stop);
    }

    #[tokio::test]
    async fn stop_dictation_from_listening_without_asr_returns_idle() {
        let coordinator = Coordinator::new();
        {
            let mut state = coordinator.inner.state.lock();
            state.phase = SessionPhase::Listening;
            state.session_id = session_id(123);
        }

        coordinator.stop_dictation().await.unwrap();

        assert_eq!(coordinator.inner.state.lock().phase, SessionPhase::Idle);
    }

    #[test]
    fn cancel_session_state_machine_is_table_driven() {
        let coordinator = Coordinator::new();
        let cases = [
            // (initial_phase, command_mode, expected_phase, expected_cancelled, expected_keep_raw)
            (SessionPhase::Idle, false, SessionPhase::Idle, false, false),
            (SessionPhase::Starting, false, SessionPhase::Idle, true, false),
            (SessionPhase::Listening, false, SessionPhase::Idle, true, false),
            // D1 contract: Esc during normal dictation Processing preserves raw speech & focus_target
            (SessionPhase::Processing, false, SessionPhase::Processing, false, true),
            // AI Command mode in Processing still cancels full generation cleanly
            (SessionPhase::Processing, true, SessionPhase::Processing, true, false),
            (SessionPhase::Inserting, false, SessionPhase::Inserting, false, false),
        ];

        for (idx, (initial, cmd_mode, expected_phase, expected_cancelled, expected_keep_raw)) in
            cases.into_iter().enumerate()
        {
            let sid = session_id((idx + 100) as u128);
            coordinator
                .inner
                .command_modifier_seen
                .store(cmd_mode, Ordering::SeqCst);
            *coordinator.inner.skip_cloud_wait_keep_raw_session.lock() = None;
            {
                let mut state = coordinator.inner.state.lock();
                state.session_id = sid;
                state.phase = initial;
                state.cancelled = false;
                state.cancel_token.store(false, Ordering::SeqCst);
                state.focus_target = Some(1);
            }

            coordinator.cancel_dictation();

            let state = coordinator.inner.state.lock();
            assert_eq!(state.phase, expected_phase, "initial={initial:?} cmd={cmd_mode}");
            assert_eq!(
                state.cancelled, expected_cancelled,
                "initial={initial:?} cmd={cmd_mode}"
            );
            assert_eq!(
                *coordinator.inner.skip_cloud_wait_keep_raw_session.lock() == Some(sid),
                expected_keep_raw,
                "initial={initial:?} cmd={cmd_mode}"
            );
            if expected_keep_raw {
                assert!(state.cancel_token.load(Ordering::SeqCst));
                assert_eq!(state.focus_target, Some(1));
            } else if matches!(initial, SessionPhase::Starting | SessionPhase::Listening) {
                assert!(state.focus_target.is_none(), "initial={initial:?} cmd={cmd_mode}");
            }
        }
        coordinator
            .inner
            .command_modifier_seen
            .store(false, Ordering::SeqCst);
    }

    #[test]
    fn recorder_runtime_error_aborts_active_session() {
        let coordinator = Coordinator::new();
        {
            let mut state = coordinator.inner.state.lock();
            state.phase = SessionPhase::Listening;
            state.cancelled = false;
        }

        abort_recording_with_error(&coordinator.inner, "录音中断: stream failed".to_string());

        let state = coordinator.inner.state.lock();
        assert_eq!(state.phase, SessionPhase::Idle);
        assert!(state.cancelled);
        assert!(coordinator.inner.recorder.lock().is_none());
        assert!(coordinator.inner.asr.lock().is_none());
    }

    #[test]
    fn abort_recording_keeps_session_non_idle_until_restore_can_run() {
        let mut state = SessionState::default();
        state.phase = SessionPhase::Listening;
        state.cancelled = false;
        state.session_id = session_id(7);

        let abort = begin_recording_abort_before_restore(&mut state).unwrap();

        assert_eq!(abort.session_id, session_id(7));
        assert!(state.cancelled);
        assert_eq!(state.phase, SessionPhase::Listening);

        publish_abort_idle_after_restore(&mut state, abort.session_id);

        assert_eq!(state.phase, SessionPhase::Idle);
    }

    #[tokio::test]
    async fn pressed_edge_during_inserting_does_not_start_new_session() {
        let coordinator = Coordinator::new();
        {
            let mut state = coordinator.inner.state.lock();
            state.phase = SessionPhase::Inserting;
            state.session_id = session_id(41);
        }

        handle_pressed_edge(&coordinator.inner).await;

        let state = coordinator.inner.state.lock();
        assert_eq!(state.phase, SessionPhase::Inserting);
        assert_eq!(state.session_id, session_id(41));
    }

    #[tokio::test]
    async fn repeated_pressed_edge_during_hold_session_does_not_restart() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .prefs
            .set(crate::types::UserPreferences {
                hotkey: crate::types::HotkeyBinding {
                    trigger: HotkeyTrigger::RightControl,
                    mode: HotkeyMode::Hold,
                    keys: None,
                },
                ..Default::default()
            })
            .unwrap();
        coordinator.inner.state.lock().phase = SessionPhase::Listening;
        coordinator
            .inner
            .hotkey_trigger_held
            .store(true, Ordering::SeqCst);

        handle_pressed_edge(&coordinator.inner).await;

        assert_eq!(
            coordinator.inner.state.lock().phase,
            SessionPhase::Listening
        );
        assert!(coordinator.inner.hotkey_trigger_held.load(Ordering::SeqCst));
    }

    #[test]
    fn enabling_shortcut_recording_clears_dictation_hold_latch() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .hotkey_trigger_held
            .store(true, Ordering::SeqCst);

        coordinator.set_shortcut_recording_active(true);

        assert!(!coordinator.inner.hotkey_trigger_held.load(Ordering::SeqCst));
    }

    #[test]
    fn translation_shift_during_startup_window_carries_into_new_session() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .prefs
            .set(crate::types::UserPreferences {
                translation_target_language: "English".into(),
                ..Default::default()
            })
            .unwrap();

        toggle_translation_modifier_seen(&coordinator.inner);
        assert!(!coordinator
            .inner
            .translation_modifier_seen
            .load(Ordering::SeqCst));

        reset_translation_modifier_for_new_session(&coordinator.inner);

        assert!(coordinator
            .inner
            .translation_modifier_seen
            .load(Ordering::SeqCst));
        assert!(coordinator
            .inner
            .translation_modifier_pending_at
            .lock()
            .is_none());
    }

    #[test]
    fn translation_shift_toggles_during_listening_session() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .prefs
            .set(crate::types::UserPreferences {
                translation_target_language: "English".into(),
                ..Default::default()
            })
            .unwrap();
        coordinator.inner.state.lock().phase = SessionPhase::Listening;

        toggle_translation_modifier_seen(&coordinator.inner);
        assert!(
            coordinator
                .inner
                .translation_modifier_seen
                .load(Ordering::SeqCst),
            "第一次 Shift 应进入本轮翻译状态"
        );

        toggle_translation_modifier_seen(&coordinator.inner);
        assert!(
            !coordinator
                .inner
                .translation_modifier_seen
                .load(Ordering::SeqCst),
            "第二次 Shift 应取消本轮翻译状态"
        );
    }

    #[test]
    fn translation_shift_pending_before_session_can_be_cancelled() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .prefs
            .set(crate::types::UserPreferences {
                translation_target_language: "English".into(),
                ..Default::default()
            })
            .unwrap();

        toggle_translation_modifier_seen(&coordinator.inner);
        assert!(coordinator
            .inner
            .translation_modifier_pending_at
            .lock()
            .is_some());

        toggle_translation_modifier_seen(&coordinator.inner);
        assert!(coordinator
            .inner
            .translation_modifier_pending_at
            .lock()
            .is_none());

        reset_translation_modifier_for_new_session(&coordinator.inner);
        assert!(
            !coordinator
                .inner
                .translation_modifier_seen
                .load(Ordering::SeqCst),
            "预激活取消后,下一轮不应进入翻译状态"
        );
    }

    #[test]
    fn translation_shift_during_processing_can_still_activate_before_dispatch() {
        let coordinator = Coordinator::new();
        coordinator
            .inner
            .prefs
            .set(crate::types::UserPreferences {
                translation_target_language: "English".into(),
                ..Default::default()
            })
            .unwrap();
        coordinator.inner.state.lock().phase = SessionPhase::Processing;

        toggle_translation_modifier_seen(&coordinator.inner);

        assert!(
            coordinator
                .inner
                .translation_modifier_seen
                .load(Ordering::SeqCst),
            "Processing 阶段在翻译分发前按一次 Shift 仍应让本轮走翻译"
        );
    }

    #[test]
    fn stale_translation_shift_before_session_is_ignored() {
        let coordinator = Coordinator::new();
        *coordinator.inner.translation_modifier_pending_at.lock() =
            Some(Instant::now() - TRANSLATION_PENDING_GRACE - Duration::from_millis(1));

        reset_translation_modifier_for_new_session(&coordinator.inner);

        assert!(!coordinator
            .inner
            .translation_modifier_seen
            .load(Ordering::SeqCst));
        assert!(coordinator
            .inner
            .translation_modifier_pending_at
            .lock()
            .is_none());
    }

    #[test]
    fn window_hotkey_fallback_is_disabled_when_no_explicit_fallback_is_advertised() {
        assert_eq!(
            window_hotkey_fallback_enabled(),
            crate::types::HotkeyCapability::current().explicit_fallback_available
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn prepared_windows_ime_slot_is_taken_only_for_matching_session() {
        let mut slots = vec![PreparedWindowsImeSessionSlot {
            session_id: session_id(2),
            prepared: PreparedWindowsImeSession::unavailable(),
        }];

        assert!(take_matching_prepared_windows_ime_session(&mut slots, session_id(1)).is_none());
        assert_eq!(
            slots.iter().map(|slot| slot.session_id).collect::<Vec<_>>(),
            vec![session_id(2)]
        );

        assert!(take_matching_prepared_windows_ime_session(&mut slots, session_id(2)).is_some());
        assert!(slots.is_empty());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn prepared_windows_ime_sessions_keep_overlapping_snapshots() {
        let mut slots = Vec::new();
        store_prepared_windows_ime_session(
            &mut slots,
            session_id(1),
            PreparedWindowsImeSession::unavailable(),
        );
        store_prepared_windows_ime_session(
            &mut slots,
            session_id(2),
            PreparedWindowsImeSession::unavailable(),
        );

        assert_eq!(
            slots.iter().map(|slot| slot.session_id).collect::<Vec<_>>(),
            vec![session_id(1), session_id(2)]
        );

        assert!(take_matching_prepared_windows_ime_session(&mut slots, session_id(1)).is_some());
        assert_eq!(
            slots.iter().map(|slot| slot.session_id).collect::<Vec<_>>(),
            vec![session_id(2)]
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn stale_prepared_windows_ime_restore_discards_old_snapshot_without_restoring() {
        let mut slots = Vec::new();
        store_prepared_windows_ime_session(
            &mut slots,
            session_id(1),
            PreparedWindowsImeSession::unavailable(),
        );
        store_prepared_windows_ime_session(
            &mut slots,
            session_id(2),
            PreparedWindowsImeSession::unavailable(),
        );

        assert!(take_current_prepared_windows_ime_session_for_restore(
            &mut slots,
            session_id(1),
            session_id(2)
        )
        .is_none());
        assert_eq!(
            slots.iter().map(|slot| slot.session_id).collect::<Vec<_>>(),
            vec![session_id(2)]
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn non_tsf_insertion_fallback_gate_blocks_only_when_disabled() {
        assert!(should_try_non_tsf_insertion_fallback(
            true,
            InsertStatus::CopiedFallback
        ));
        assert!(should_try_non_tsf_insertion_fallback(
            true,
            InsertStatus::Failed
        ));
        assert!(!should_try_non_tsf_insertion_fallback(
            true,
            InsertStatus::Inserted
        ));
        assert!(!should_try_non_tsf_insertion_fallback(
            false,
            InsertStatus::CopiedFallback
        ));
        assert!(!should_try_non_tsf_insertion_fallback(
            false,
            InsertStatus::Failed
        ));
    }

    #[test]
    fn focus_restore_failure_uses_specific_error_code_when_insert_fails() {
        assert_eq!(
            dictation_error_code(InsertStatus::Failed, false, false, false),
            Some("focusRestoreFailed")
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn missing_windows_hwnd_is_not_present() {
        use windows::Win32::Foundation::HWND;

        assert!(!windows_hwnd_is_present(HWND::default()));
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn tsf_required_failure_keeps_tsf_error_when_focus_was_ready() {
        assert_eq!(
            dictation_error_code(InsertStatus::Failed, false, true, false),
            Some("windowsImeTsfRequired")
        );
    }

    #[test]
    fn startup_race_check_treats_newer_session_as_stale() {
        let mut state = SessionState::default();
        state.phase = SessionPhase::Starting;
        state.cancelled = false;
        state.session_id = session_id(2);

        assert_eq!(
            startup_race_status(&state, session_id(1)),
            StartupRaceStatus::StaleContinuation
        );
    }

    #[test]
    fn startup_race_check_is_table_driven_for_begin_session_edges() {
        let cases = [
            (
                SessionPhase::Starting,
                false,
                session_id(7),
                StartupRaceStatus::ActiveStarting,
            ),
            (
                SessionPhase::Starting,
                true,
                session_id(7),
                StartupRaceStatus::CancelRaced,
            ),
            (
                SessionPhase::Idle,
                false,
                session_id(7),
                StartupRaceStatus::CancelRaced,
            ),
            (
                SessionPhase::Listening,
                false,
                session_id(7),
                StartupRaceStatus::CancelRaced,
            ),
            (
                SessionPhase::Starting,
                false,
                session_id(8),
                StartupRaceStatus::StaleContinuation,
            ),
        ];

        for (phase, cancelled, actual_session_id, expected) in cases {
            let mut state = SessionState::default();
            state.phase = phase;
            state.cancelled = cancelled;
            state.session_id = actual_session_id;

            assert_eq!(
                startup_race_status(&state, session_id(7)),
                expected,
                "phase={phase:?} cancelled={cancelled} actual_session={actual_session_id}"
            );
        }
    }

    #[test]
    fn begin_recording_abort_is_noop_after_prior_cancel_or_idle() {
        let cases = [
            (SessionPhase::Idle, false),
            (SessionPhase::Processing, false),
            (SessionPhase::Listening, true),
        ];

        for (phase, cancelled) in cases {
            let mut state = SessionState::default();
            state.phase = phase;
            state.cancelled = cancelled;

            assert!(begin_recording_abort_before_restore(&mut state).is_none());
            assert_eq!(state.phase, phase);
            assert_eq!(state.cancelled, cancelled);
        }
    }

    #[test]
    fn stale_startup_cleanup_keeps_newer_asr_resource() {
        let coordinator = Coordinator::new();
        let newer_asr = Arc::new(WhisperBatchASR::new(
            "key".to_string(),
            "http://localhost".to_string(),
            "model".to_string(),
            None,
        ));
        *coordinator.inner.asr.lock() = Some(SessionResource::new(
            session_id(2),
            ActiveAsr::Whisper(Arc::clone(&newer_asr)),
        ));

        discard_startup_resources_for_session(&coordinator.inner, session_id(1));

        assert_eq!(
            coordinator
                .inner
                .asr
                .lock()
                .as_ref()
                .map(|resource| resource.session_id),
            Some(session_id(2))
        );

        discard_startup_resources_for_session(&coordinator.inner, session_id(2));

        assert!(coordinator.inner.asr.lock().is_none());
    }
}

fn enabled_phrases(inner: &Arc<Inner>) -> Vec<String> {
    inner
        .vocab
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.enabled)
        .map(|e| e.phrase)
        .collect()
}

/// 终止态（Done / Cancelled / Error）后延迟 N ms 把胶囊改回 Idle，让浮窗自动消失。
/// 用户点 ✕ / ✓ / 中途出错 / 按 Esc 都走这里，统一 2 秒。
const CAPSULE_AUTO_HIDE_DELAY_MS: u64 = 2000;

/// 常用片段命中后需要给用户判断和按键确认的时间，不能按普通 Done 态立刻隐藏。
const PENDING_SNIPPET_CAPSULE_HIDE_DELAY_MS: u64 = 12_000;

/// Coordinator 全局超时保护：防止 ASR await_final_result() 永远挂起。
/// 设置为 15 秒（比 ASR 的 12 秒 FINAL_RESULT_TIMEOUT 稍长），
/// 只在 ASR 超时机制失效时作为最后的防线触发。
const COORDINATOR_GLOBAL_TIMEOUT_SECS: u64 = 15;

#[cfg(target_os = "windows")]
fn foundry_audio_transcribe_timeout_duration() -> std::time::Duration {
    std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS)
}

/// 本地 Qwen3-ASR 的动态转写超时。固定 15 秒在长录音（≥ 30s）+ 慢机器
/// （RTF ≈ 0.3–0.5）上必然超时把整段内容丢掉。改用 max(15, ceil(audio_s
/// × 0.6) + 10)：基础保留 15s 兜住短录音；长录音按音频长度的 0.6 倍 +
/// 10s 余量，覆盖 RTF ≤ 0.5 的机器。
fn local_qwen_transcribe_timeout(audio_secs: f64) -> std::time::Duration {
    let secs = ((audio_secs * 0.6).ceil() as u64)
        .saturating_add(10)
        .max(COORDINATOR_GLOBAL_TIMEOUT_SECS);
    std::time::Duration::from_secs(secs)
}

/// 检查 begin_session 的 await 间隙是否被 cancel_session 打断。
/// 必须在持有 state lock 的瞬间读，结果一拿就过期，所以用 helper 名字提醒只在
/// 「准备做下一步副作用前」用。
fn startup_race_status_for_starting(
    inner: &Arc<Inner>,
    captured_session_id: SessionId,
) -> StartupRaceStatus {
    let state = inner.state.lock();
    startup_race_status(&state, captured_session_id)
}

fn set_phase_idle_if_session_matches(inner: &Arc<Inner>, session_id: SessionId) {
    let mut state = inner.state.lock();
    if state.session_id == session_id {
        state.phase = SessionPhase::Idle;
    }
}

fn schedule_capsule_idle(inner: &Arc<Inner>, delay_ms: u64) {
    let inner_clone = Arc::clone(inner);
    async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        // 必须 dictation **和** QA 同时空闲才能隐藏胶囊。否则旧 dictation Done timer
        // 的尾巴会在新 QA 录音/思考中把胶囊意外收掉（issue #118 v2 复现）。
        let dictation_idle = inner_clone.state.lock().phase == SessionPhase::Idle;
        let qa_idle = inner_clone.qa_state.lock().phase == QaPhase::Idle;
        let morph_holding = inner_clone.capsule_morph.lock().is_holding_capsule_open();
        if dictation_idle && qa_idle && !morph_holding {
            emit_capsule(&inner_clone, CapsuleState::Idle, 0.0, 0, None, None);
        }
    });
}

#[cfg(target_os = "windows")]
fn capture_focus_target() -> Option<usize> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0.is_null() {
        None
    } else {
        Some(foreground.0 as usize)
    }
}

#[cfg(target_os = "macos")]
fn capture_focus_target() -> Option<usize> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    unsafe {
        let cls = AnyClass::get("NSWorkspace")?;
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return None;
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        (pid > 0).then_some(pid as usize)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn capture_focus_target() -> Option<usize> {
    None
}

/// 捕获用户开始 dictation 时的前台 app 标签（"localizedName (bundle.id)"），用作 LLM
/// polish/translate 的上下文前提，让模型按 app 调风格。详见 issue #116。
///
/// macOS 走 NSWorkspace.frontmostApplication（公开 API，无需额外权限）；
/// Windows 复用前台 HWND 拿窗口标题；Linux/其他平台返回 None。
#[cfg(target_os = "macos")]
fn capture_frontmost_app() -> Option<String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    unsafe {
        let cls = AnyClass::get("NSWorkspace")?;
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return None;
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let name_obj: *mut AnyObject = msg_send![app, localizedName];
        let bundle_obj: *mut AnyObject = msg_send![app, bundleIdentifier];
        let name = nsstring_to_string(name_obj);
        let bundle = nsstring_to_string(bundle_obj);
        match (name, bundle) {
            (Some(n), Some(b)) => Some(format!("{n} ({b})")),
            (Some(n), None) => Some(n),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

#[cfg(target_os = "macos")]
unsafe fn nsstring_to_string(ns_string: *mut objc2::runtime::AnyObject) -> Option<String> {
    use objc2::msg_send;
    if ns_string.is_null() {
        return None;
    }
    let utf8: *const std::os::raw::c_char = unsafe { msg_send![ns_string, UTF8String] };
    if utf8.is_null() {
        return None;
    }
    let cstr = unsafe { std::ffi::CStr::from_ptr(utf8) };
    let s = cstr.to_string_lossy().into_owned();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(target_os = "windows")]
fn capture_frontmost_app() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        if title.is_empty() {
            None
        } else {
            Some(title)
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn capture_frontmost_app() -> Option<String> {
    None
}

fn collect_active_workspace_symbols_for_inner(
    inner: &Arc<Inner>,
    front_app_name: Option<&str>,
    front_app_bundle_id: Option<&str>,
) -> (
    Option<String>,
    Option<std::path::PathBuf>,
    Option<std::path::PathBuf>,
    Vec<String>,
) {
    let prefs = inner.prefs.get();
    let home_dir = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);

    let (ide_app, active_file, win_title) =
        probe_coding_ide_window_hints(front_app_name, front_app_bundle_id);

    let (root, symbols) = inner.symbol_radar.collect_for_ide_context(
        &prefs.workspace_symbol_roots,
        active_file.as_deref(),
        win_title.as_deref(),
        home_dir.as_deref(),
    );
    (ide_app, root, active_file, symbols)
}

#[cfg(target_os = "macos")]
fn probe_coding_ide_window_hints(
    front_app_name: Option<&str>,
    front_app_bundle_id: Option<&str>,
) -> (Option<String>, Option<std::path::PathBuf>, Option<String>) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    unsafe {
        let Some(cls) = AnyClass::get("NSWorkspace") else {
            return (None, None, None);
        };
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return (None, None, None);
        }

        // 1. Check frontmostApplication first if it is a coding IDE
        let front_obj: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if !front_obj.is_null() {
            let name = nsstring_to_string(msg_send![front_obj, localizedName]);
            let bundle = nsstring_to_string(msg_send![front_obj, bundleIdentifier]);
            let eff_name = front_app_name.map(str::to_string).or(name);
            let eff_bundle = front_app_bundle_id.map(str::to_string).or(bundle);
            if stype_lexicon::WorkspaceSymbolRadar::is_coding_app(
                eff_name.as_deref(),
                eff_bundle.as_deref(),
            ) {
                let pid: i32 = msg_send![front_obj, processIdentifier];
                let (doc, title) = macos_ide_ax::read_app_focused_window_doc_and_title(pid);
                return (eff_name, doc, title);
            }
        }

        // 2. If Stype itself (or a non-IDE app) is frontmost during inspection, check running coding IDEs
        let apps_arr: *mut AnyObject = msg_send![workspace, runningApplications];
        if !apps_arr.is_null() {
            let count: usize = msg_send![apps_arr, count];
            for idx in 0..count.min(120) {
                let app_obj: *mut AnyObject = msg_send![apps_arr, objectAtIndex: idx];
                if app_obj.is_null() {
                    continue;
                }
                let policy: isize = msg_send![app_obj, activationPolicy];
                if policy != 0 {
                    continue; // Regular foreground/dock GUI apps only
                }
                let name = nsstring_to_string(msg_send![app_obj, localizedName]);
                let bundle = nsstring_to_string(msg_send![app_obj, bundleIdentifier]);
                if bundle.as_deref() == Some("com.openless.app") {
                    continue;
                }
                if stype_lexicon::WorkspaceSymbolRadar::is_coding_app(
                    name.as_deref(),
                    bundle.as_deref(),
                ) {
                    let pid: i32 = msg_send![app_obj, processIdentifier];
                    let (doc, title) = macos_ide_ax::read_app_focused_window_doc_and_title(pid);
                    if doc.is_some() || title.is_some() {
                        return (name, doc, title);
                    }
                }
            }
        }
        (None, None, None)
    }
}

#[cfg(not(target_os = "macos"))]
fn probe_coding_ide_window_hints(
    front_app_name: Option<&str>,
    front_app_bundle_id: Option<&str>,
) -> (Option<String>, Option<std::path::PathBuf>, Option<String>) {
    if stype_lexicon::WorkspaceSymbolRadar::is_coding_app(front_app_name, front_app_bundle_id) {
        (
            front_app_name.map(str::to_string),
            None,
            front_app_name.map(str::to_string),
        )
    } else {
        (None, None, None)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn list_macos_running_gui_apps() -> Vec<(String, String)> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let mut out = Vec::new();
    unsafe {
        let Some(cls) = AnyClass::get("NSWorkspace") else {
            return out;
        };
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return out;
        }
        let apps_arr: *mut AnyObject = msg_send![workspace, runningApplications];
        if apps_arr.is_null() {
            return out;
        }
        let count: usize = msg_send![apps_arr, count];
        for idx in 0..count.min(160) {
            let app_obj: *mut AnyObject = msg_send![apps_arr, objectAtIndex: idx];
            if app_obj.is_null() {
                continue;
            }
            let policy: isize = msg_send![app_obj, activationPolicy];
            if policy != 0 {
                continue;
            }
            let Some(name) = nsstring_to_string(msg_send![app_obj, localizedName]) else {
                continue;
            };
            let bundle = nsstring_to_string(msg_send![app_obj, bundleIdentifier]).unwrap_or_default();
            if bundle == "com.openless.app" || bundle == "com.apple.finder" {
                continue;
            }
            if !out.iter().any(|(n, b): &(String, String)| {
                (!bundle.is_empty() && b == &bundle) || n == &name
            }) {
                out.push((name, bundle));
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
mod macos_ide_ax {
    use std::ffi::{c_void, CStr};
    use std::os::raw::c_char;
    use std::path::PathBuf;

    #[repr(C)]
    struct OpaqueAxRef(c_void);
    type AxUiElementRef = *mut OpaqueAxRef;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;

    const AX_ERROR_SUCCESS: i32 = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> AxUiElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFStringCreateWithCString(
            allocator: CFAllocatorRef,
            cstr: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetLength(s: CFStringRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            s: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
    }

    struct CfGuard(CFTypeRef);
    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    unsafe fn cf_str(bytes: &[u8]) -> Option<CfGuard> {
        let ptr = CFStringCreateWithCString(
            std::ptr::null(),
            bytes.as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ptr.is_null() {
            None
        } else {
            Some(CfGuard(ptr))
        }
    }

    unsafe fn read_str_attr(el: AxUiElementRef, attr_bytes: &[u8]) -> Option<String> {
        let attr = cf_str(attr_bytes)?;
        let mut val: CFTypeRef = std::ptr::null();
        if AXUIElementCopyAttributeValue(el, attr.0, &mut val) != AX_ERROR_SUCCESS || val.is_null()
        {
            return None;
        }
        let _guard = CfGuard(val);
        if CFGetTypeID(val) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(val);
        if !(1..=4096).contains(&len) {
            return None;
        }
        let cap = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        let mut buf = vec![0u8; cap as usize];
        if !CFStringGetCString(
            val,
            buf.as_mut_ptr() as *mut c_char,
            cap,
            K_CF_STRING_ENCODING_UTF8,
        ) {
            return None;
        }
        CStr::from_ptr(buf.as_ptr() as *const c_char)
            .to_str()
            .ok()
            .map(str::to_string)
    }

    pub fn read_app_focused_window_doc_and_title(pid: i32) -> (Option<PathBuf>, Option<String>) {
        if pid <= 0 {
            return (None, None);
        }
        unsafe {
            let app_el = AXUIElementCreateApplication(pid);
            if app_el.is_null() {
                return (None, None);
            }
            let _app_guard = CfGuard(app_el as CFTypeRef);
            let Some(win_attr) = cf_str(b"AXFocusedWindow\0") else {
                return (None, None);
            };
            let mut win_ref: CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(app_el, win_attr.0, &mut win_ref) != AX_ERROR_SUCCESS
                || win_ref.is_null()
            {
                return (None, None);
            }
            let _win_guard = CfGuard(win_ref);
            let win_el = win_ref as AxUiElementRef;
            let doc_str = read_str_attr(win_el, b"AXDocument\0");
            let title_str = read_str_attr(win_el, b"AXTitle\0");
            let doc_path = doc_str.and_then(|raw| {
                if raw.starts_with("file://") {
                    url::Url::parse(&raw).ok().and_then(|u| u.to_file_path().ok())
                } else {
                    let p = PathBuf::from(&raw);
                    p.exists().then_some(p)
                }
            });
            (doc_path, title_str)
        }
    }
}

#[cfg(target_os = "windows")]
fn restore_focus_target_if_possible(target: Option<usize>) -> bool {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let Some(raw_target) = target else {
        log::warn!("[coord] no original Windows insertion target captured");
        return false;
    };
    let hwnd = HWND(raw_target as *mut c_void);
    if hwnd.0.is_null() {
        return false;
    }
    if !unsafe { IsWindow(hwnd).as_bool() } {
        log::warn!("[coord] original Windows insertion target is no longer a valid window");
        return false;
    }

    let foreground = unsafe { GetForegroundWindow() };
    if foreground == hwnd {
        return true;
    }

    if unsafe { IsIconic(hwnd).as_bool() } {
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }
    let _ = unsafe { SetForegroundWindow(hwnd) };
    std::thread::sleep(std::time::Duration::from_millis(60));

    let foreground = unsafe { GetForegroundWindow() };
    if foreground != hwnd {
        log::warn!("[coord] failed to restore original Windows insertion target before paste");
        return false;
    }
    true
}

#[cfg(target_os = "macos")]
fn restore_focus_target_if_possible(target: Option<usize>) -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    let Some(raw_target) = target else {
        log::warn!("[coord] no original macOS insertion target captured");
        return true;
    };
    // 快路径：Stype 全程不抢占焦点，99.9% 情况下原目标应用就是当前前台应用，直接 0ms 返回，彻底消除旧版无条件 180ms sleep！
    if capture_focus_target() == Some(raw_target) {
        return true;
    }
    let Ok(pid) = i32::try_from(raw_target) else {
        log::warn!("[coord] invalid original macOS insertion target pid={raw_target}");
        return false;
    };

    unsafe {
        let Some(cls) = AnyClass::get("NSRunningApplication") else {
            log::warn!("[coord] NSRunningApplication unavailable for focus restore");
            return false;
        };
        let app: *mut AnyObject = msg_send![cls, runningApplicationWithProcessIdentifier: pid];
        if app.is_null() {
            log::warn!("[coord] original macOS insertion target pid={pid} is no longer running");
            return false;
        }
        const NS_APPLICATION_ACTIVATE_ALL_WINDOWS: usize = 1 << 0;
        const NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;
        let activate_options =
            NS_APPLICATION_ACTIVATE_ALL_WINDOWS | NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS;
        let activated: Bool = msg_send![app, activateWithOptions: activate_options];
        if !activated.as_bool() {
            let bundle_obj: *mut AnyObject = msg_send![app, bundleIdentifier];
            let Some(bundle_id) = nsstring_to_string(bundle_obj) else {
                log::warn!(
                    "[coord] failed to activate original macOS insertion target pid={pid}; no bundle id fallback"
                );
                return false;
            };
            log::warn!(
                "[coord] NSRunningApplication activate failed for pid={pid}; falling back to open -b {bundle_id}"
            );
            match std::process::Command::new("/usr/bin/open")
                .arg("-b")
                .arg(&bundle_id)
                .status()
            {
                Ok(status) if status.success() => {}
                Ok(status) => {
                    log::warn!(
                        "[coord] open -b fallback failed for original macOS target pid={pid}: status={status}"
                    );
                    return false;
                }
                Err(err) => {
                    log::warn!(
                        "[coord] open -b fallback failed for original macOS target pid={pid}: {err}"
                    );
                    return false;
                }
            }
        }
    }

    std::thread::sleep(std::time::Duration::from_millis(180));
    let foreground = capture_focus_target();
    if foreground != Some(raw_target) {
        log::warn!(
            "[coord] macOS focus restore mismatch before paste: expected={raw_target} actual={foreground:?}"
        );
        return false;
    }
    true
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn restore_focus_target_if_possible(_target: Option<usize>) -> bool {
    true
}

#[cfg(target_os = "windows")]
fn windows_hwnd_is_present(hwnd: windows::Win32::Foundation::HWND) -> bool {
    hwnd != windows::Win32::Foundation::HWND::default()
}

#[cfg(target_os = "windows")]
fn capture_ime_submit_target() -> Option<ImeSubmitTarget> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
    };

    let foreground = unsafe { GetForegroundWindow() };
    if !windows_hwnd_is_present(foreground) {
        return None;
    }

    let mut foreground_process_id = 0;
    let foreground_thread_id =
        unsafe { GetWindowThreadProcessId(foreground, Some(&mut foreground_process_id)) };
    if foreground_thread_id == 0 {
        return None;
    }

    let mut gui_info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let target_window = if unsafe { GetGUIThreadInfo(foreground_thread_id, &mut gui_info).is_ok() }
        && windows_hwnd_is_present(gui_info.hwndFocus)
    {
        gui_info.hwndFocus
    } else {
        foreground
    };

    let mut process_id = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(target_window, Some(&mut process_id)) };
    if process_id == 0 || thread_id == 0 {
        return None;
    }

    Some(ImeSubmitTarget {
        process_id,
        thread_id,
    })
}

#[cfg(target_os = "windows")]
fn show_capsule_window_no_activate<R: tauri::Runtime>(
    _app: &AppHandle<R>,
    window: &tauri::WebviewWindow<R>,
) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    };

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(raw.hwnd.get() as *mut _);

    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    true
}

// macOS / Linux 上不走 no-activate 路径：胶囊由 emit_capsule 的 fallback
// `window.show()` 直接显示，再用 restore_main_window_key_if_active 把焦点还给
// 主窗口。这是 1.2.11 的实现 — 单独走 orderFrontRegardless 会让胶囊在 webview
// 未完整初始化时偶发不可见。
#[cfg(not(target_os = "windows"))]
fn show_capsule_window_no_activate<R: tauri::Runtime>(
    _app: &AppHandle<R>,
    _window: &tauri::WebviewWindow<R>,
) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn hide_capsule_window_if_present() {
    use std::iter::once;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetWindowPos, ShowWindow, HWND_NOTOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    };

    let title: Vec<u16> = "Stype Capsule".encode_utf16().chain(once(0)).collect();
    let hwnd = match unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) } {
        Ok(hwnd) => hwnd,
        Err(_) => return,
    };
    if hwnd == HWND::default() || hwnd.0.is_null() {
        return;
    }

    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        )
    };
}

#[cfg(not(target_os = "windows"))]
fn hide_capsule_window_if_present() {}

fn emit_style_learning_updated(inner: &Arc<Inner>) {
    let app_opt = inner.app.lock().clone();
    let Some(app) = app_opt else { return };
    let items = inner.post_insert_learning.lock().list();
    let _ = app.emit("style-learning:updated", items);
}

fn flush_active_post_insert_observation(
    inner: &Arc<Inner>,
    expected_token: Option<u64>,
) {
    let current = crate::post_insert_learner::capture_focused_editable_snapshot();
    let added = inner.post_insert_learning.lock().complete_observation(
        expected_token,
        current,
        crate::style_diff_learner::analyze_user_edit_diff,
    );
    if added > 0 {
        let mut auto_promoted_ids: Vec<String> = Vec::new();
        if inner.prefs.get().post_insert_edit_learning_enabled {
            let snapshot = inner.post_insert_learning.lock().list();
            for item in snapshot.into_iter().take(added) {
                if item.candidate.kind == crate::types::StyleEditLearningKind::Replacement {
                    let wrong = item.candidate.wrong.as_deref().unwrap_or("").trim();
                    let right = item.candidate.right.as_deref().unwrap_or("").trim();
                    if !wrong.is_empty()
                        && !right.is_empty()
                        && wrong.chars().count() <= 10
                        && right.chars().count() <= 16
                        && stype_lexicon::are_phonetically_or_translit_akin(wrong, right)
                    {
                        if inner
                            .vocab
                            .upsert_learned_term(
                                right.to_string(),
                                Some(wrong.to_string()),
                                item.candidate.scope_app.as_deref().or(item.app_name.as_deref()),
                            )
                            .is_ok()
                        {
                            auto_promoted_ids.push(item.id);
                        }
                    }
                }
            }
        }
        if !auto_promoted_ids.is_empty() {
            {
                let mut learner = inner.post_insert_learning.lock();
                for id in &auto_promoted_ids {
                    let _ = learner.dismiss(id);
                }
            }
            log::info!(
                "[post-insert-learn] auto-promoted {} high-confidence phonetic edit(s) into dictionary.json",
                auto_promoted_ids.len()
            );
            if let Some(app) = inner.app.lock().clone() {
                let _ = app.emit("vocab:updated", ());
            }
        }
        let remaining = added.saturating_sub(auto_promoted_ids.len());
        if remaining > 0 {
            log::info!(
                "[post-insert-learn] queued {remaining} style/habit edit candidate(s) for review"
            );
        }
        emit_style_learning_updated(inner);
    }
}

/// 离线+在线黄金准确率基准评测（供已签名 `/Applications/Stype.app/Contents/MacOS/openless --eval-accuracy` 调用，
/// 复用本机缓存凭据而不触发额外系统弹窗，且零敏感密钥输出）。
pub fn run_cli_accuracy_benchmark() -> i32 {
    providers::run_golden_accuracy_benchmark_cli()
}

fn schedule_post_insert_observation(
    inner: &Arc<Inner>,
    history_session_id: String,
    app_name: Option<String>,
    inserted_text: String,
) {
    let inner_clone = Arc::clone(inner);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(
            crate::post_insert_learner::POST_INSERT_BASELINE_SETTLE_MS,
        ))
        .await;
        let Some(baseline) = crate::post_insert_learner::capture_focused_editable_snapshot() else {
            return;
        };
        let token = inner_clone.post_insert_learning.lock().arm_observation(
            history_session_id,
            app_name,
            inserted_text,
            baseline,
        );
        let Some(token) = token else {
            return;
        };
        tokio::time::sleep(std::time::Duration::from_millis(
            crate::post_insert_learner::POST_INSERT_OBSERVE_DELAY_MS,
        ))
        .await;
        flush_active_post_insert_observation(&inner_clone, Some(token));
    });
}

fn refresh_active_capsule_snapshot(inner: &Arc<Inner>) {
    let (phase, elapsed_ms) = {
        let state = inner.state.lock();
        (state.phase, state.started_at.elapsed().as_millis() as u64)
    };
    let cap_state = match phase {
        SessionPhase::Starting | SessionPhase::Listening => CapsuleState::Recording,
        SessionPhase::Processing => CapsuleState::Polishing,
        _ => return,
    };
    emit_capsule(inner, cap_state, 0.0, elapsed_ms, None, None);
}

fn emit_capsule(
    inner: &Arc<Inner>,
    state: CapsuleState,
    level: f32,
    elapsed_ms: u64,
    message: Option<String>,
    inserted_chars: Option<u32>,
) {
    let app_opt = inner.app.lock().clone();
    let Some(app) = app_opt else { return };
    let translation = inner.translation_modifier_seen.load(Ordering::SeqCst);
    let command_mode = inner.command_modifier_seen.load(Ordering::SeqCst);
    let selection_attached = inner.active_selection_attached.load(Ordering::SeqCst);
    let hold_active = inner.hold_gesture_active.load(Ordering::SeqCst);
    let gesture_hint = if translation {
        Some("translate".to_string())
    } else if command_mode {
        Some("doubleTapCommand".to_string())
    } else if hold_active {
        Some("holdToSend".to_string())
    } else {
        Some("handsFree".to_string())
    };
    let payload = CapsulePayload {
        state,
        level,
        elapsed_ms,
        message,
        inserted_chars,
        translation,
        background_polishing_count: inner.background_polishing_count.load(Ordering::SeqCst),
        live_clipboard_attached: inner.active_live_clipboard_attached.load(Ordering::SeqCst),
        live_clipboard_image_attached: inner
            .active_live_clipboard_image_attached
            .load(Ordering::SeqCst),
        command_mode,
        selection_attached,
        gesture_hint,
        air_gap_active: inner.active_air_gap_enforced.load(Ordering::SeqCst),
        live_cursor_active: inner.active_live_cursor_enabled.load(Ordering::SeqCst),
    };

    // visible / translation 是「这一帧 capsule:state event 的 payload」内容 ——
    // 必须在 call-site（即音频线程触发 emit_capsule 时）就算定，否则 main thread
    // 闭包里读到的将是「下一帧」的 state，跟实际下发给 JS 的 payload 不一致。
    let visible = !matches!(state, CapsuleState::Idle);

    // emit_capsule 会被 cpal process_callback（音频回调线程）调用 ~30 Hz —— 在该
    // 线程上调用 NSWindow / HWND API 会撞 macOS dispatch_assert_queue_fail SIGTRAP
    // 或者 Win32 SendMessage 死锁。把 window.show/hide + 位置调整 marshal 到主线程；
    // app.emit_to 走 Tauri 内部事件总线，本身线程安全，保留同步调用。详见 audit 3.2.2。
    //
    // show_capsule（用户偏好）在主线程执行时再读 —— 用户可以在录音过程中改设置，
    // 闭包入队到真正跑之间窗口上限是一两帧（~16-33ms），用最新值消除 stale-pref
    // 闪烁。pr_agent 关注点 — 见 audit follow-up。
    let inner_for_main = Arc::clone(inner);
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = app_for_main.get_webview_window("capsule") else {
            return;
        };
        let show_capsule = inner_for_main.prefs.get().show_capsule;
        // 三平台统一：Done / Cancelled / Error 状态保留 ~1.5s toast
        // （schedule_capsule_idle 之后会回 Idle 隐藏）。
        // Windows 上 linger 的真实问题（截图选中 / 死区 / 拖拽卡顿）由 #140 加的
        // `hide_capsule_window_if_present()` Win32 hard-hide 在 visible=false 分支
        // 处理，不依赖把 Done/Cancelled/Error 打成 invisible。详见 PR #140 评论。
        maybe_position_capsule_bottom_center(&inner_for_main, &window, translation);
        if show_capsule && visible {
            if !show_capsule_window_no_activate(&app_for_main, &window) {
                let _ = window.show();
            }
            // macOS/Windows 优先走 no-activate show，避免录音胶囊抢走主窗口点击焦点。
            // 若 fallback 到 show()，OpenLess 已是前台 app 时再把 key window 还给 main。
            #[cfg(target_os = "macos")]
            crate::restore_main_window_key_if_active(&app_for_main);
        } else {
            hide_capsule_window_if_present();
            let _ = window.hide();
        }
    });

    let _ = app.emit_to("capsule", "capsule:state", payload.clone());
    let _ = app.emit_to("main", "capsule:state", payload);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CapsuleLayoutState {
    translation_active: bool,
    policy: crate::types::CapsuleMonitorPolicy,
    monitor_x: i32,
    monitor_y: i32,
    monitor_width: u32,
    monitor_height: u32,
    scale_bits: u64,
}

fn maybe_position_capsule_bottom_center<R: tauri::Runtime>(
    inner: &Arc<Inner>,
    window: &tauri::WebviewWindow<R>,
    translation_active: bool,
) {
    if inner.capsule_morph.lock().is_expanded() {
        return;
    }
    let policy = inner.prefs.get().capsule_monitor_policy;
    let Some(monitor) = crate::resolve_capsule_monitor(window, policy).ok().flatten() else {
        return;
    };
    let next = CapsuleLayoutState {
        translation_active,
        policy,
        monitor_x: monitor.position().x,
        monitor_y: monitor.position().y,
        monitor_width: monitor.size().width,
        monitor_height: monitor.size().height,
        scale_bits: monitor.scale_factor().to_bits(),
    };
    {
        let last = inner.capsule_layout.lock();
        if last.as_ref() == Some(&next) {
            return;
        }
    }
    if crate::position_capsule_on_monitor(window, &monitor, translation_active).is_ok() {
        let mut last = inner.capsule_layout.lock();
        *last = Some(next);
    }
}

// ─────────────────────────── audio bridge ───────────────────────────

struct DeferredAsrBridge {
    state: Mutex<DeferredAsrState>,
}

struct DeferredAsrState {
    target: Option<Arc<dyn crate::asr::AudioConsumer>>,
    pending_audio: Vec<u8>,
    attaching: bool,
}

impl DeferredAsrBridge {
    fn new() -> Self {
        Self {
            state: Mutex::new(DeferredAsrState {
                target: None,
                pending_audio: Vec::new(),
                attaching: false,
            }),
        }
    }

    fn attach(&self, target: Arc<dyn crate::asr::AudioConsumer>) -> usize {
        let mut flushed_bytes = 0;
        {
            let mut state = self.state.lock();
            state.attaching = true;
        }

        loop {
            let pending = {
                let mut state = self.state.lock();
                if state.pending_audio.is_empty() {
                    state.target = Some(Arc::clone(&target));
                    state.attaching = false;
                    return flushed_bytes;
                }
                std::mem::take(&mut state.pending_audio)
            };
            flushed_bytes += pending.len();
            target.consume_pcm_chunk(&pending);
        }
    }
}

impl crate::recorder::AudioConsumer for DeferredAsrBridge {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        let target = {
            let mut state = self.state.lock();
            if state.attaching {
                state.pending_audio.extend_from_slice(pcm);
                return;
            }
            if let Some(target) = state.target.as_ref() {
                Some(Arc::clone(target))
            } else {
                state.pending_audio.extend_from_slice(pcm);
                None
            }
        };

        if let Some(target) = target {
            target.consume_pcm_chunk(pcm);
        }
    }
}

#[cfg(test)]
mod style_memory_organize_tests {
    use super::parse_style_memory_candidates;

    #[test]
    fn parses_fenced_json_and_filters_invalid() {
        let reply = r#"```json
[
  {"kind":"habit","text":"少用套话,贴近口语","scopeApp":null},
  {"kind":"habit","text":"  "},
  {"kind":"blocked","text":"亲爱的"},
  {"kind":"replacement","wrong":"代码克斯","right":"Codex"},
  {"kind":"replacement","wrong":"","right":"x"},
  {"kind":"unknown","text":"x"}
]
```"#;
        let out = parse_style_memory_candidates(reply);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].kind, "habit");
        assert_eq!(out[1].kind, "blocked");
        assert_eq!(out[2].wrong.as_deref(), Some("代码克斯"));
    }

    #[test]
    fn returns_empty_on_garbage_or_empty_array() {
        assert!(parse_style_memory_candidates("我不知道你在说什么").is_empty());
        assert!(parse_style_memory_candidates("[]").is_empty());
    }

    #[test]
    fn scope_app_survives_roundtrip() {
        let out = parse_style_memory_candidates(
            r#"[{"kind":"habit","text":"口语一点","scopeApp":"微信"}]"#,
        );
        assert_eq!(out[0].scope_app.as_deref(), Some("微信"));
    }
}
