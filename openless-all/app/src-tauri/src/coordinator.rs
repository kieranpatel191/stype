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
use crate::assistant_hotkey::{AssistantHotkeyError, AssistantHotkeyEvent, AssistantHotkeyMonitor};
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
use crate::qa_hotkey::{QaHotkeyError, QaHotkeyEvent, QaHotkeyMonitor};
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
mod dictation;
mod qa;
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
use qa::{close_qa_panel, handle_qa_hotkey_pressed, QaPhase, QaRewritePreview, QaSessionState};
#[cfg(test)]
use resources::discard_startup_resources_for_session;
use resources::{
    acquire_recording_mute, cancel_active_asr, release_recording_mute,
    selected_microphone_device_name, stop_microphone_preview_monitor, stop_qa_recorder,
    SessionResource, SharedRecordingMuteState,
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
    read_aloud_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    assistant_hotkey: Mutex<Option<AssistantHotkeyMonitor>>,
    screenshot_area_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    screenshot_full_hotkey: Mutex<Option<ComboHotkeyMonitor>>,
    output_length_override_level: Mutex<Option<u8>>,
    /// 翻译模式触发标志。每次 begin_session 重置为 false；modifier-only 翻译键
    /// 在会话早期阶段 toggle 这个 flag；end_session 在调 polish/translate 前读
    /// 这个 flag + translation_target_language 决定走哪条管线。详见 issue #4。
    translation_modifier_seen: AtomicBool,
    translation_modifier_pending_at: Mutex<Option<Instant>>,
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
                    read_aloud_hotkey: Mutex::new(None),
                    assistant_hotkey: Mutex::new(None),
                    screenshot_area_hotkey: Mutex::new(None),
                    screenshot_full_hotkey: Mutex::new(None),
                    output_length_override_level: Mutex::new(None),
                    translation_modifier_seen: AtomicBool::new(false),
                    translation_modifier_pending_at: Mutex::new(None),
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
                read_aloud_hotkey: Mutex::new(None),
                assistant_hotkey: Mutex::new(None),
                screenshot_area_hotkey: Mutex::new(None),
                screenshot_full_hotkey: Mutex::new(None),
                output_length_override_level: Mutex::new(None),
                translation_modifier_seen: AtomicBool::new(false),
                translation_modifier_pending_at: Mutex::new(None),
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
                shutdown: AtomicBool::new(false),
            }),
        }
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
                let model_id =
                    match crate::asr::local::ModelId::from_str(&prefs.local_asr_active_model) {
                        Some(m) => m,
                        None => return,
                    };
                if !crate::asr::local::models::is_downloaded(model_id) {
                    log::info!(
                        "[coord] local ASR preload skipped: model {} not downloaded",
                        model_id.as_str()
                    );
                    return;
                }
                let dir = match crate::asr::local::models::model_dir(model_id) {
                    Ok(d) => d,
                    Err(_) => return,
                };
                let cache = Arc::clone(&inner.local_asr_cache);
                let mid = model_id.as_str().to_string();
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = cache.get_or_load(&mid, &dir) {
                        log::warn!("[coord] local ASR preload failed: {e:#}");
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

    /// 释放当前缓存的本地 ASR 引擎（用户主动点 / 或 删除模型时调）。
    pub fn release_local_asr_engine(&self) {
        self.inner.local_asr_cache.release_now();
    }

    pub fn local_asr_loaded_model(&self) -> Option<String> {
        self.inner.local_asr_cache.loaded_model_id()
    }

    pub fn bind_app(&self, handle: AppHandle) {
        *self.inner.app.lock() = Some(handle);
    }

    /// 让所有 hotkey supervisor loop（dictation / qa / combo / translation /
    /// switch_style / open_app）在下一轮 sleep / poll 后退出。生产场景下进程退出
    /// 一并 reap 所有线程，但 integration test 和未来 RunEvent::Exit 钩子需要
    /// 显式退出路径。审计 3.1.2。
    #[allow(dead_code)]
    pub fn request_shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::SeqCst);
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

    /// 启动 QA hotkey supervisor（issue #118）。和 `start_hotkey_listener` 平行：
    /// 守护线程反复尝试注册（用户可能改了组合键），失败则 3s 后重试。
    pub fn start_qa_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-qa-hotkey-supervisor".into())
            .spawn(move || qa_hotkey_supervisor_loop(inner))
            .ok();
    }

    pub fn stop_qa_hotkey_listener(&self) {
        // QaHotkeyMonitor::drop 在 macOS 底层是 Carbon RemoveEventHotKey，要求主线程。
        // RunEvent::Exit 回调不保证在 AppKit 主线程跑，drop 漏到 tokio worker 上会
        // 触发 macOS dispatch_assert_queue_fail SIGTRAP。包到 run_on_main_thread 让
        // drop 在主线程发生；AppHandle 已 None 时直接 drop（最坏 crash 也是退出时刻）。
        // 详见 issue #169。
        let app = self.inner.app.lock().clone();
        if let Some(app) = app {
            let inner = Arc::clone(&self.inner);
            let _ = app.run_on_main_thread(move || {
                inner.qa_hotkey.lock().take();
            });
        } else {
            self.inner.qa_hotkey.lock().take();
        }
    }

    /// 启动自定义组合键监听器。当 `prefs.hotkey.trigger == Custom` 时，
    /// 代替 modifier-only 的 hotkey monitor。
    pub fn start_combo_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-combo-hotkey-supervisor".into())
            .spawn(move || combo_hotkey_supervisor_loop(inner))
            .ok();
    }

    pub fn stop_combo_hotkey_listener(&self) {
        take_combo_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_translation_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-translation-hotkey-supervisor".into())
            .spawn(move || translation_hotkey_supervisor_loop(inner))
            .ok();
    }

    pub fn stop_translation_hotkey_listener(&self) {
        take_translation_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_switch_style_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-switch-style-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::SwitchStyle))
            .ok();
    }

    pub fn stop_switch_style_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::SwitchStyle);
    }

    pub fn start_open_app_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-open-app-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::OpenApp))
            .ok();
    }

    pub fn stop_open_app_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::OpenApp);
    }

    pub fn start_scene_recognition_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-scene-recognition-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::SceneRecognition))
            .ok();
    }

    pub fn stop_scene_recognition_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::SceneRecognition);
    }

    pub fn start_output_length_level_hotkey_listeners(&self) {
        for level in 1..=7 {
            let inner = Arc::clone(&self.inner);
            std::thread::Builder::new()
                .name(format!(
                    "openless-output-length-level-{level}-hotkey-supervisor"
                ))
                .spawn(move || {
                    action_hotkey_supervisor_loop(inner, ActionHotkeyKind::OutputLengthLevel(level))
                })
                .ok();
        }
    }

    pub fn stop_output_length_level_hotkey_listeners(&self) {
        for level in 1..=7 {
            take_action_hotkey_on_main_thread(
                &self.inner,
                ActionHotkeyKind::OutputLengthLevel(level),
            );
        }
    }

    pub fn start_paste_last_result_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-paste-last-result-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::PasteLastResult))
            .ok();
    }

    pub fn stop_paste_last_result_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::PasteLastResult);
    }

    pub fn start_accept_scene_suggestion_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-accept-scene-suggestion-hotkey-supervisor".into())
            .spawn(move || {
                action_hotkey_supervisor_loop(inner, ActionHotkeyKind::AcceptSceneSuggestion)
            })
            .ok();
    }

    pub fn stop_accept_scene_suggestion_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::AcceptSceneSuggestion);
    }

    pub fn start_raw_mode_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-raw-mode-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::RawMode))
            .ok();
    }

    pub fn start_read_aloud_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-read-aloud-hotkey-supervisor".into())
            .spawn(move || action_hotkey_supervisor_loop(inner, ActionHotkeyKind::ReadAloud))
            .ok();
    }

    pub fn stop_read_aloud_hotkey_listener(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ReadAloud);
    }

    pub fn start_assistant_hotkey_listener(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("openless-assistant-hotkey-supervisor".into())
            .spawn(move || assistant_hotkey_supervisor_loop(inner))
            .ok();
    }

    pub fn stop_assistant_hotkey_listener(&self) {
        take_assistant_hotkey_on_main_thread(&self.inner);
    }

    pub fn start_screenshot_hotkey_listeners(&self) {
        for kind in [
            ActionHotkeyKind::ScreenshotArea,
            ActionHotkeyKind::ScreenshotFull,
        ] {
            let inner = Arc::clone(&self.inner);
            let name = match kind {
                ActionHotkeyKind::ScreenshotArea => "openless-shot-area-hotkey-supervisor",
                _ => "openless-shot-full-hotkey-supervisor",
            };
            let _ = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || action_hotkey_supervisor_loop(inner, kind));
        }
    }

    pub fn stop_screenshot_hotkey_listeners(&self) {
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ScreenshotArea);
        take_action_hotkey_on_main_thread(&self.inner, ActionHotkeyKind::ScreenshotFull);
    }

    pub fn stop_raw_mode_hotkey_listener(&self) {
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
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update combo hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = inner_clone.combo_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding_for_main.clone()) {
                    log::warn!("[coord] update combo hotkey binding 失败: {e}");
                }
                return;
            }
            let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
            match ComboHotkeyMonitor::start(binding_for_main, tx) {
                Ok(monitor) => {
                    *inner_clone.combo_hotkey.lock() = Some(monitor);
                    log::info!(
                        "[coord] combo hotkey listener installed on main thread (via update)"
                    );
                    let bridge_inner = Arc::clone(&inner_clone);
                    std::thread::Builder::new()
                        .name("openless-combo-hotkey-bridge".into())
                        .spawn(move || combo_hotkey_bridge_loop(bridge_inner, rx))
                        .ok();
                }
                Err(e) => {
                    log::warn!("[coord] update combo hotkey binding 失败: {e}");
                }
            }
        });
    }

    /// 用户在设置里改了 QA 组合键时调用。先持久化（由 prefs.set 完成），
    /// 然后通知活着的 monitor 重新注册；monitor 不存在时 supervisor 会自然
    /// 在下一次循环里读到新的 prefs。
    pub fn update_qa_hotkey_binding(&self) {
        let prefs = self.inner.prefs.get();
        let Some(binding) = prefs.qa_hotkey.clone() else {
            // 用户把功能关了 → 直接 drop monitor。drop 也得在主线程，否则 Carbon
            // unregister 会失败/UB。
            let app = self.inner.app.lock().clone();
            if let Some(app) = app {
                let inner_clone = Arc::clone(&self.inner);
                let _ = app.run_on_main_thread(move || {
                    inner_clone.qa_hotkey.lock().take();
                });
            } else {
                self.inner.qa_hotkey.lock().take();
            }
            log::info!("[coord] QA hotkey 已关闭");
            self.update_modifier_shortcut_bindings();
            return;
        };
        if crate::shortcut_binding::legacy_modifier_trigger(&binding).is_some() {
            let app = self.inner.app.lock().clone();
            if let Some(app) = app {
                let inner_clone = Arc::clone(&self.inner);
                let _ = app.run_on_main_thread(move || {
                    inner_clone.qa_hotkey.lock().take();
                });
            } else {
                self.inner.qa_hotkey.lock().take();
            }
            self.update_modifier_shortcut_bindings();
            log::info!("[coord] QA hotkey uses modifier-only listener");
            return;
        }
        self.update_modifier_shortcut_bindings();
        // global-hotkey crate 的 manager.register/unregister 必须主线程跑。
        // 没在主线程会让 Carbon 句柄注册看似成功但事件不派发。
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update QA hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            // 路径 1：当前已有 monitor → 在主线程换绑定。
            if let Some(monitor) = inner_clone.qa_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding_for_main.clone()) {
                    log::warn!("[coord] update QA hotkey binding 失败: {e}");
                }
                return;
            }
            // 路径 2：之前还没装上 → 主线程上重装一次（supervisor 也会重试，
            // 但用户体感更快：set_qa_hotkey 命令一返回，hotkey 立即生效）。
            let (tx, rx) = mpsc::channel::<QaHotkeyEvent>();
            match QaHotkeyMonitor::start(binding_for_main, tx) {
                Ok(monitor) => {
                    *inner_clone.qa_hotkey.lock() = Some(monitor);
                    log::info!("[coord] QA hotkey listener installed on main thread (via update)");
                    let bridge_inner = Arc::clone(&inner_clone);
                    std::thread::Builder::new()
                        .name("openless-qa-hotkey-bridge".into())
                        .spawn(move || qa_hotkey_bridge_loop(bridge_inner, rx))
                        .ok();
                }
                Err(e) => {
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
        {
            take_translation_hotkey_on_main_thread(&self.inner);
            self.update_modifier_shortcut_bindings();
            log::info!("[coord] translation hotkey uses modifier-only listener");
            return Ok(());
        }
        self.update_modifier_shortcut_bindings();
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
        if is_modifier_only_shortcut(&binding) {
            take_assistant_hotkey_on_main_thread(&self.inner);
            log::warn!("[coord] assistant hotkey 使用了不支持的 modifier-only 绑定，已关闭");
            return;
        }
        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update assistant hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = inner_clone.assistant_hotkey.lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding.clone()) {
                    log::warn!("[coord] update assistant hotkey binding 失败: {e}");
                }
                return;
            }
            let (tx, rx) = mpsc::channel::<AssistantHotkeyEvent>();
            match AssistantHotkeyMonitor::start(binding, tx) {
                Ok(monitor) => {
                    *inner_clone.assistant_hotkey.lock() = Some(monitor);
                    let bridge_inner = Arc::clone(&inner_clone);
                    std::thread::Builder::new()
                        .name("openless-assistant-hotkey-bridge".into())
                        .spawn(move || assistant_hotkey_bridge_loop(bridge_inner, rx))
                        .ok();
                }
                Err(e) => {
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
        if is_modifier_only_shortcut(&binding) {
            take_action_hotkey_on_main_thread(&self.inner, kind);
            log::warn!("[coord] action hotkey {kind:?} 使用了不支持的 modifier-only 绑定，已关闭");
            return;
        }

        let app = self.inner.app.lock().clone();
        let Some(app) = app else {
            log::warn!("[coord] update action hotkey binding: AppHandle 未 bind，跳过");
            return;
        };
        let inner_clone = Arc::clone(&self.inner);
        let _ = app.run_on_main_thread(move || {
            if let Some(monitor) = action_hotkey_slot(&inner_clone, kind).lock().as_ref() {
                if let Err(e) = monitor.update_binding(binding.clone()) {
                    log::warn!("[coord] update action hotkey {kind:?} binding 失败: {e}");
                }
                return;
            }
            let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
            match ComboHotkeyMonitor::start(binding, tx) {
                Ok(monitor) => {
                    *action_hotkey_slot(&inner_clone, kind).lock() = Some(monitor);
                    let bridge_inner = Arc::clone(&inner_clone);
                    std::thread::Builder::new()
                        .name(action_hotkey_bridge_thread_name(kind).into())
                        .spawn(move || action_hotkey_bridge_loop(bridge_inner, rx, kind))
                        .ok();
                }
                Err(e) => log::warn!("[coord] update action hotkey {kind:?} binding 失败: {e}"),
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
        if let Some(monitor) = self.inner.hotkey.lock().as_ref() {
            monitor.update_binding(binding);
            return;
        }
        let (tx, rx) = mpsc::channel::<HotkeyEvent>();
        match HotkeyMonitor::start(binding, tx) {
            Ok(monitor) => {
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
        if self.inner.state.lock().phase == SessionPhase::Starting {
            request_stop_during_starting(&self.inner, "manual stop");
            return Ok(());
        }
        end_session(&self.inner).await
    }

    pub fn cancel_dictation(&self) {
        cancel_session(&self.inner);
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

// ─────────────────────────── hotkey bridging ───────────────────────────

fn hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    let capability = HotkeyMonitor::capability();
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let prefs = inner.prefs.get();

        if inner.hotkey.lock().is_some() {
            return;
        }
        if !matches!(
            crate::permissions::check_accessibility(),
            crate::permissions::PermissionStatus::Granted
        ) {
            *inner.hotkey_status.lock() = HotkeyStatus {
                adapter: capability.adapter,
                state: HotkeyStatusState::Failed,
                message: Some("等待辅助功能权限授权".into()),
                last_error: None,
            };
            std::thread::sleep(std::time::Duration::from_secs(3));
            continue;
        }
        *inner.hotkey_status.lock() = HotkeyStatus {
            adapter: capability.adapter,
            state: HotkeyStatusState::Starting,
            message: Some(format!("正在安装全局快捷键监听（第 {} 次）", attempts + 1)),
            last_error: None,
        };
        let (tx, rx) = mpsc::channel::<HotkeyEvent>();
        let trigger = crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey)
            .unwrap_or(crate::types::HotkeyTrigger::Custom);
        let binding = crate::types::HotkeyBinding {
            trigger,
            mode: prefs.hotkey.mode,
            keys: None,
        };
        match HotkeyMonitor::start(binding, tx) {
            Ok(monitor) => {
                let adapter = monitor.kind();
                *inner.hotkey.lock() = Some(monitor);
                if let Some(monitor) = inner.hotkey.lock().as_ref() {
                    let (qa_trigger, translation_trigger) = modifier_shortcut_triggers(&inner);
                    monitor.update_modifier_shortcuts(qa_trigger, translation_trigger);
                }
                *inner.hotkey_status.lock() = HotkeyStatus {
                    adapter,
                    state: HotkeyStatusState::Installed,
                    message: Some(format!("{} 已安装", adapter.display_name())),
                    last_error: None,
                };
                log::info!(
                    "[coord] hotkey listener installed (after {} attempt(s))",
                    attempts + 1
                );
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name("openless-hotkey-bridge".into())
                    .spawn(move || hotkey_bridge_loop(inner_clone, rx))
                    .ok();
                return;
            }
            Err(e) => {
                attempts += 1;
                let error_message = e.message.clone();
                *inner.hotkey_status.lock() = HotkeyStatus {
                    adapter: capability.adapter,
                    state: HotkeyStatusState::Failed,
                    message: Some(error_message.clone()),
                    last_error: Some(e),
                };
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] hotkey listener attempt #{attempts} failed: {}; retrying in 3s",
                        error_message
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

// ─────────────────────────── QA hotkey supervisor ───────────────────────────

fn qa_hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        // 用户已经把 QA 关掉就睡着等 prefs 改动；改动通过 update_qa_hotkey_binding 唤醒。
        let binding = match inner.prefs.get().qa_hotkey.clone() {
            Some(b) => b,
            None => {
                inner.qa_hotkey.lock().take();
                std::thread::sleep(std::time::Duration::from_secs(5));
                continue;
            }
        };
        if crate::shortcut_binding::legacy_modifier_trigger(&binding).is_some() {
            inner.qa_hotkey.lock().take();
            if let Some(monitor) = inner.hotkey.lock().as_ref() {
                let (qa_trigger, translation_trigger) = modifier_shortcut_triggers(&inner);
                monitor.update_modifier_shortcuts(qa_trigger, translation_trigger);
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        if inner.qa_hotkey.lock().is_some() {
            // 已注册成功 → 不重复装；睡 5s 复查（ binding 变化由 update 路径手动触发 ）。
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        // global-hotkey crate 在 macOS 走 Carbon RegisterEventHotKey，要求 manager
        // 在主线程构造，否则 register() 看起来 Ok 但事件根本不会派发——这是 issue #118
        // PR #119 第一版漏掉的关键步骤，导致用户按了 hotkey 完全无反应。这里通过
        // run_on_main_thread 把 QaHotkeyMonitor::start 跳到主线程跑，结果再回 channel。
        let app = inner.app.lock().clone();
        let app = match app {
            Some(a) => a,
            None => {
                // 启动期 AppHandle 还没 bind，再等。
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        let (tx, rx) = mpsc::channel::<QaHotkeyEvent>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<QaHotkeyMonitor, QaHotkeyError>>(1);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            let result = QaHotkeyMonitor::start(binding_for_main, tx);
            let _ = init_tx.send(result);
        });

        // run_on_main_thread 是 fire-and-forget；等主线程跑完结果回来。给 5s 上限避免
        // 主线程繁忙时 supervisor 永久阻塞。
        let init_result = match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] QA hotkey 第 {attempts} 次注册超时（主线程未回执）；3s 后重试"
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
        };

        match init_result {
            Ok(monitor) => {
                *inner.qa_hotkey.lock() = Some(monitor);
                log::info!(
                    "[coord] QA hotkey listener installed on main thread (after {} attempt(s))",
                    attempts + 1
                );
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name("openless-qa-hotkey-bridge".into())
                    .spawn(move || qa_hotkey_bridge_loop(inner_clone, rx))
                    .ok();
                attempts = 0;
            }
            Err(e) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!("[coord] QA hotkey 第 {attempts} 次注册失败: {e}; 3s 后重试");
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn qa_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<QaHotkeyEvent>) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        let inner_cloned = Arc::clone(&inner);
        match evt {
            QaHotkeyEvent::Pressed => {
                async_runtime::spawn(async move { handle_qa_hotkey_pressed(&inner_cloned).await });
            }
        }
    }
}

fn assistant_hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let binding = match inner.prefs.get().assistant_hotkey {
            Some(binding) => binding,
            None => {
                take_assistant_hotkey_on_main_thread(&inner);
                std::thread::sleep(std::time::Duration::from_secs(5));
                continue;
            }
        };
        if is_modifier_only_shortcut(&binding) {
            take_assistant_hotkey_on_main_thread(&inner);
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }
        if inner.assistant_hotkey.lock().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }
        let app = match inner.app.lock().clone() {
            Some(app) => app,
            None => {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };
        let (tx, rx) = mpsc::channel::<AssistantHotkeyEvent>();
        let (init_tx, init_rx) =
            mpsc::sync_channel::<Result<AssistantHotkeyMonitor, AssistantHotkeyError>>(1);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            let result = AssistantHotkeyMonitor::start(binding_for_main, tx);
            let _ = init_tx.send(result);
        });
        let init_result = match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!("[coord] assistant hotkey 第 {attempts} 次注册超时；3s 后重试");
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
        };
        match init_result {
            Ok(monitor) => {
                *inner.assistant_hotkey.lock() = Some(monitor);
                log::info!(
                    "[coord] assistant hotkey listener installed on main thread (after {} attempt(s))",
                    attempts + 1
                );
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name("openless-assistant-hotkey-bridge".into())
                    .spawn(move || assistant_hotkey_bridge_loop(inner_clone, rx))
                    .ok();
                attempts = 0;
            }
            Err(e) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!("[coord] assistant hotkey 第 {attempts} 次注册失败: {e}; 3s 后重试");
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn assistant_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<AssistantHotkeyEvent>) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        let inner_cloned = Arc::clone(&inner);
        async_runtime::spawn(
            async move { handle_assistant_hotkey_event(&inner_cloned, evt).await },
        );
    }
}

// ─────────────────────────── combo hotkey supervisor ───────────────────────────

fn combo_hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        // 读当前 prefs
        let prefs = inner.prefs.get();
        if crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey).is_some() {
            // 不是 Custom → 睡着等 prefs 改动
            take_combo_hotkey_on_main_thread(&inner);
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        let binding = prefs.dictation_hotkey.clone();
        if is_unconfigured_shortcut(&binding) {
            take_combo_hotkey_on_main_thread(&inner);
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        if inner.combo_hotkey.lock().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        let app = inner.app.lock().clone();
        let app = match app {
            Some(a) => a,
            None => {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
        let (init_tx, init_rx) =
            mpsc::sync_channel::<Result<ComboHotkeyMonitor, ComboHotkeyError>>(1);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            let result = ComboHotkeyMonitor::start(binding_for_main, tx);
            let _ = init_tx.send(result);
        });

        let init_result = match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] combo hotkey 第 {attempts} 次注册超时（主线程未回执）；3s 后重试"
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
        };

        match init_result {
            Ok(monitor) => {
                *inner.combo_hotkey.lock() = Some(monitor);
                log::info!(
                    "[coord] combo hotkey listener installed on main thread (after {} attempt(s))",
                    attempts + 1
                );
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name("openless-combo-hotkey-bridge".into())
                    .spawn(move || combo_hotkey_bridge_loop(inner_clone, rx))
                    .ok();
                attempts = 0;
            }
            Err(e) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!("[coord] combo hotkey 第 {attempts} 次注册失败: {e}; 3s 后重试");
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn combo_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<ComboHotkeyEvent>) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        let inner_cloned = Arc::clone(&inner);
        match evt {
            ComboHotkeyEvent::Pressed => {
                async_runtime::spawn(async move { handle_pressed_edge(&inner_cloned).await });
            }
            ComboHotkeyEvent::Released => {
                async_runtime::spawn(async move { handle_released_edge(&inner_cloned).await });
            }
        }
    }
}

fn install_pending_snippet_hotkeys(inner: &Arc<Inner>, id: String) {
    let Some(app) = inner.app.lock().clone() else {
        log::warn!("[snippets] pending snippet hotkeys skipped: AppHandle 未 bind");
        return;
    };
    let inner_for_main = Arc::clone(inner);
    let _ = app.run_on_main_thread(move || {
        pending_snippet_hotkey_slot(&inner_for_main, PendingSnippetHotkeyAction::Confirm)
            .lock()
            .take();
        pending_snippet_hotkey_slot(&inner_for_main, PendingSnippetHotkeyAction::Dismiss)
            .lock()
            .take();
        install_pending_snippet_hotkey_on_main(
            &inner_for_main,
            &id,
            PendingSnippetHotkeyAction::Confirm,
            "ArrowRight",
        );
        install_pending_snippet_hotkey_on_main(
            &inner_for_main,
            &id,
            PendingSnippetHotkeyAction::Dismiss,
            "ArrowLeft",
        );
    });
}

fn install_pending_snippet_hotkey_on_main(
    inner: &Arc<Inner>,
    id: &str,
    action: PendingSnippetHotkeyAction,
    primary: &str,
) {
    let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
    let binding = ShortcutBinding {
        primary: primary.into(),
        modifiers: Vec::new(),
    };
    match ComboHotkeyMonitor::start(binding, tx) {
        Ok(monitor) => {
            *pending_snippet_hotkey_slot(inner, action).lock() = Some(monitor);
            let bridge_inner = Arc::clone(inner);
            let bridge_id = id.to_string();
            std::thread::Builder::new()
                .name(pending_snippet_hotkey_bridge_thread_name(action).into())
                .spawn(move || {
                    pending_snippet_hotkey_bridge_loop(bridge_inner, rx, bridge_id, action)
                })
                .ok();
            log::info!("[snippets] pending snippet hotkey installed action={action:?}");
        }
        Err(e) => {
            log::warn!("[snippets] pending snippet hotkey register failed action={action:?}: {e}");
        }
    }
}

fn pending_snippet_hotkey_bridge_loop(
    inner: Arc<Inner>,
    rx: mpsc::Receiver<ComboHotkeyEvent>,
    id: String,
    action: PendingSnippetHotkeyAction,
) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        if !matches!(evt, ComboHotkeyEvent::Pressed) {
            continue;
        }
        let still_current = inner
            .pending_snippet_confirmation
            .lock()
            .as_ref()
            .map(|pending| pending.payload.id == id)
            .unwrap_or(false);
        if !still_current {
            return;
        }
        let result = match action {
            PendingSnippetHotkeyAction::Confirm => {
                confirm_pending_snippet(&inner, &id).map(|_| "confirmed")
            }
            PendingSnippetHotkeyAction::Dismiss => {
                dismiss_pending_snippet(&inner, &id).map(|_| "dismissed")
            }
        };
        if let Err(err) = result {
            log::warn!("[snippets] pending snippet hotkey action failed: {err}");
        }
        return;
    }
}

fn clear_pending_snippet_hotkeys(inner: &Arc<Inner>) {
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            pending_snippet_hotkey_slot(&inner, PendingSnippetHotkeyAction::Confirm)
                .lock()
                .take();
            pending_snippet_hotkey_slot(&inner, PendingSnippetHotkeyAction::Dismiss)
                .lock()
                .take();
        });
    } else {
        pending_snippet_hotkey_slot(inner, PendingSnippetHotkeyAction::Confirm)
            .lock()
            .take();
        pending_snippet_hotkey_slot(inner, PendingSnippetHotkeyAction::Dismiss)
            .lock()
            .take();
    }
}

fn emit_snippet_confirmation_resolved(inner: &Arc<Inner>, id: &str, status: &str) {
    if let Some(app) = inner.app.lock().clone() {
        let payload = serde_json::json!({ "id": id, "status": status });
        let _ = app.emit("snippet:confirmation-resolved", payload);
    }
}

fn pending_snippet_hotkey_slot(
    inner: &Arc<Inner>,
    action: PendingSnippetHotkeyAction,
) -> &Mutex<Option<ComboHotkeyMonitor>> {
    match action {
        PendingSnippetHotkeyAction::Confirm => &inner.pending_snippet_confirm_hotkey,
        PendingSnippetHotkeyAction::Dismiss => &inner.pending_snippet_dismiss_hotkey,
    }
}

fn pending_snippet_hotkey_bridge_thread_name(action: PendingSnippetHotkeyAction) -> &'static str {
    match action {
        PendingSnippetHotkeyAction::Confirm => "openless-pending-snippet-confirm-hotkey-bridge",
        PendingSnippetHotkeyAction::Dismiss => "openless-pending-snippet-dismiss-hotkey-bridge",
    }
}

fn translation_hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let binding = inner.prefs.get().translation_hotkey;
        if is_builtin_translation_shift(&binding)
            || crate::shortcut_binding::legacy_modifier_trigger(&binding).is_some()
        {
            take_translation_hotkey_on_main_thread(&inner);
            if let Some(monitor) = inner.hotkey.lock().as_ref() {
                let (qa_trigger, translation_trigger) = modifier_shortcut_triggers(&inner);
                monitor.update_modifier_shortcuts(qa_trigger, translation_trigger);
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        if inner.translation_hotkey.lock().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        let app = match inner.app.lock().clone() {
            Some(a) => a,
            None => {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
        let (init_tx, init_rx) =
            mpsc::sync_channel::<Result<ComboHotkeyMonitor, ComboHotkeyError>>(1);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            let result = ComboHotkeyMonitor::start(binding_for_main, tx);
            let _ = init_tx.send(result);
        });

        let init_result = match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
        };

        match init_result {
            Ok(monitor) => {
                *inner.translation_hotkey.lock() = Some(monitor);
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name("openless-translation-hotkey-bridge".into())
                    .spawn(move || translation_hotkey_bridge_loop(inner_clone, rx))
                    .ok();
                attempts = 0;
            }
            Err(e) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] translation hotkey 第 {attempts} 次注册失败: {e}; 3s 后重试"
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn update_translation_hotkey_on_main_thread(
    inner: Arc<Inner>,
    binding: crate::types::ShortcutBinding,
) -> Result<(), ComboHotkeyError> {
    if let Some(monitor) = inner.translation_hotkey.lock().as_ref() {
        return monitor.update_binding(binding);
    }
    let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
    let monitor = ComboHotkeyMonitor::start(binding, tx)?;
    *inner.translation_hotkey.lock() = Some(monitor);
    let bridge_inner = Arc::clone(&inner);
    std::thread::Builder::new()
        .name("openless-translation-hotkey-bridge".into())
        .spawn(move || translation_hotkey_bridge_loop(bridge_inner, rx))
        .map_err(|e| ComboHotkeyError::RegisterFailed(format!("spawn bridge thread: {e}")))?;
    Ok(())
}

fn translation_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<ComboHotkeyEvent>) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        let inner_cloned = Arc::clone(&inner);
        match evt {
            ComboHotkeyEvent::Pressed => {
                async_runtime::spawn(async move {
                    handle_translation_hotkey_pressed_edge(&inner_cloned).await
                });
            }
            ComboHotkeyEvent::Released => {
                async_runtime::spawn(async move {
                    handle_translation_hotkey_released_edge(&inner_cloned).await
                });
            }
        }
    }
}

fn action_hotkey_supervisor_loop(inner: Arc<Inner>, kind: ActionHotkeyKind) {
    let mut attempts: u32 = 0;
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let binding = action_hotkey_binding(&inner, kind);
        if is_modifier_only_shortcut(&binding) {
            take_action_hotkey_on_main_thread(&inner, kind);
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        if action_hotkey_slot(&inner, kind).lock().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }

        let app = match inner.app.lock().clone() {
            Some(a) => a,
            None => {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
        let (init_tx, init_rx) =
            mpsc::sync_channel::<Result<ComboHotkeyMonitor, ComboHotkeyError>>(1);
        let binding_for_main = binding.clone();
        let _ = app.run_on_main_thread(move || {
            let result = ComboHotkeyMonitor::start(binding_for_main, tx);
            let _ = init_tx.send(result);
        });

        let init_result = match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] action hotkey {kind:?} 第 {attempts} 次注册超时；3s 后重试"
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
        };

        match init_result {
            Ok(monitor) => {
                *action_hotkey_slot(&inner, kind).lock() = Some(monitor);
                log::info!(
                    "[coord] action hotkey {kind:?} listener installed after {} attempt(s)",
                    attempts + 1
                );
                let inner_clone = Arc::clone(&inner);
                std::thread::Builder::new()
                    .name(action_hotkey_bridge_thread_name(kind).into())
                    .spawn(move || action_hotkey_bridge_loop(inner_clone, rx, kind))
                    .ok();
                attempts = 0;
            }
            Err(e) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] action hotkey {kind:?} 第 {attempts} 次注册失败: {e}; 3s 后重试"
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn action_hotkey_bridge_loop(
    inner: Arc<Inner>,
    rx: mpsc::Receiver<ComboHotkeyEvent>,
    kind: ActionHotkeyKind,
) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        if matches!(evt, ComboHotkeyEvent::Pressed) {
            handle_action_hotkey_pressed(&inner, kind);
        }
    }
}

fn handle_action_hotkey_pressed(inner: &Arc<Inner>, kind: ActionHotkeyKind) {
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

fn paste_last_result_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
    let status = insert_reusable_text(inner, &latest_reusable_history_text(inner)?)?;
    log::info!("[coord] paste last result hotkey status={status:?}");
    Ok(())
}

async fn accept_latest_scene_suggestion_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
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

fn restore_latest_raw_from_hotkey(inner: &Arc<Inner>) -> Result<(), String> {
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
enum RewriteFocusPolicy {
    CurrentFocus,
    RestoreOriginal(Option<usize>),
}

fn source_front_app_label(source: &DictationSession) -> Option<String> {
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

async fn rewrite_history_session_with_pack(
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
struct CorrectedManualRewriteInput {
    text: String,
    correction_rules: Vec<crate::types::CorrectionRule>,
    personal_term_correction_count: usize,
    personal_term_corrections: Vec<crate::types::PersonalTermCorrection>,
}

fn corrected_manual_rewrite_input(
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

fn append_manual_rewrite_history(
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

fn source_recorded_app_context(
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

fn activate_style_pack_for_hotkey(inner: &Arc<Inner>, id: &str) -> Result<StylePack, String> {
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

struct PendingSnippetFallbackPlan {
    source: DictationSession,
    pack: StylePack,
    scene_route: Option<SceneRecognitionRouteSnapshot>,
}

async fn resume_pending_snippet_fallback(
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

fn pending_snippet_fallback_plan(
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

fn pending_snippet_base_pack(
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

fn pending_snippet_route_text(inner: &Arc<Inner>, pending: &PendingSnippetConfirmation) -> String {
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

fn pending_snippet_selected_pack(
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

fn pending_snippet_source_session(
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

fn style_pack_snapshot_for_id(inner: &Arc<Inner>, id: &str) -> Option<StylePackSessionSnapshot> {
    inner
        .style_packs
        .get(id)
        .ok()
        .map(|pack| StylePackSessionSnapshot::from_pack(&pack))
}

fn latest_scene_suggestion_session(inner: &Arc<Inner>) -> Result<DictationSession, String> {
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

fn latest_raw_restorable_session(inner: &Arc<Inner>) -> Result<DictationSession, String> {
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

fn insert_reusable_text(inner: &Arc<Inner>, text: &str) -> Result<InsertStatus, String> {
    if text.trim().is_empty() {
        return Err("没有可插入的文本".into());
    }
    let prefs = inner.prefs.get();
    Ok(inner.inserter.insert(
        text,
        prefs.restore_clipboard_after_paste,
        prefs.paste_shortcut,
    ))
}

fn reusable_snippet_text_by_id(inner: &Arc<Inner>, id: &str) -> Result<String, String> {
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

fn confirm_pending_snippet(inner: &Arc<Inner>, id: &str) -> Result<InsertStatus, String> {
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

fn dismiss_pending_snippet(inner: &Arc<Inner>, id: &str) -> Result<(), String> {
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

fn latest_reusable_history_text(inner: &Arc<Inner>) -> Result<String, String> {
    let sessions = inner.history.list().map_err(|e| e.to_string())?;
    reusable_history_text_from_sessions(&sessions).ok_or_else(|| "没有可粘贴的上次结果".to_string())
}

fn reusable_history_text_by_id(inner: &Arc<Inner>, id: &str) -> Result<String, String> {
    let sessions = inner.history.list().map_err(|e| e.to_string())?;
    sessions
        .iter()
        .find(|session| session.id == id)
        .and_then(reusable_history_text)
        .ok_or_else(|| "没有找到可插入的历史结果".to_string())
}

fn reusable_history_text_from_sessions(sessions: &[DictationSession]) -> Option<String> {
    sessions.iter().find_map(reusable_history_text)
}

fn reusable_history_text(session: &DictationSession) -> Option<String> {
    if matches!(session.insert_status, InsertStatus::Failed) || session.final_text.trim().is_empty()
    {
        return None;
    }
    Some(session.final_text.clone())
}

fn set_output_length_override_level(inner: &Arc<Inner>, level: u8) {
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

fn output_length_level_label(level: u8) -> &'static str {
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

fn take_output_length_hotkey_adjustment(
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

fn scene_recognition_hotkey_target_mode(current: SceneRecognitionMode) -> SceneRecognitionMode {
    if current == SceneRecognitionMode::Auto {
        SceneRecognitionMode::Off
    } else {
        SceneRecognitionMode::Auto
    }
}

fn cycle_scene_recognition_mode(inner: &Arc<Inner>) {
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

fn switch_to_previous_style(inner: &Arc<Inner>) {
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

fn take_combo_hotkey_on_main_thread(inner: &Arc<Inner>) {
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            inner.combo_hotkey.lock().take();
        });
    } else {
        inner.combo_hotkey.lock().take();
    }
}

fn take_translation_hotkey_on_main_thread(inner: &Arc<Inner>) {
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            inner.translation_hotkey.lock().take();
        });
    } else {
        inner.translation_hotkey.lock().take();
    }
}

fn take_assistant_hotkey_on_main_thread(inner: &Arc<Inner>) {
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            inner.assistant_hotkey.lock().take();
        });
    } else {
        inner.assistant_hotkey.lock().take();
    }
}

fn take_action_hotkey_on_main_thread(inner: &Arc<Inner>, kind: ActionHotkeyKind) {
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            action_hotkey_slot(&inner, kind).lock().take();
        });
    } else {
        action_hotkey_slot(inner, kind).lock().take();
    }
}

fn action_hotkey_slot(
    inner: &Arc<Inner>,
    kind: ActionHotkeyKind,
) -> &Mutex<Option<ComboHotkeyMonitor>> {
    match kind {
        ActionHotkeyKind::SwitchStyle => &inner.switch_style_hotkey,
        ActionHotkeyKind::OpenApp => &inner.open_app_hotkey,
        ActionHotkeyKind::SceneRecognition => &inner.scene_recognition_hotkey,
        ActionHotkeyKind::OutputLengthLevel(level) => {
            &inner.output_length_level_hotkeys[output_length_level_index(level)]
        }
        ActionHotkeyKind::PasteLastResult => &inner.paste_last_result_hotkey,
        ActionHotkeyKind::AcceptSceneSuggestion => &inner.accept_scene_suggestion_hotkey,
        ActionHotkeyKind::RawMode => &inner.raw_mode_hotkey,
        ActionHotkeyKind::ReadAloud => &inner.read_aloud_hotkey,
        ActionHotkeyKind::ScreenshotArea => &inner.screenshot_area_hotkey,
        ActionHotkeyKind::ScreenshotFull => &inner.screenshot_full_hotkey,
    }
}

fn action_hotkey_binding(
    inner: &Arc<Inner>,
    kind: ActionHotkeyKind,
) -> crate::types::ShortcutBinding {
    let prefs = inner.prefs.get();
    match kind {
        ActionHotkeyKind::SwitchStyle => prefs.switch_style_hotkey,
        ActionHotkeyKind::OpenApp => prefs.open_app_hotkey,
        ActionHotkeyKind::SceneRecognition => prefs.scene_recognition_hotkey,
        ActionHotkeyKind::OutputLengthLevel(level) => prefs
            .output_length_level_hotkeys
            .get(output_length_level_index(level))
            .cloned()
            .unwrap_or_else(|| crate::types::ShortcutBinding {
                primary: String::new(),
                modifiers: Vec::new(),
            }),
        ActionHotkeyKind::PasteLastResult => prefs.paste_last_result_hotkey,
        ActionHotkeyKind::AcceptSceneSuggestion => prefs.accept_scene_suggestion_hotkey,
        ActionHotkeyKind::RawMode => prefs.raw_mode_hotkey,
        ActionHotkeyKind::ReadAloud => prefs.read_aloud_hotkey,
        ActionHotkeyKind::ScreenshotArea => prefs.screenshot_area_hotkey,
        ActionHotkeyKind::ScreenshotFull => prefs.screenshot_full_hotkey,
    }
}

fn is_modifier_only_shortcut(binding: &crate::types::ShortcutBinding) -> bool {
    binding.modifiers.is_empty()
        && (binding.primary.eq_ignore_ascii_case("shift")
            || crate::shortcut_binding::legacy_modifier_trigger(binding).is_some())
}

fn is_unconfigured_shortcut(binding: &crate::types::ShortcutBinding) -> bool {
    binding.primary.trim().is_empty()
}

fn action_hotkey_bridge_thread_name(kind: ActionHotkeyKind) -> &'static str {
    match kind {
        ActionHotkeyKind::SwitchStyle => "openless-switch-style-hotkey-bridge",
        ActionHotkeyKind::OpenApp => "openless-open-app-hotkey-bridge",
        ActionHotkeyKind::SceneRecognition => "openless-scene-recognition-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(1) => "openless-output-length-level-1-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(2) => "openless-output-length-level-2-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(3) => "openless-output-length-level-3-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(4) => "openless-output-length-level-4-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(5) => "openless-output-length-level-5-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(6) => "openless-output-length-level-6-hotkey-bridge",
        ActionHotkeyKind::OutputLengthLevel(_) => "openless-output-length-level-7-hotkey-bridge",
        ActionHotkeyKind::PasteLastResult => "openless-paste-last-result-hotkey-bridge",
        ActionHotkeyKind::AcceptSceneSuggestion => "openless-accept-scene-suggestion-hotkey-bridge",
        ActionHotkeyKind::RawMode => "openless-raw-mode-hotkey-bridge",
        ActionHotkeyKind::ReadAloud => "openless-read-aloud-hotkey-bridge",
        ActionHotkeyKind::ScreenshotArea => "openless-shot-area-hotkey-bridge",
        ActionHotkeyKind::ScreenshotFull => "openless-shot-full-hotkey-bridge",
    }
}

fn output_length_level_index(level: u8) -> usize {
    level.clamp(1, 7) as usize - 1
}

fn empty_output_length_level_hotkey_slots() -> Vec<Mutex<Option<ComboHotkeyMonitor>>> {
    (0..7).map(|_| Mutex::new(None)).collect()
}

fn is_builtin_translation_shift(binding: &crate::types::ShortcutBinding) -> bool {
    binding.modifiers.is_empty() && binding.primary.eq_ignore_ascii_case("shift")
}

fn modifier_shortcut_triggers(
    inner: &Arc<Inner>,
) -> (
    Option<crate::types::HotkeyTrigger>,
    Option<crate::types::HotkeyTrigger>,
) {
    let prefs = inner.prefs.get();
    let qa_trigger = prefs
        .qa_hotkey
        .as_ref()
        .and_then(crate::shortcut_binding::legacy_modifier_trigger);
    let translation_trigger = if is_builtin_translation_shift(&prefs.translation_hotkey) {
        None
    } else {
        crate::shortcut_binding::legacy_modifier_trigger(&prefs.translation_hotkey)
    };
    (qa_trigger, translation_trigger)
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
        log::info!("[coord] translation modifier pending before next session");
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
            log::info!("[coord] translation modifier pending cancelled before next session");
        } else {
            *pending_at = Some(Instant::now());
            log::info!("[coord] translation modifier pending before next session");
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
        if mode == HotkeyMode::Toggle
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
    if mode == HotkeyMode::Hold {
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
fn is_keyless_local_asr_provider(id: &str) -> bool {
    if crate::asr::local::is_local_qwen3(id) {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        crate::asr::local::foundry::is_foundry_local_whisper(id)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        false
    }
}

#[cfg(target_os = "macos")]
fn ensure_local_qwen3_model_ready() -> Result<(), String> {
    let prefs = || -> Result<crate::types::UserPreferences, String> {
        // 这里没法拿到 inner，直接读 preferences.json 即可（Coordinator 写盘后总是同步的）。
        crate::persistence::PreferencesStore::new()
            .map_err(|e| e.to_string())
            .map(|s| s.get())
    }()?;
    let model_id = crate::asr::local::ModelId::from_str(&prefs.local_asr_active_model)
        .ok_or_else(|| format!("未知的本地模型 id: {}", prefs.local_asr_active_model))?;
    if !crate::asr::local::models::is_downloaded(model_id) {
        return Err(format!(
            "本地模型 {} 未下载完整，请到 设置 → 模型设置 中下载",
            model_id.as_str()
        ));
    }
    Ok(())
}

/// 一次 dictation 结束后，按 prefs.local_asr_keep_loaded_secs 决定何时释放
/// 内存里的 Qwen3-ASR 引擎。0 = 立即释放；其它值 = sleep N 秒后看 last_used。
/// 多次会话叠加多个 sleep 任务，每个独立 check：只要中间又被使用过就跳过释放。
fn schedule_local_asr_release(inner: &Arc<Inner>) {
    let keep_secs = inner.prefs.get().local_asr_keep_loaded_secs;
    let cache = Arc::clone(&inner.local_asr_cache);
    if keep_secs == 0 {
        cache.release_now();
        return;
    }
    let dur = std::time::Duration::from_secs(keep_secs as u64);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(dur).await;
        cache.release_if_idle(dur);
    });
}

#[cfg(target_os = "windows")]
fn foundry_local_asr_release_keep_secs(inner: &Arc<Inner>) -> u32 {
    inner.prefs.get().foundry_local_asr_keep_loaded_secs
}

#[cfg(target_os = "windows")]
fn foundry_release_session_is_current(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    inner.state.lock().session_id == session_id
}

#[cfg(target_os = "windows")]
fn schedule_foundry_local_asr_release(inner: &Arc<Inner>, session_id: SessionId) {
    let keep_secs = foundry_local_asr_release_keep_secs(inner);
    let runtime = Arc::clone(&inner.foundry_local_runtime);
    let inner = Arc::clone(inner);
    tauri::async_runtime::spawn(async move {
        if keep_secs > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(keep_secs as u64)).await;
        }
        if !foundry_release_session_is_current(&inner, session_id) {
            return;
        }
        if let Err(error) = runtime.release_now().await {
            log::warn!("[foundry-asr] scheduled release failed: {error:#}");
        }
    });
}

#[cfg(target_os = "macos")]
fn qwen_force_language_for_working_languages(working_languages: &[String]) -> Option<String> {
    if working_languages.len() != 1 {
        return None;
    }
    let normalized = match working_languages[0].trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-tw" | "zh-hk" | "zh-hant" | "chinese" => "Chinese",
        "en" | "en-us" | "en-gb" | "english" => "English",
        "ja" | "ja-jp" | "japanese" => "Japanese",
        "ko" | "ko-kr" | "korean" => "Korean",
        "fr" | "french" => "French",
        "de" | "german" => "German",
        "es" | "spanish" => "Spanish",
        "ru" | "russian" => "Russian",
        _ => return None,
    };
    let supported = crate::asr::local::QwenAsrEngine::supported_languages();
    supported
        .into_iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(normalized))
}

#[cfg(target_os = "macos")]
async fn build_local_qwen3(
    inner: &Arc<Inner>,
) -> anyhow::Result<Arc<crate::asr::local::LocalQwenAsr>> {
    let prefs = inner.prefs.get();
    let model_id = crate::asr::local::ModelId::from_str(&prefs.local_asr_active_model)
        .ok_or_else(|| anyhow::anyhow!("未知本地模型 id: {}", prefs.local_asr_active_model))?;
    let dir = crate::asr::local::models::model_dir(model_id)?;
    let app = inner
        .app
        .lock()
        .clone()
        .ok_or_else(|| anyhow::anyhow!("AppHandle 未绑定"))?;
    let prompt = crate::asr::whisper::build_prompt_from_phrases(&asr_guidance_phrases(inner));
    let force_language = qwen_force_language_for_working_languages(&prefs.working_languages);
    // 走缓存：如果已有同 id 的引擎在内存里就直接复用，避免每次会话都重加载
    // 1.2GB+ 模型。第一次加载阻塞数秒，spawn_blocking 不卡 tokio runtime。
    let cache = Arc::clone(&inner.local_asr_cache);
    let mid = model_id.as_str().to_string();
    let engine = tauri::async_runtime::spawn_blocking(move || cache.get_or_load(&mid, &dir))
        .await
        .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;
    Ok(Arc::new(crate::asr::local::LocalQwenAsr::new(
        app,
        engine,
        prompt,
        force_language,
    )))
}

/// `whisper` 是 OpenAI 原生；`siliconflow` / `zhipu` / `groq` 都暴露
/// OpenAI 兼容的 `/audio/transcriptions`，统一走 `WhisperBatchASR`。
/// 新增 OpenAI 兼容 ASR 时只需在这里加一项。
///
/// 注：DashScope 的 Qwen3-ASR-Flash 不在此列——它用 MultiModalConversation
/// (messages=[{content:[{audio:...}]}]) 协议，不是 Whisper multipart，需要
/// 单独 ASR 客户端，留给 V2。
fn is_whisper_compatible_provider(id: &str) -> bool {
    matches!(id, "whisper" | "siliconflow" | "zhipu" | "groq")
}

fn is_bailian_provider(id: &str) -> bool {
    id == crate::asr::bailian::PROVIDER_ID
}

fn apply_chinese_script_preference(text: &str, pref: ChineseScriptPreference) -> String {
    if text.is_empty() {
        return String::new();
    }
    let config = match pref {
        ChineseScriptPreference::Simplified => Some(BuiltinConfig::T2s),
        ChineseScriptPreference::Traditional => Some(BuiltinConfig::S2t),
        ChineseScriptPreference::Auto => None,
    };
    let Some(config) = config else {
        return text.to_string();
    };
    match OpenCC::from_config(config) {
        Ok(converter) => converter.convert(text),
        Err(err) => {
            log::warn!("[coord] OpenCC init failed, skip script conversion: {err}");
            text.to_string()
        }
    }
}

enum AuxiliaryStreamingConnector {
    Volcengine {
        asr: Arc<VolcengineStreamingASR>,
        bridge: Arc<DeferredAsrBridge>,
    },
    Bailian {
        asr: Arc<BailianRealtimeASR>,
        bridge: Arc<DeferredAsrBridge>,
    },
}

impl AuxiliaryStreamingConnector {
    async fn open_session(&self) -> Result<(), String> {
        match self {
            Self::Volcengine { asr, .. } => asr.open_session().await.map_err(|e| e.to_string()),
            Self::Bailian { asr, .. } => asr.open_session().await.map_err(|e| e.to_string()),
        }
    }

    fn attach(&self, label: &str) {
        match self {
            Self::Volcengine { asr, bridge } => {
                let target: Arc<dyn crate::asr::AudioConsumer> = Arc::clone(asr) as _;
                let flushed = bridge.attach(target);
                log::info!("[{label}] Volcengine ASR connected; flushed {flushed} deferred audio bytes");
            }
            Self::Bailian { asr, bridge } => {
                let target: Arc<dyn crate::asr::AudioConsumer> = Arc::clone(asr) as _;
                let flushed = bridge.attach(target);
                log::info!("[{label}] Bailian ASR connected; flushed {flushed} deferred audio bytes");
            }
        }
    }
}

struct PreparedAuxiliaryAsr {
    active_asr: ActiveAsr,
    consumer: Arc<dyn crate::recorder::AudioConsumer>,
    streaming_connector: Option<AuxiliaryStreamingConnector>,
}

async fn prepare_auxiliary_active_asr(
    inner: &Arc<Inner>,
    partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> Result<PreparedAuxiliaryAsr, String> {
    let active_asr = CredentialsVault::get_active_asr();

    #[cfg(target_os = "windows")]
    if foundry::is_foundry_local_whisper(&active_asr) {
        let _ = partial_callback;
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
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&local) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::FoundryLocalWhisper(local),
            consumer,
            streaming_connector: None,
        });
    }

    #[cfg(target_os = "macos")]
    if crate::asr::local::is_local_qwen3(&active_asr) {
        let _ = partial_callback;
        let local = build_local_qwen3(inner)
            .await
            .map_err(|e| format!("本地模型初始化失败: {e}"))?;
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&local) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Local(local),
            consumer,
            streaming_connector: None,
        });
    }

    if is_bailian_provider(&active_asr) {
        let _ = partial_callback;
        let asr = Arc::new(BailianRealtimeASR::new(read_bailian_credentials()));
        let bridge = Arc::new(DeferredAsrBridge::new());
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Bailian(Arc::clone(&asr)),
            consumer,
            streaming_connector: Some(AuxiliaryStreamingConnector::Bailian { asr, bridge }),
        });
    }

    if is_whisper_compatible_provider(&active_asr) {
        let _ = partial_callback;
        let (api_key, base_url, model) = read_whisper_credentials();
        let whisper_prompt =
            crate::asr::whisper::build_prompt_from_phrases(&asr_guidance_phrases(inner));
        let whisper = Arc::new(WhisperBatchASR::new(
            api_key,
            base_url,
            model,
            whisper_prompt,
        ));
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&whisper) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Whisper(whisper),
            consumer,
            streaming_connector: None,
        });
    }

    let asr = Arc::new(VolcengineStreamingASR::new(
        read_volc_credentials(),
        enabled_hotwords(inner),
    ));
    if let Some(cb) = partial_callback {
        asr.set_partial_callback(cb);
    }
    let bridge = Arc::new(DeferredAsrBridge::new());
    let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
    Ok(PreparedAuxiliaryAsr {
        active_asr: ActiveAsr::Volcengine(Arc::clone(&asr)),
        consumer,
        streaming_connector: Some(AuxiliaryStreamingConnector::Volcengine { asr, bridge }),
    })
}

async fn finalize_auxiliary_active_asr(
    inner: &Arc<Inner>,
    asr: ActiveAsr,
    label: &str,
) -> Result<crate::asr::RawTranscript, String> {
    let timeout_duration = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
    match asr {
        ActiveAsr::Volcengine(asr) => {
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[{label}] send last frame failed: {e}");
            }
            match tokio::time::timeout(timeout_duration, asr.await_final_result()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    asr.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        ActiveAsr::Whisper(w) => {
            match tokio::time::timeout(timeout_duration, w.transcribe()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    w.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        ActiveAsr::Bailian(asr) => {
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[{label}] Bailian send last frame failed: {e}");
            }
            match tokio::time::timeout(timeout_duration, asr.await_final_result()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    asr.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        #[cfg(target_os = "windows")]
        ActiveAsr::FoundryLocalWhisper(local) => {
            let result = local
                .transcribe(foundry_audio_transcribe_timeout_duration())
                .await;
            if foundry_local_asr_release_keep_secs(inner) == 0 {
                let _ = inner.foundry_local_runtime.release_now().await;
            }
            result.map_err(|e| format!("本地识别失败: {e}"))
        }
        #[cfg(target_os = "macos")]
        ActiveAsr::Local(local) => {
            let audio_secs = (local.buffer_duration_ms() as f64) / 1000.0;
            let local_timeout = local_qwen_transcribe_timeout(audio_secs);
            let result = tokio::time::timeout(local_timeout, local.transcribe()).await;
            inner.local_asr_cache.touch();
            schedule_local_asr_release(inner);
            match result {
                Ok(Ok(raw)) => Ok(raw),
                Ok(Err(e)) => Err(format!("本地识别失败: {e}")),
                Err(_) => Err("识别超时".to_string()),
            }
        }
    }
}

/// 润色文本；失败时返回原文 + 失败原因，调用方据此弹错误胶囊 + 写历史 error_code。
/// 之前固定返回 String，调用方拿不到失败信号 → 用户感知"为什么风格设置没生效"。issue #57。
/// 流式润色的三态结果。让上层（dictation pipeline）能区分「已经流出去了」、
/// 「降级到一次性」和「真失败了走 raw 兜底」三种 case。
pub enum StreamingPolishOutcome {
    /// 流式润色成功，`String` 是已经一边流一边交给 `on_delta` 的全部文本（用于写
    /// history、做词条命中统计）。调用方不应再 `inserter.insert(&text)`，因为字符
    /// 已经通过键盘事件落到光标处。
    Streamed(String),
    /// 当前配置不支持流式：用户没开 streaming_insert / Gemini provider / Codex
    /// provider / Raw 模式 / 翻译模式 / 不是 macOS。调用方应回到现有的
    /// `polish_or_passthrough` 一次性路径，跟历史行为完全一致。
    UnsupportedFallback,
    /// 流式过程中失败（HTTP / 解析 / 空流等）。`String` 是失败原因，调用方应当
    /// 走 raw 兜底（同 `polish_or_passthrough` 失败分支的语义）。
    Failed(String),
}

/// 流式润色入口。在不支持流式的所有 case 都返回 `UnsupportedFallback`，让调用方
/// 透明降级。不修改任何持久化 / 焦点 / 光标状态。
///
/// `on_delta` 每收到一个 SSE chunk 就被调用一次（同步），调用方负责把 chunk 实际
/// 模拟键盘事件落到光标 —— 见 `coordinator/dictation.rs` 的流式分支。
/// `should_cancel` 用户取消时返回 true，立即 break SSE 读循环避免烧 quota。
pub async fn polish_or_passthrough_streaming<F, C>(
    raw: &RawTranscript,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
    on_delta: F,
    should_cancel: C,
) -> StreamingPolishOutcome
where
    F: Fn(&str) + Send + Sync,
    C: Fn() -> bool + Send + Sync,
{
    if mode == PolishMode::Raw && !raw_mode_uses_llm(style_system_prompt) {
        log::info!("[coord] streaming polish skipped: mode=Raw, fall back to one-shot");
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        log::info!(
            "[coord] streaming polish skipped: active LLM provider=gemini (v1 not implemented), fall back to one-shot"
        );
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    let provider = match build_active_llm_provider(llm_thinking_enabled) {
        Ok(p) => p,
        Err(e) => {
            log::error!("[coord] streaming polish: build provider failed: {e}");
            return StreamingPolishOutcome::Failed(e.to_string());
        }
    };
    if !provider.supports_streaming_polish() {
        log::info!(
            "[coord] streaming polish skipped: provider does not support streaming (likely codex OAuth), fall back to one-shot"
        );
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    log::info!(
        "[coord] streaming polish START: provider=openai-compatible mode={:?} raw_chars={} prior_turns={}",
        mode,
        raw.text.chars().count(),
        prior_turns.len()
    );
    match provider
        .polish_streaming(
            &raw.text,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            prior_turns,
            on_delta,
            should_cancel,
        )
        .await
    {
        Ok(text) => {
            log::info!(
                "[coord] streaming polish OK: final_chars={}",
                text.chars().count()
            );
            StreamingPolishOutcome::Streamed(text)
        }
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] streaming polish FAILED: {reason}");
            StreamingPolishOutcome::Failed(reason)
        }
    }
}

async fn polish_or_passthrough(
    raw: &RawTranscript,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
) -> (String, Option<String>) {
    if mode == PolishMode::Raw && !raw_mode_uses_llm(style_system_prompt) {
        return (raw.text.clone(), None);
    }
    match polish_text(
        &raw.text,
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
    .await
    {
        Ok(s) => (s, None),
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] polish failed, falling back to raw: {reason}");
            (raw.text.clone(), Some(reason))
        }
    }
}

async fn polish_text(
    raw: &str,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
) -> anyhow::Result<String> {
    // 谷歌 Gemini 分支：所有 LLM provider 共用 ark.* 凭据槽，唯独 Gemini 走原生
    // generateContent / 自带 thinkingConfig 控制；其余 provider 走 OpenAI
    // 兼容协议，并在该路径里按 provider/channel 下发对应的思考开关。
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .polish(
                raw,
                mode,
                hotwords,
                style_system_prompt,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                front_app,
                prior_turns,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .polish(
            raw,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            prior_turns,
        )
        .await?)
}

/// 翻译路径——和 polish 一样失败时返回原文 + 失败原因，避免"不丢字"约定被违反（CLAUDE.md）。
async fn translate_or_passthrough(
    raw: &RawTranscript,
    target_language: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
) -> (String, Option<String>) {
    match translate_text(
        &raw.text,
        target_language,
        working_languages,
        chinese_script_preference,
        output_language_preference,
        llm_thinking_enabled,
        front_app,
    )
    .await
    {
        Ok(s) => (s, None),
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] translate failed, falling back to raw: {reason}");
            (raw.text.clone(), Some(reason))
        }
    }
}

async fn translate_text(
    raw: &str,
    target_language: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
) -> anyhow::Result<String> {
    // 见 polish_text 顶部注释——同样的 Gemini / OpenAI-compatible 路由逻辑。
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .translate_to(
                raw,
                target_language,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                front_app,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .translate_to(
            raw,
            target_language,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
        )
        .await?)
}

fn read_whisper_credentials() -> (String, String, String) {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let base_url = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .ok()
        .flatten()
        .unwrap_or_default();
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "whisper-1".to_string());
    (api_key, base_url, model)
}

fn read_bailian_credentials() -> BailianCredentials {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let endpoint = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_ENDPOINT.to_string());
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_MODEL.to_string());
    let vocabulary_id = CredentialsVault::get(CredentialAccount::AsrVocabularyId)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    BailianCredentials {
        api_key,
        endpoint,
        model,
        vocabulary_id,
    }
}

fn read_volc_credentials() -> VolcengineCredentials {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let app_id = CredentialsVault::get(CredentialAccount::VolcengineAppKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let access_token = CredentialsVault::get(CredentialAccount::VolcengineAccessKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let resource_id = CredentialsVault::get(CredentialAccount::VolcengineResourceId)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| VolcengineCredentials::default_resource_id().to_string());
    VolcengineCredentials {
        endpoint: CredentialsVault::get(CredentialAccount::AsrEndpoint)
            .ok().flatten().unwrap_or_default(),
        api_key,
        app_id,
        access_token,
        resource_id,
    }
}

const SCENE_ASR_GUIDANCE_LIMIT: usize = 100;
const SCENE_ASR_GUIDANCE_PER_RULE_LIMIT: usize = 12;
const SCENE_ASR_GUIDANCE_MAX_CHARS: usize = 24;

fn enabled_hotwords(inner: &Arc<Inner>) -> Vec<DictionaryHotword> {
    inner
        .vocab
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|e| DictionaryHotword {
            phrase: e.phrase,
            enabled: e.enabled,
        })
        .collect()
}

fn enabled_dictation_hotwords(inner: &Arc<Inner>) -> Vec<DictionaryHotword> {
    asr_guidance_phrases(inner)
        .into_iter()
        .map(|phrase| DictionaryHotword {
            phrase,
            enabled: true,
        })
        .collect()
}

fn asr_guidance_phrases(inner: &Arc<Inner>) -> Vec<String> {
    let mut phrases = enabled_phrases(inner);
    append_scene_recognition_asr_guidance(inner, &mut phrases);
    phrases
}

fn append_scene_recognition_asr_guidance(inner: &Arc<Inner>, phrases: &mut Vec<String>) {
    let prefs = inner.prefs.get();
    let style_packs = inner.style_packs.list().unwrap_or_default();
    let before = phrases.len();
    append_scene_recognition_asr_guidance_from_prefs(
        &prefs.scene_recognition,
        &style_packs,
        phrases,
    );
    if phrases.len() > before {
        log::info!(
            "[scene-recognition] ASR guidance phrases prepared total={} added={} mode={:?}",
            phrases.len(),
            phrases.len() - before,
            prefs.scene_recognition.global_mode
        );
    }
}

fn append_scene_recognition_asr_guidance_from_prefs(
    prefs: &crate::types::SceneRecognitionPrefs,
    style_packs: &[crate::types::StylePack],
    phrases: &mut Vec<String>,
) {
    if prefs.global_mode == SceneRecognitionMode::Off {
        return;
    }
    for rule in &prefs.rules {
        if !rule.enabled || matches!(rule.mode, crate::types::SceneRecognitionRuleMode::Off) {
            continue;
        }
        let rule_start_len = phrases.len();
        if let Some(pack) = style_packs
            .iter()
            .find(|pack| pack.id == rule.style_pack_id)
        {
            if let Some(profile) = pack.expert_profile.as_ref() {
                push_scene_asr_values_for_rule(
                    phrases,
                    &profile.trigger_suggestions,
                    rule_start_len,
                );
            }
            push_scene_asr_values_for_rule(phrases, &pack.app_profile_ids, rule_start_len);
            push_scene_asr_value_for_rule(phrases, &pack.name, rule_start_len);
            if let Some(profile) = pack.expert_profile.as_ref() {
                push_scene_asr_values_for_rule(phrases, &profile.user_phrases, rule_start_len);
            }
        }
        push_scene_asr_values_for_rule(phrases, &rule.trigger_phrases, rule_start_len);
        push_scene_asr_values_for_rule(phrases, &rule.app_matchers, rule_start_len);
        if phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT {
            break;
        }
    }
}

fn push_scene_asr_values_for_rule(
    phrases: &mut Vec<String>,
    values: &[String],
    rule_start_len: usize,
) {
    for value in values {
        push_scene_asr_value_for_rule(phrases, value, rule_start_len);
        if scene_asr_rule_quota_reached(phrases, rule_start_len)
            || phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT
        {
            break;
        }
    }
}

fn push_scene_asr_value_for_rule(phrases: &mut Vec<String>, value: &str, rule_start_len: usize) {
    if scene_asr_rule_quota_reached(phrases, rule_start_len) {
        return;
    }
    push_scene_asr_value(phrases, value);
}

fn scene_asr_rule_quota_reached(phrases: &[String], rule_start_len: usize) -> bool {
    phrases.len().saturating_sub(rule_start_len) >= SCENE_ASR_GUIDANCE_PER_RULE_LIMIT
}

fn push_scene_asr_value(phrases: &mut Vec<String>, value: &str) {
    if phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT {
        return;
    }
    let trimmed = value.trim();
    let char_count = trimmed.chars().count();
    if trimmed.is_empty() || char_count > SCENE_ASR_GUIDANCE_MAX_CHARS {
        return;
    }
    if phrases
        .iter()
        .any(|phrase| phrase.eq_ignore_ascii_case(trimmed))
    {
        return;
    }
    phrases.push(trimmed.to_string());
}

// ─────────────────────────── QA session lifecycle ───────────────────────────

/// 划词语音问答会话（issue #118）。
///
/// 与 dictation 完全分离：
/// - 不进 SessionPhase（互不抢锁）
/// - 不写 history.json（除非 prefs.qa_save_history=true 才旁路写一条 placeholder）
/// - 用独立的 qa_recorder + qa_asr，复用现有 Volcengine ASR 通路
async fn begin_qa_session(inner: &Arc<Inner>) -> Result<(), String> {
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

async fn end_qa_session(inner: &Arc<Inner>) -> Result<(), String> {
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
async fn run_qa_question_turn(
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

fn begin_qa_text_question_state(inner: &Arc<Inner>) -> Result<(), String> {
    let mut state = inner.qa_state.lock();
    if state.phase != QaPhase::Idle {
        return Err("正在处理上一轮，稍候再试".to_string());
    }
    state.phase = QaPhase::Processing;
    state.cancelled = false;
    inner.qa_stream_cancelled.store(false, Ordering::SeqCst);
    Ok(())
}

fn compose_qa_user_content(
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

fn qa_should_preview_rewrite(is_first_turn: bool, selection_text: &str, question: &str) -> bool {
    is_first_turn && !selection_text.trim().is_empty() && qa_question_requests_rewrite(question)
}

fn qa_question_requests_rewrite(question: &str) -> bool {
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

fn selection_matches_rewrite_preview(
    current_selection: Option<&str>,
    original_selection: &str,
) -> bool {
    let Some(current) = current_selection else {
        return false;
    };
    current.trim() == original_selection.trim()
}

fn emit_qa_replace_state(inner: &Arc<Inner>, kind: &str, message: Option<String>) {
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
fn finish_qa_with_error(inner: &Arc<Inner>, message: String) {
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
fn finish_qa_idle_silently(inner: &Arc<Inner>) {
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

fn cancel_qa_session(inner: &Arc<Inner>) {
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

fn stop_assistant_recorder(inner: &Arc<Inner>) {
    if let Some(rec) = inner.assistant_recorder.lock().take() {
        rec.stop();
        release_recording_mute(inner, "assistant");
    }
}

fn cancel_assistant_session(inner: &Arc<Inner>) {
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

fn finish_assistant_with_error(inner: &Arc<Inner>, message: String) {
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

fn finish_assistant_idle_silently(inner: &Arc<Inner>) {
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
fn build_style_memory_organize_prompt(instruction: &str) -> String {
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
fn parse_style_memory_candidates(raw: &str) -> Vec<StyleMemoryCandidate> {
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

async fn answer_chat_dispatch<F, C>(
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

/// 读 Gemini 凭据。所有 LLM provider 共用 ark.* 槽位（persistence 没做 per-provider
/// 隔离），所以这里也是从 `ArkApiKey` / `ArkModelId` / `ArkEndpoint` 三个槽读，
/// 但回退默认值改成谷歌的：base_url 默认 `https://generativelanguage.googleapis.com/v1beta`，
/// 模型默认 `gemini-2.5-flash`。Settings.tsx::onLlmProviderChange 在用户切到 gemini
/// 时会强制把 endpoint/model 覆盖为这两个默认值，所以 99% 情况下槽里读出来就是
/// 这两个；这里的 `unwrap_or_else` 是给极端情况兜底（如旧版本切换 bug 留下的脏数据）。
///
/// base_url 末尾去掉 `/`，让 `llm_gemini::generate_content_url` 拼接稳定。
/// 不去 `/chat/completions` 后缀——OpenAI 兼容路径才会有那个后缀，原生 Gemini 不会。
fn read_gemini_credentials() -> anyhow::Result<(String, String, String)> {
    let api_key = CredentialsVault::get(CredentialAccount::ArkApiKey)?.unwrap_or_default();
    let model = CredentialsVault::get(CredentialAccount::ArkModelId)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "gemini-2.5-flash".to_string());
    let base_url = CredentialsVault::get(CredentialAccount::ArkEndpoint)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".to_string());
    if api_key.trim().is_empty() {
        anyhow::bail!("API Key 为空");
    }
    let base_url = base_url.trim_end_matches('/').to_string();
    Ok((api_key, model, base_url))
}

fn build_active_llm_provider(llm_thinking_enabled: bool) -> anyhow::Result<ActiveLLMProvider> {
    let active = CredentialsVault::get_active_llm();
    let model =
        CredentialsVault::get(CredentialAccount::ArkModelId)?.filter(|s| !s.trim().is_empty());
    if active == CODEX_OAUTH_PROVIDER_ID {
        let config =
            CodexOAuthConfig::new(model.unwrap_or_else(|| CODEX_DEFAULT_MODEL.to_string()))
                .with_thinking_enabled(llm_thinking_enabled);
        return Ok(ActiveLLMProvider::Codex(CodexOAuthLLMProvider::new(config)));
    }

    let api_key = CredentialsVault::get(CredentialAccount::ArkApiKey)?.unwrap_or_default();
    let model = model.unwrap_or_else(|| {
        if active == "ark" {
            ARK_DEFAULT_LLM_MODEL.to_string()
        } else {
            "deepseek-v3-2".to_string()
        }
    });
    let endpoint = resolve_ark_endpoint(&api_key)?;
    let base_url = endpoint
        .trim_end_matches("/chat/completions")
        .trim_end_matches('/')
        .to_string();
    let config = OpenAICompatibleConfig::new(active, "Stype LLM", base_url, api_key, model)
        .with_thinking_enabled(llm_thinking_enabled);
    Ok(ActiveLLMProvider::OpenAI(OpenAICompatibleLLMProvider::new(
        config,
    )))
}

fn resolve_ark_endpoint(api_key: &str) -> anyhow::Result<String> {
    let endpoint = CredentialsVault::get(CredentialAccount::ArkEndpoint)?.filter(|s| !s.is_empty());
    resolve_ark_endpoint_with_policy(api_key, endpoint)
}

fn resolve_ark_endpoint_with_policy(
    api_key: &str,
    endpoint: Option<String>,
) -> anyhow::Result<String> {
    if api_key.trim().is_empty() && endpoint.is_none() {
        anyhow::bail!("API Key 为空");
    }
    Ok(endpoint
        .unwrap_or_else(|| "https://ark.cn-beijing.volces.com/api/v3/chat/completions".to_string()))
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
        let cases = [
            (SessionPhase::Idle, SessionPhase::Idle, false),
            (SessionPhase::Starting, SessionPhase::Idle, true),
            (SessionPhase::Listening, SessionPhase::Idle, true),
            (SessionPhase::Processing, SessionPhase::Processing, true),
            (SessionPhase::Inserting, SessionPhase::Inserting, false),
        ];

        for (initial, expected_phase, expected_cancelled) in cases {
            let coordinator = Coordinator::new();
            {
                let mut state = coordinator.inner.state.lock();
                state.phase = initial;
                state.cancelled = false;
                state.focus_target = Some(1);
            }

            coordinator.cancel_dictation();

            let state = coordinator.inner.state.lock();
            assert_eq!(state.phase, expected_phase, "initial={initial:?}");
            assert_eq!(state.cancelled, expected_cancelled, "initial={initial:?}");
            if matches!(initial, SessionPhase::Starting | SessionPhase::Listening) {
                assert!(state.focus_target.is_none(), "initial={initial:?}");
            }
        }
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
        if dictation_idle && qa_idle {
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
    let payload = CapsulePayload {
        state,
        level,
        elapsed_ms,
        message,
        inserted_chars,
        translation,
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
    let Some(monitor) = window.current_monitor().ok().flatten() else {
        return;
    };
    let next = CapsuleLayoutState {
        translation_active,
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
    if crate::position_capsule_bottom_center(window, translation_active).is_ok() {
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
