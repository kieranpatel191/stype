//! Tauri command surface — every IPC entry the React UI invokes lives here.

use std::{fs, path::Path, sync::Arc};

use chrono::Utc;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State, Window};

use crate::asr::local::foundry::{
    model_alias_is_known, FoundryCatalogModel, FoundryPrepareProgressPayload, FoundryRuntimeStatus,
    DEFAULT_MODEL_ALIAS, PROVIDER_ID as FOUNDRY_LOCAL_PROVIDER_ID,
};
use crate::asr::local::FoundryLocalRuntime;
use crate::assistant::engine::AssistantEngine;
use crate::assistant::memory::{
    AssistantMemoryFiles, AssistantMemoryStore, MemoryTarget, MemoryToolInput,
};
use crate::assistant::skills::{AssistantSkill, AssistantSkillStore, AssistantSkillSummary};
use crate::assistant::store::{AssistantSession, AssistantSessionIndexEntry, AssistantStore};
use crate::assistant::tools::{AssistantRuntime, ToolRegistry};
use crate::coordinator::Coordinator;
use crate::permissions::{self, PermissionStatus};
use crate::persistence::{
    get_usage_summary as load_usage_summary, reset_usage as clear_usage_summary,
    sync_style_pack_preferences, CredentialAccount, CredentialsSnapshot, CredentialsVault,
    PreferencesStore, UsageSummary, ARK_DEFAULT_LLM_MODEL,
};
use crate::personal_terms::validate_personal_term_priority;
use crate::polish::{
    shared_http_client, CodexOAuthConfig, CodexOAuthCredentials, CodexOAuthLLMProvider, LLMError,
    OpenAICompatibleConfig, OpenAICompatibleLLMProvider, CODEX_DEFAULT_MODEL,
    CODEX_OAUTH_PROVIDER_ID,
};
use crate::recorder::{AudioConsumer, Recorder};
use crate::types::{
    builtin_style_pack_id, default_active_style_pack_id, remember_recent_style_pack_id,
    ChineseScriptPreference, ComboBinding, CorrectionRule, CredentialsStatus, DictationSession,
    DictionaryEntry, HotkeyCapability, HotkeyMode, HotkeyStatus, HotkeyStatusState, InsertStatus,
    OutputLanguagePreference, PolishMode, RepolishStrategy, SceneRecognitionMode,
    SceneRecognitionPrefs, SceneRecognitionRule, ShortcutBinding, Snippet, SnippetMatch,
    StyleEditLearningCandidate, StyleMemoryProfile, StylePack, StylePackKind,
    StylePackRuntimeDiagnostics, StyleSystemPrompts, SpeedDoctorReport, StypeDoctorCheck,
    StypeDoctorCheckStatus, StypeDoctorStatus, TermPriority, UpdateChannel,
    UpdateHistoryFinalTextResult, UserPreferences, VocabPresetStore, WindowsImeStatus,
};

type CoordinatorState<'a> = State<'a, Arc<Coordinator>>;
pub type MicrophoneMonitorState = Mutex<Option<Recorder>>;
pub type TrayMicrophoneMenuState = Mutex<Vec<TrayMicrophoneMenuItem>>;

static LLM_VALIDATION_CACHE: Lazy<Mutex<Option<ProviderValidationSnapshot>>> =
    Lazy::new(|| Mutex::new(None));

#[derive(Clone, Debug)]
struct ProviderValidationSnapshot {
    provider: String,
    model: String,
    ok: bool,
    checked_at: String,
    error_class: Option<String>,
}

pub struct TrayMicrophoneMenuItem {
    pub id: String,
    pub device_name: String,
    pub item: tauri::menu::CheckMenuItem<tauri::Wry>,
}

pub fn sync_tray_microphone_selection(items: &[TrayMicrophoneMenuItem], device_name: &str) {
    for item in items {
        let _ = item.item.set_checked(item.device_name == device_name);
    }
}

struct LevelProbeConsumer;

impl AudioConsumer for LevelProbeConsumer {
    fn consume_pcm_chunk(&self, _pcm: &[u8]) {}
}

// ─────────────────────────── settings + credentials ───────────────────────────

#[tauri::command]
pub fn frontend_startup_probe(stage: String, detail: Option<String>) {
    let stage = stage.chars().take(80).collect::<String>();
    let detail = detail
        .unwrap_or_default()
        .chars()
        .take(240)
        .collect::<String>();
    if detail.is_empty() {
        log::info!("[frontend] startup_probe stage={stage}");
    } else {
        log::info!("[frontend] startup_probe stage={stage} detail={detail}");
    }
}

#[tauri::command]
pub fn get_settings(coord: CoordinatorState<'_>) -> UserPreferences {
    coord.prefs().get()
}

#[tauri::command]
pub fn get_usage_summary() -> Result<UsageSummary, String> {
    load_usage_summary().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reset_usage() -> Result<UsageSummary, String> {
    clear_usage_summary().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_default_style_system_prompts() -> StyleSystemPrompts {
    StyleSystemPrompts::default()
}

trait SettingsWriter {
    fn write_settings(&self, prefs: UserPreferences) -> Result<(), String>;
    fn refresh_dictation_hotkey(&self);
    fn refresh_qa_hotkey(&self);
    fn refresh_combo_hotkey(&self);
    fn refresh_translation_hotkey(&self);
    fn refresh_switch_style_hotkey(&self);
    fn refresh_open_app_hotkey(&self);
    fn refresh_scene_recognition_hotkey(&self);
    fn refresh_output_length_level_hotkeys(&self);
    fn refresh_paste_last_result_hotkey(&self);
    fn refresh_accept_scene_suggestion_hotkey(&self);
    fn refresh_raw_mode_hotkey(&self);
    fn refresh_ai_command_hotkey(&self);
    fn refresh_read_aloud_hotkey(&self);
    fn refresh_assistant_hotkey(&self);
    fn refresh_screenshot_hotkeys(&self);
}

impl SettingsWriter for Coordinator {
    fn write_settings(&self, prefs: UserPreferences) -> Result<(), String> {
        self.prefs().set(prefs).map_err(|e| e.to_string())
    }

    fn refresh_dictation_hotkey(&self) {
        self.update_hotkey_binding();
    }

    fn refresh_qa_hotkey(&self) {
        self.update_qa_hotkey_binding();
    }

    fn refresh_combo_hotkey(&self) {
        self.update_combo_hotkey_binding();
    }

    fn refresh_translation_hotkey(&self) {
        self.update_translation_hotkey_binding();
    }

    fn refresh_switch_style_hotkey(&self) {
        self.update_switch_style_hotkey_binding();
    }

    fn refresh_open_app_hotkey(&self) {
        self.update_open_app_hotkey_binding();
    }

    fn refresh_scene_recognition_hotkey(&self) {
        self.update_scene_recognition_hotkey_binding();
    }

    fn refresh_output_length_level_hotkeys(&self) {
        self.update_output_length_level_hotkey_bindings();
    }

    fn refresh_paste_last_result_hotkey(&self) {
        self.update_paste_last_result_hotkey_binding();
    }

    fn refresh_accept_scene_suggestion_hotkey(&self) {
        self.update_accept_scene_suggestion_hotkey_binding();
    }

    fn refresh_raw_mode_hotkey(&self) {
        self.update_raw_mode_hotkey_binding();
    }

    fn refresh_ai_command_hotkey(&self) {
        self.update_ai_command_hotkey_binding();
    }

    fn refresh_read_aloud_hotkey(&self) {
        self.update_read_aloud_hotkey_binding();
    }
    fn refresh_assistant_hotkey(&self) {
        self.update_assistant_hotkey_binding();
    }
    fn refresh_screenshot_hotkeys(&self) {
        self.update_screenshot_hotkey_bindings();
    }
}

impl<T: SettingsWriter + ?Sized> SettingsWriter for Arc<T> {
    fn write_settings(&self, prefs: UserPreferences) -> Result<(), String> {
        (**self).write_settings(prefs)
    }

    fn refresh_dictation_hotkey(&self) {
        (**self).refresh_dictation_hotkey();
    }

    fn refresh_qa_hotkey(&self) {
        (**self).refresh_qa_hotkey();
    }

    fn refresh_combo_hotkey(&self) {
        (**self).refresh_combo_hotkey();
    }

    fn refresh_translation_hotkey(&self) {
        (**self).refresh_translation_hotkey();
    }

    fn refresh_switch_style_hotkey(&self) {
        (**self).refresh_switch_style_hotkey();
    }

    fn refresh_open_app_hotkey(&self) {
        (**self).refresh_open_app_hotkey();
    }

    fn refresh_scene_recognition_hotkey(&self) {
        (**self).refresh_scene_recognition_hotkey();
    }

    fn refresh_output_length_level_hotkeys(&self) {
        (**self).refresh_output_length_level_hotkeys();
    }

    fn refresh_paste_last_result_hotkey(&self) {
        (**self).refresh_paste_last_result_hotkey();
    }

    fn refresh_accept_scene_suggestion_hotkey(&self) {
        (**self).refresh_accept_scene_suggestion_hotkey();
    }

    fn refresh_raw_mode_hotkey(&self) {
        (**self).refresh_raw_mode_hotkey();
    }

    fn refresh_ai_command_hotkey(&self) {
        (**self).refresh_ai_command_hotkey();
    }

    fn refresh_read_aloud_hotkey(&self) {
        (**self).refresh_read_aloud_hotkey();
    }
    fn refresh_assistant_hotkey(&self) {
        (**self).refresh_assistant_hotkey();
    }
    fn refresh_screenshot_hotkeys(&self) {
        (**self).refresh_screenshot_hotkeys();
    }
}

fn persist_settings<T: SettingsWriter>(
    coord: &T,
    mut prefs: UserPreferences,
) -> Result<(), String> {
    sync_dictation_hotkey_legacy_fields(&mut prefs);
    reject_hotkey_collisions(&prefs)?;
    coord.write_settings(prefs)?;
    coord.refresh_dictation_hotkey();
    coord.refresh_qa_hotkey();
    coord.refresh_combo_hotkey();
    coord.refresh_translation_hotkey();
    coord.refresh_switch_style_hotkey();
    coord.refresh_open_app_hotkey();
    coord.refresh_scene_recognition_hotkey();
    coord.refresh_output_length_level_hotkeys();
    coord.refresh_paste_last_result_hotkey();
    coord.refresh_accept_scene_suggestion_hotkey();
    coord.refresh_raw_mode_hotkey();
    coord.refresh_ai_command_hotkey();
    coord.refresh_read_aloud_hotkey();
    coord.refresh_assistant_hotkey();
    coord.refresh_screenshot_hotkeys();
    Ok(())
}

/// CLI `--reload-prefs`:从磁盘重读 preferences.json 并走完整应用链
/// (碰撞校验→写回规范化→全部热键监听刷新→广播前端)。供外部 agent/脚本
/// 直接编辑设置文件后热生效。校验失败时磁盘内容不落地、内存态保持原样。
pub fn reload_settings_from_disk<R: tauri::Runtime>(
    coord: &Coordinator,
    app: &AppHandle<R>,
) -> Result<(), String> {
    let prefs = coord
        .prefs()
        .reload_from_disk()
        .map_err(|e| format!("重读 preferences.json 失败: {e}"))?;
    persist_settings(coord, prefs.clone())?;
    let _ = app.emit("prefs:changed", &prefs);
    log::info!("[cli] preferences reloaded from disk and applied");
    Ok(())
}

#[tauri::command]
pub fn set_settings(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    tray_microphones: State<'_, TrayMicrophoneMenuState>,
    mut prefs: UserPreferences,
) -> Result<(), String> {
    let packs = coord.style_packs().list().map_err(|e| e.to_string())?;
    sync_style_pack_preferences(&mut prefs, &packs);
    // 广播给所有 webview。issue #205：QaPanel 跑在独立 webview，
    // 没有 HotkeySettingsContext，必须靠事件感知录音键变化，否则面板可见时
    // 用户改键会让浮窗里的 "{recordHotkey}" 文案一直停留在旧值。
    persist_settings(&*coord, prefs.clone())?;
    // refresh_tray_microphone_menu 内部会调用 NSStatusItem.set_menu，必须在主线程上跑。
    // set_settings 本身是同步 Tauri command，在 IPC handler 线程上执行；从这里直接调
    // 会触发 macOS 主线程断言或在 dispatch 队列上死锁，导致整个 UI 无响应（用户改
    // 偏好后所有按键都没反应即此根因）。dispatch 到主线程后立即返回，IPC 线程不阻塞。
    let app_for_main = app.clone();
    let prefs_for_main = prefs.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(err) = crate::refresh_tray_microphone_menu(&app_for_main) {
            log::warn!("[tray] refresh microphone menu after settings save failed: {err}");
            let tray_state = app_for_main.state::<TrayMicrophoneMenuState>();
            sync_tray_microphone_selection(
                &tray_state.lock(),
                &prefs_for_main.microphone_device_name,
            );
        }
    });
    // 抑制 unused 警告：tray_microphones 现在改在闭包里通过 app.state 取，
    // 但函数签名保留 State 入参，以便 Tauri 在调用前注入。
    let _ = tray_microphones;
    let _ = app.emit("prefs:changed", &prefs);
    Ok(())
}

#[tauri::command]
pub fn set_tray_left_click_opens_panel(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    value: bool,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.tray_left_click_opens_panel = value;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn set_scene_recognition_mode(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    mode: SceneRecognitionMode,
) -> Result<UserPreferences, String> {
    let prefs = coord
        .prefs()
        .update(|prefs| {
            prefs.scene_recognition.global_mode = mode;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    refresh_tray_menu_async(&app);
    Ok(prefs)
}

#[tauri::command]
pub fn upsert_scene_recognition_rule(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    rule: SceneRecognitionRule,
) -> Result<SceneRecognitionPrefs, String> {
    let rule = normalize_scene_recognition_rule(rule)?;
    let prefs = coord
        .prefs()
        .update(|prefs| {
            upsert_scene_recognition_rule_in_prefs(prefs, rule.clone());
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(&app, &prefs);
    Ok(prefs.scene_recognition)
}

fn normalize_scene_recognition_rule(
    mut rule: SceneRecognitionRule,
) -> Result<SceneRecognitionRule, String> {
    rule.style_pack_id = rule.style_pack_id.trim().to_string();
    if rule.style_pack_id.is_empty() {
        return Err("场景识别规则缺少风格包".into());
    }
    rule.id = rule.id.trim().to_string();
    if rule.id.is_empty() {
        rule.id = format!("user.scene.{}", rule.style_pack_id);
    }
    rule.label = rule.label.trim().to_string();
    if rule.label.is_empty() {
        rule.label = rule.style_pack_id.clone();
    }
    rule.min_confidence = rule.min_confidence.clamp(1, 100);
    Ok(rule)
}

fn upsert_scene_recognition_rule_in_prefs(prefs: &mut UserPreferences, rule: SceneRecognitionRule) {
    if let Some(existing) = prefs
        .scene_recognition
        .rules
        .iter_mut()
        .find(|existing| existing.style_pack_id == rule.style_pack_id)
    {
        *existing = rule;
    } else {
        prefs.scene_recognition.rules.push(rule);
    }
}

fn refresh_tray_menu_async(app: &AppHandle) {
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(err) = crate::refresh_tray_microphone_menu(&app_for_main) {
            log::warn!("[tray] refresh after style change failed: {err}");
        }
    });
}

fn emit_prefs_changed(app: &AppHandle, prefs: &UserPreferences) {
    let _ = app.emit("prefs:changed", prefs);
    let _ = app.emit_to("main", "prefs:changed", prefs);
}

pub(crate) fn sync_style_pack_prefs_and_persist(
    coord: &Coordinator,
    app: &AppHandle,
    mut prefs: UserPreferences,
) -> Result<UserPreferences, String> {
    let packs = coord.style_packs().list().map_err(|e| e.to_string())?;
    sync_style_pack_preferences(&mut prefs, &packs);
    coord
        .prefs()
        .set(prefs.clone())
        .map_err(|e| e.to_string())?;
    emit_prefs_changed(app, &prefs);
    refresh_tray_menu_async(app);
    Ok(prefs)
}

pub(crate) fn activate_style_pack_by_id(
    coord: &Coordinator,
    app: &AppHandle,
    id: &str,
) -> Result<StylePack, String> {
    let mut prefs = coord.prefs().get();
    let pack = coord.style_packs().get(id).map_err(|e| e.to_string())?;
    log::info!(
        "[style-pack] activate helper requested id={} kind={:?} base_mode={:?} enabled={}",
        pack.id,
        pack.kind,
        pack.base_mode,
        pack.enabled
    );
    if !pack.enabled {
        coord
            .style_packs()
            .set_enabled(id, true)
            .map_err(|e| e.to_string())?;
    }
    prefs.active_style_pack_id = id.to_string();
    remember_recent_style_pack_id(&mut prefs, id);
    sync_style_pack_prefs_and_persist(coord, app, prefs)?;
    log::info!("[style-pack] activate helper applied id={id}");
    coord
        .style_packs()
        .get(id)
        .map(|mut pack| {
            pack.active = true;
            pack
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn activate_builtin_style_mode(
    coord: &Coordinator,
    app: &AppHandle,
    mode: PolishMode,
) -> Result<(), String> {
    let pack_id = builtin_style_pack_id(mode).to_string();
    log::info!(
        "[style-pack] activate builtin mode helper mode={:?} pack_id={}",
        mode,
        pack_id
    );
    let _ = activate_style_pack_by_id(coord, app, &pack_id)?;
    Ok(())
}

// ─────────────────────────── release channel (Beta opt-in) ───────────────────────────
//
// 渠道偏好的写入路径跟 set_settings 复用 persist_settings：保持热键兜底归一化
// 跟其他 prefs 写入一致，且写完后 emit "prefs:changed"，让前端跨 webview 同步。
//
// 注意：plugin-updater 2.10 的 Builder 不暴露 endpoints() 运行时 API，因此切到 Beta
// 渠道**不会**改变 in-app「检查更新」的行为——它仍然只看正式版 manifest。Beta 用户
// 通过 `fetch_latest_beta_release` 获取最新 prerelease，由前端跳浏览器手动下载，
// 物理隔离 Beta 包不会通过 auto-update 推到正式版用户。详见 PR-B-2 description 与
// CLAUDE.md `Branch & release-channel workflow` 段落。

#[tauri::command]
pub fn get_update_channel(coord: CoordinatorState<'_>) -> UpdateChannel {
    coord.prefs().get().update_channel
}

#[tauri::command]
pub fn set_update_channel(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    channel: UpdateChannel,
) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    if prefs.update_channel == channel {
        return Ok(());
    }
    prefs.update_channel = channel;
    persist_settings(&*coord, prefs.clone())?;
    emit_prefs_changed(&app, &prefs);
    Ok(())
}

#[tauri::command]
pub fn get_auto_check_updates(coord: CoordinatorState<'_>) -> bool {
    coord.prefs().get().auto_check_updates
}

#[tauri::command]
pub fn set_auto_check_updates(
    coord: CoordinatorState<'_>,
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    if prefs.auto_check_updates == enabled {
        return Ok(());
    }
    prefs.auto_check_updates = enabled;
    persist_settings(&*coord, prefs.clone())?;
    emit_prefs_changed(&app, &prefs);
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestBetaRelease {
    pub tag_name: String,
    pub html_url: String,
    pub published_at: String,
}

/// 拉 GitHub Releases atom feed 找最新 Beta release（tag 以 `-beta-tauri` 结尾）。
///
/// 历史：之前用 `api.github.com/repos/.../releases` REST 端点，**未认证 60 req/h/IP**，
/// 多人多次切 Beta toggle 很容易撞 403 rate limit（用户报"获取 Beta 版本信息失败"
/// 即是这个）。换成 `releases.atom` 后是公开页面 + CDN cache，没有同等 rate 限制。
/// Atom feed 不显式标 prerelease，但项目约定 tag 后缀 `-beta-tauri` 必为 Beta，
/// 所以只用 tag 后缀过滤就够了。
///
/// 返回 `Ok(None)` = 当前没发过 Beta 版；`Err(String)` = 网络/解析故障。
#[tauri::command]
pub async fn fetch_latest_beta_release() -> Result<Option<LatestBetaRelease>, String> {
    let Some(feed_url) = std::env::var("STYPE_BETA_ATOM_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    let client = shared_http_client(&feed_url, 15);
    let resp = client
        .get(&feed_url)
        .header("User-Agent", concat!("Stype/", env!("CARGO_PKG_VERSION")))
        .send()
        .await
        .map_err(|e| format!("fetch releases.atom: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("releases.atom status {}", resp.status()));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("read atom body: {e}"))?;
    Ok(parse_latest_beta_from_atom(&body))
}

/// 简单字符串解析 atom feed，避免引 XML 库。每个 `<entry>...</entry>` 内含一行
/// `<link rel="alternate" type="text/html" href=".../releases/tag/<tag>"/>`，
/// 用 `/releases/tag/` 这个唯一锚点抓 tag。
fn parse_latest_beta_from_atom(body: &str) -> Option<LatestBetaRelease> {
    for entry in body.split("<entry>").skip(1) {
        let entry_body = entry
            .split_once("</entry>")
            .map(|(b, _)| b)
            .unwrap_or(entry);
        let needle = "/releases/tag/";
        let tag_start = match entry_body.find(needle) {
            Some(i) => i + needle.len(),
            None => continue,
        };
        let tag_after = &entry_body[tag_start..];
        let tag_end = tag_after
            .find(|c: char| c == '"' || c == '<' || c == ' ' || c == '/')
            .unwrap_or(tag_after.len());
        let tag_name = tag_after[..tag_end].to_string();
        if !tag_name.ends_with("-beta-tauri") {
            continue;
        }
        let html_url = format!("https://github.com/appergb/openless/releases/tag/{tag_name}");
        let published_at =
            extract_between(entry_body, "<updated>", "</updated>").unwrap_or_default();
        return Some(LatestBetaRelease {
            tag_name,
            html_url,
            published_at,
        });
    }
    None
}

fn extract_between(haystack: &str, open: &str, close: &str) -> Option<String> {
    let start = haystack.find(open)? + open.len();
    let end = haystack[start..].find(close)?;
    Some(haystack[start..start + end].to_string())
}

#[tauri::command]
pub fn get_hotkey_status(coord: CoordinatorState<'_>) -> HotkeyStatus {
    coord.hotkey_status()
}

#[tauri::command]
pub fn get_hotkey_capability(coord: CoordinatorState<'_>) -> HotkeyCapability {
    coord.hotkey_capability()
}

/// Pull-style 查询：当前是否处于 Linux/Wayland session（rdev 不可用、需要走 CLI 路径）。
/// 前端 RecordingSection mount 时调一次拿状态，直接渲染 callout。
///
/// 用 pull 而不是单纯依赖 ready-time 的 `wayland_cli_mode` event：Settings 模态是
/// 条件渲染（用户首次打开 Settings 才 mount RecordingSection），但 emit 发生在 setup
/// 末尾——一次性 event 不缓冲也不 replay，listener 99% 情况下错过事件 → callout
/// 永远不显示。XDG_SESSION_TYPE 本身在进程生命周期内不会变，多次调用结果一致。
#[tauri::command]
pub fn is_wayland_cli_mode() -> bool {
    crate::hotkey::is_wayland_session()
}

#[tauri::command]
pub fn set_shortcut_recording_active(coord: CoordinatorState<'_>, active: bool) {
    coord.set_shortcut_recording_active(active);
}

#[tauri::command]
pub fn get_windows_ime_status() -> WindowsImeStatus {
    crate::windows_ime_profile::get_windows_ime_status()
}

#[tauri::command]
pub fn list_microphone_devices() -> Result<Vec<crate::recorder::MicrophoneDevice>, String> {
    crate::recorder::list_input_devices().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_microphone_level_monitor(
    app: AppHandle,
    device_name: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<MicrophoneMonitorState>();
        if let Some(existing) = state.lock().take() {
            existing.stop();
        }

        let selected = device_name.trim().to_string();
        let microphone_device_name = if selected.is_empty() {
            None
        } else {
            Some(selected)
        };
        let consumer: Arc<dyn AudioConsumer> = Arc::new(LevelProbeConsumer);
        let level_app = app.clone();
        let level_handler: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level| {
            let _ = level_app.emit("microphone:level", serde_json::json!({ "level": level }));
        });
        let (recorder, _runtime_errors) =
            Recorder::start(microphone_device_name, consumer, level_handler)
                .map_err(|e| e.to_string())?;
        *state.lock() = Some(recorder);
        Ok(())
    })
    .await
    .map_err(|e| format!("start microphone monitor task failed: {e}"))?
}

#[tauri::command]
pub async fn stop_microphone_level_monitor(app: AppHandle) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<MicrophoneMonitorState>();
        let recorder = state.lock().take();
        if let Some(recorder) = recorder {
            recorder.stop();
        }
    })
    .await;
}

mod assistant_qa;
mod hotkeys;
mod local_asr;
mod providers;
mod workspace;

pub(crate) use assistant_qa::*;
pub(crate) use hotkeys::*;
pub(crate) use local_asr::*;
pub(crate) use providers::*;
pub(crate) use workspace::*;

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::release_foundry_runtime_if_inactive;
    use super::{
        active_asr_is_keyless_for_validation, active_foundry_model_from_prefs,
        asr_configured_for_provider, asr_transcriptions_url, asr_validation_route,
        fetch_provider_models, format_assistant_session_markdown, is_gemini_base_url,
        is_valid_session_id, llm_configured_for_provider, llm_validation_error_message,
        local_asr_release_plan_for_provider, models_url, normalize_active_llm_model,
        normalize_foundry_language_hint, normalize_scene_recognition_rule, parse_gemini_model_ids,
        parse_history_export_variant, parse_latest_beta_from_atom, parse_model_ids,
        persist_settings, provider_validation_error_class,
        reject_output_length_level_hotkey_collisions, reject_paste_last_result_hotkey_collisions,
        reject_qa_hotkey_collisions, stype_doctor_llm_callable_status,
        upsert_scene_recognition_rule_in_prefs, validate_foundry_model_alias,
        validate_volcengine_asr_credentials_shape, volcengine_asr_auth_mode,
        volcengine_asr_validation_error_message, AsrValidationRoute, HistoryExportVariant,
        ProviderConfig, ProviderValidationSnapshot, SettingsWriter,
    };
    use crate::assistant::store::{AssistantMessage, AssistantSession, AssistantToolCall};
    use crate::persistence::CredentialsSnapshot;
    use crate::polish::LLMError;
    use crate::types::{
        ComboBinding, DictationSession, HotkeyBinding, HotkeyMode, HotkeyTrigger, InsertStatus,
        PolishMode, SceneRecognitionMode, SceneRecognitionRouteSnapshot, SceneRecognitionRule,
        ShortcutBinding, Snippet, StypeDoctorCheckStatus, UserPreferences,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use std::thread;

    #[derive(Default)]
    struct FakeSettingsWriter {
        saved: Mutex<Option<UserPreferences>>,
        dictation_refreshes: Mutex<u32>,
        qa_refreshes: Mutex<u32>,
        combo_refreshes: Mutex<u32>,
    }

    fn snapshot() -> CredentialsSnapshot {
        CredentialsSnapshot::default()
    }

    fn history_session_for_export(raw: &str, final_text: &str) -> DictationSession {
        DictationSession {
            id: "history-export-test".into(),
            created_at: "2026-05-17T00:00:00Z".into(),
            raw_transcript: raw.into(),
            final_text: final_text.into(),
            mode: PolishMode::Structured,
            app_bundle_id: None,
            app_name: Some("TextEdit".into()),
            window_title: None,
            app_profile_id: None,
            app_profile_label: None,
            insert_status: InsertStatus::Inserted,
            error_code: None,
            duration_ms: None,
            dictionary_entry_count: None,
            latency: None,
            style_pack: None,
            style_pack_format_validation: None,
            context_usage: Default::default(),
            context_evidence: Default::default(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        }
    }

    fn assistant_session_for_markdown() -> AssistantSession {
        AssistantSession {
            id: "assistant-export-test".into(),
            title: "复盘项目".into(),
            created_at: "2026-07-07T00:00:00Z".into(),
            updated_at: "2026-07-07T00:01:00Z".into(),
            pinned: false,
            summary: "确认下一步".into(),
            system_prompt_snapshot: String::new(),
            messages: vec![
                AssistantMessage::user("下一步做什么？".into()),
                AssistantMessage::assistant_tool_calls(vec![AssistantToolCall {
                    id: "call_1".into(),
                    name: "open_url".into(),
                    arguments: serde_json::json!({"url":"https://example.com"}),
                }]),
                AssistantMessage::tool("call_1".into(), "{\"ok\":true}".into()),
                AssistantMessage::assistant("先完成流式与导出。".into()),
            ],
        }
    }

    #[test]
    fn assistant_markdown_export_preserves_user_answer_and_tool_audit() {
        let markdown = format_assistant_session_markdown(&assistant_session_for_markdown());

        assert!(markdown.contains("# 复盘项目"));
        assert!(markdown.contains("## 用户\n\n下一步做什么？"));
        assert!(markdown.contains("- `open_url`"));
        assert!(markdown.contains("```json\n{\"ok\":true}\n```"));
        assert!(markdown.contains("## 助手\n\n先完成流式与导出。"));
    }

    #[test]
    fn audio_recording_session_id_accepts_uuid_literal() {
        assert!(is_valid_session_id("67ee89ba-7050-4c04-a3d7-ac61a63499b3"));
    }

    #[test]
    fn audio_recording_session_id_rejects_path_traversal() {
        assert!(!is_valid_session_id(
            "../67ee89ba-7050-4c04-a3d7-ac61a63499b3"
        ));
        assert!(!is_valid_session_id(
            "67ee89ba-7050-4c04-a3d7-ac61a63499b3.wav"
        ));
        assert!(!is_valid_session_id("67ee89ba/7050/4c04/a3d7/ac61a63499b3"));
    }

    #[test]
    fn history_export_variant_accepts_agent_aliases_only() {
        assert_eq!(
            parse_history_export_variant("agent"),
            Ok(HistoryExportVariant::Agent)
        );
        assert_eq!(
            parse_history_export_variant("final"),
            Ok(HistoryExportVariant::Agent)
        );
        assert!(parse_history_export_variant("polished").is_err());
    }

    #[test]
    fn history_export_can_include_raw_and_agent_versions() {
        let content = super::format_history_export(
            &[history_session_for_export("raw hello", "agent hello")],
            HistoryExportVariant::Both,
        );

        assert!(
            content.contains("### 原文") && content.contains("raw hello"),
            "export should include raw transcript"
        );
        assert!(
            content.contains("### Agent 版本") && content.contains("agent hello"),
            "export should include agent-adjusted text"
        );
    }

    #[test]
    fn history_export_includes_scene_recognition_audit() {
        let mut session = history_session_for_export("raw", "agent");
        session.scene_recognition_route = Some(SceneRecognitionRouteSnapshot {
            mode: SceneRecognitionMode::Auto,
            base_style_pack_id: "builtin.raw".into(),
            selected_style_pack_id: "builtin.expert.coding_agent".into(),
            selected_style_pack_name: "编程 Agent Brief".into(),
            matched_rule_id: Some("builtin.scene.coding-agent".into()),
            applied: true,
            suggested: false,
            confidence: 85,
            reasons: vec!["应用匹配：codex".into(), "触发词：接口".into()],
            latency_ms: 1,
        });

        let content = super::format_history_export(&[session], HistoryExportVariant::Agent);

        assert!(
            content.contains("Scene Recognition: applied")
                && content.contains("Scene Recognition Confidence: 85%")
                && content.contains("触发词：接口"),
            "export should preserve scene recognition audit evidence"
        );
    }

    #[test]
    fn stype_doctor_llm_callable_does_not_trust_raw_success() {
        assert_eq!(
            stype_doctor_llm_callable_status(true, None, None),
            StypeDoctorCheckStatus::Unknown
        );
    }

    #[test]
    fn stype_doctor_llm_callable_treats_missing_llm_as_optional_warning() {
        assert_eq!(
            stype_doctor_llm_callable_status(false, None, None),
            StypeDoctorCheckStatus::Warning
        );
    }

    #[test]
    fn stype_doctor_llm_callable_blocks_recent_llm_error() {
        assert_eq!(
            stype_doctor_llm_callable_status(true, Some("llm"), None),
            StypeDoctorCheckStatus::Blocked
        );
    }

    #[test]
    fn stype_doctor_llm_callable_trusts_matching_active_validation() {
        let validation = ProviderValidationSnapshot {
            provider: "ark".into(),
            model: "doubao-1-5-lite-32k-250115".into(),
            ok: true,
            checked_at: "2026-05-16T00:00:00Z".into(),
            error_class: None,
        };

        assert_eq!(
            stype_doctor_llm_callable_status(true, None, Some(&validation)),
            StypeDoctorCheckStatus::Ok
        );
    }

    #[test]
    fn stype_doctor_llm_callable_blocks_failed_active_validation() {
        let validation = ProviderValidationSnapshot {
            provider: "ark".into(),
            model: "doubao-1-5-lite-32k-250115".into(),
            ok: false,
            checked_at: "2026-05-16T00:00:00Z".into(),
            error_class: Some("HTTP_403".into()),
        };

        assert_eq!(
            stype_doctor_llm_callable_status(true, None, Some(&validation)),
            StypeDoctorCheckStatus::Blocked
        );
    }

    #[test]
    fn provider_validation_error_class_is_safe_and_specific() {
        assert_eq!(
            provider_validation_error_class("providerHttpStatus:403 user text 你好"),
            "HTTP_403"
        );
        assert_eq!(
            provider_validation_error_class("llmModelMissing"),
            "ModelMissing"
        );
    }

    #[test]
    fn llm_validation_preserves_model_not_open_reason() {
        assert_eq!(
            llm_validation_error_message(LLMError::InvalidResponse {
                status: 404,
                body: "error_code=ModelNotOpen message_class=ModelNotOpen".into(),
            }),
            "llmModelNotOpen"
        );
    }

    #[test]
    fn volcengine_asr_validation_rejects_ark_key_before_network() {
        let credentials = crate::asr::VolcengineCredentials {
            endpoint: String::new(),
            api_key: "ark-not-an-asr-key".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: crate::asr::VolcengineCredentials::default_resource_id().into(),
        };

        assert_eq!(
            validate_volcengine_asr_credentials_shape(&credentials),
            Err("volcengineAsrKeyLooksLikeArk".to_string())
        );
    }

    #[test]
    fn volcengine_asr_validation_maps_401_to_specific_reason() {
        assert_eq!(
            volcengine_asr_validation_error_message(
                crate::asr::VolcengineASRError::ConnectionFailed("HTTP 401".into())
            ),
            "volcengineAsrUnauthorized"
        );
    }

    #[test]
    fn ark_default_lite_model_is_case_normalized_for_validation() {
        assert_eq!(
            normalize_active_llm_model("ark", "Doubao-1-5-lite-32k-250115".into()),
            "doubao-1-5-lite-32k-250115"
        );
        assert_eq!(
            normalize_active_llm_model("siliconflow", "Qwen/Qwen2.5-7B-Instruct".into()),
            "Qwen/Qwen2.5-7B-Instruct"
        );
    }

    #[test]
    fn credentials_status_follows_active_asr_provider_requirements() {
        let volcengine = CredentialsSnapshot {
            volcengine_app_key: Some("app".into()),
            volcengine_access_key: Some("access".into()),
            volcengine_resource_id: Some("resource".into()),
            ..snapshot()
        };
        assert!(asr_configured_for_provider("volcengine", &volcengine));

        let volcengine_new_console = CredentialsSnapshot {
            asr_api_key: Some("key".into()),
            ..snapshot()
        };
        assert!(asr_configured_for_provider(
            "volcengine",
            &volcengine_new_console
        ));

        let whisper_key_only = CredentialsSnapshot {
            asr_api_key: Some("key".into()),
            ..snapshot()
        };
        assert!(!asr_configured_for_provider("whisper", &whisper_key_only));
        assert!(asr_configured_for_provider(
            crate::asr::bailian::PROVIDER_ID,
            &whisper_key_only
        ));

        let whisper_keyless_ready = CredentialsSnapshot {
            asr_endpoint: Some("https://api.openai.com/v1".into()),
            asr_model: Some("whisper-1".into()),
            ..snapshot()
        };
        assert!(asr_configured_for_provider(
            "whisper",
            &whisper_keyless_ready
        ));
        assert!(!asr_configured_for_provider(
            crate::asr::bailian::PROVIDER_ID,
            &whisper_keyless_ready
        ));

        assert!(asr_configured_for_provider(
            crate::asr::local::PROVIDER_ID,
            &snapshot()
        ));
        #[cfg(target_os = "windows")]
        assert!(asr_configured_for_provider(
            crate::asr::local::foundry::PROVIDER_ID,
            &snapshot()
        ));
        #[cfg(not(target_os = "windows"))]
        assert!(!asr_configured_for_provider(
            crate::asr::local::foundry::PROVIDER_ID,
            &snapshot()
        ));
    }

    #[test]
    fn volcengine_auth_mode_matches_runtime_priority_without_exposing_values() {
        let legacy = CredentialsSnapshot {
            volcengine_app_key: Some("app".into()),
            volcengine_access_key: Some("access".into()),
            ..snapshot()
        };
        assert_eq!(volcengine_asr_auth_mode(&legacy), "legacy");

        let both = CredentialsSnapshot {
            asr_api_key: Some("new-key".into()),
            volcengine_app_key: Some("app".into()),
            volcengine_access_key: Some("access".into()),
            ..snapshot()
        };
        assert_eq!(volcengine_asr_auth_mode(&both), "apiKey");
        assert_eq!(volcengine_asr_auth_mode(&snapshot()), "missing");
    }

    #[test]
    fn credentials_status_treats_foundry_local_asr_as_configured() {
        #[cfg(target_os = "windows")]
        {
            assert!(asr_configured_for_provider(
                crate::asr::local::foundry::PROVIDER_ID,
                &CredentialsSnapshot::default()
            ));
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert!(!asr_configured_for_provider(
                crate::asr::local::foundry::PROVIDER_ID,
                &CredentialsSnapshot::default()
            ));
        }
    }

    #[test]
    fn local_asr_providers_skip_external_validation() {
        assert!(active_asr_is_keyless_for_validation(
            crate::asr::local::PROVIDER_ID
        ));
        #[cfg(target_os = "windows")]
        assert!(active_asr_is_keyless_for_validation(
            crate::asr::local::foundry::PROVIDER_ID
        ));
        #[cfg(not(target_os = "windows"))]
        assert!(!active_asr_is_keyless_for_validation(
            crate::asr::local::foundry::PROVIDER_ID
        ));
        assert!(!active_asr_is_keyless_for_validation("volcengine"));
        assert!(!active_asr_is_keyless_for_validation("whisper"));
    }

    #[test]
    fn volcengine_asr_validation_uses_native_websocket_route() {
        assert_eq!(
            asr_validation_route("morewater"),
            AsrValidationRoute::Volcengine
        );
        assert!(asr_configured_for_provider("morewater", &CredentialsSnapshot {
            asr_api_key: Some("sk-test-site-token".into()),
            volcengine_resource_id: Some("volc.seedasr.sauc.duration".into()),
            ..snapshot()
        }));
        assert_eq!(
            asr_validation_route("volcengine"),
            AsrValidationRoute::Volcengine
        );
        assert_eq!(
            asr_validation_route(crate::asr::bailian::PROVIDER_ID),
            AsrValidationRoute::Bailian
        );
        assert_eq!(
            asr_validation_route("whisper"),
            AsrValidationRoute::OpenAiCompatible
        );
        assert_eq!(
            asr_validation_route(crate::asr::local::PROVIDER_ID),
            AsrValidationRoute::Keyless
        );
    }

    #[test]
    fn provider_switch_release_plan_covers_inactive_local_runtimes() {
        let qwen = local_asr_release_plan_for_provider(crate::asr::local::PROVIDER_ID);
        assert!(!qwen.qwen);
        assert!(qwen.foundry);

        let foundry = local_asr_release_plan_for_provider(crate::asr::local::foundry::PROVIDER_ID);
        assert!(foundry.qwen);
        assert!(!foundry.foundry);

        let cloud = local_asr_release_plan_for_provider("volcengine");
        assert!(cloud.qwen);
        assert!(cloud.foundry);
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn provider_switch_release_requests_foundry_prepare_cancel_first() {
        let runtime = std::sync::Arc::new(crate::asr::local::FoundryLocalRuntime::new());

        release_foundry_runtime_if_inactive(&runtime, true).await;

        assert!(runtime.cancel_prepare_requested_for_tests());
    }

    #[test]
    fn foundry_language_hint_accepts_empty_and_lowercase_iso_639_1() {
        assert_eq!(normalize_foundry_language_hint("").unwrap(), "");
        assert_eq!(normalize_foundry_language_hint("   ").unwrap(), "");
        assert_eq!(normalize_foundry_language_hint("zh").unwrap(), "zh");
        assert_eq!(normalize_foundry_language_hint(" en ").unwrap(), "en");
    }

    #[test]
    fn foundry_language_hint_rejects_non_lowercase_iso_639_1() {
        assert!(normalize_foundry_language_hint("ZH").is_err());
        assert!(normalize_foundry_language_hint("zho").is_err());
        assert!(normalize_foundry_language_hint("z1").is_err());
    }

    #[test]
    fn foundry_model_alias_validation_rejects_unknown_alias() {
        assert!(
            validate_foundry_model_alias(crate::asr::local::foundry::DEFAULT_MODEL_ALIAS).is_ok()
        );
        assert!(validate_foundry_model_alias("whisper-large").is_err());
    }

    #[test]
    fn foundry_active_model_pref_falls_back_to_default_for_unknown_alias() {
        let prefs = UserPreferences {
            foundry_local_asr_model: "whisper-large".to_string(),
            ..Default::default()
        };

        assert_eq!(
            active_foundry_model_from_prefs(&prefs),
            crate::asr::local::foundry::DEFAULT_MODEL_ALIAS
        );
    }

    #[test]
    fn qa_hotkey_rejects_scene_recognition_overlap() {
        let prefs = UserPreferences::default();
        let err = reject_qa_hotkey_collisions(&prefs.scene_recognition_hotkey, &prefs)
            .expect_err("QA hotkey must not reuse scene recognition hotkey");

        assert!(
            err.contains("场景识别") && err.contains("QA"),
            "error should identify the QA/scene recognition collision"
        );
    }

    #[test]
    fn output_length_level_hotkeys_reject_action_and_level_overlaps() {
        let prefs = UserPreferences::default();
        let err =
            reject_output_length_level_hotkey_collisions(3, &prefs.switch_style_hotkey, &prefs)
                .expect_err("output length level hotkey must not reuse switch-style hotkey");

        assert!(
            err.contains("输出长短 3/7") && err.contains("切换风格"),
            "error should identify the output-level/switch-style collision"
        );

        let err = reject_output_length_level_hotkey_collisions(
            2,
            &prefs.output_length_level_hotkeys[0],
            &prefs,
        )
        .expect_err("output length level hotkeys must be unique");
        assert!(
            err.contains("输出长短 2/7") && err.contains("输出长短 1/7"),
            "error should identify duplicate output length level hotkeys"
        );
    }

    #[test]
    fn default_hotkeys_do_not_conflict() {
        let prefs = UserPreferences::default();
        let qa = prefs.qa_hotkey.as_ref().expect("QA hotkey defaults on");

        super::reject_hotkey_collisions(&prefs).expect("default hotkeys should be conflict-free");
        assert!(
            !super::shortcut_bindings_overlap(qa, &prefs.output_length_level_hotkeys[0]),
            "Cmd+1 must stay distinct from Cmd+Shift+1 because modifiers differ"
        );
    }

    #[test]
    fn paste_last_result_hotkey_rejects_existing_action_overlaps() {
        let prefs = UserPreferences::default();
        let err = reject_paste_last_result_hotkey_collisions(&prefs.open_app_hotkey, &prefs)
            .expect_err("paste-last hotkey must not reuse open-app hotkey");

        assert!(
            err.contains("粘贴上次结果") && err.contains("打开应用"),
            "error should identify the paste-last/open-app collision"
        );
    }

    #[test]
    fn scene_recognition_rule_upsert_preserves_other_scene_preferences() {
        let mut prefs = UserPreferences::default();
        prefs.scene_recognition.global_mode = SceneRecognitionMode::Auto;
        let original_rule_count = prefs.scene_recognition.rules.len();
        let rule = normalize_scene_recognition_rule(SceneRecognitionRule {
            id: "".into(),
            label: "  ".into(),
            style_pack_id: "custom.writer".into(),
            min_confidence: 0,
            ..SceneRecognitionRule::default()
        })
        .expect("rule should be normalized");

        upsert_scene_recognition_rule_in_prefs(&mut prefs, rule);

        assert_eq!(
            prefs.scene_recognition.global_mode,
            SceneRecognitionMode::Auto
        );
        assert_eq!(prefs.scene_recognition.rules.len(), original_rule_count + 1);
        let inserted = prefs
            .scene_recognition
            .rules
            .iter()
            .find(|rule| rule.style_pack_id == "custom.writer")
            .expect("custom rule should be inserted");
        assert_eq!(inserted.min_confidence, 1);
        assert_eq!(inserted.label, "custom.writer");
    }

    #[test]
    fn credentials_status_accepts_keyless_custom_llm_only() {
        let keyless_ready = CredentialsSnapshot {
            ark_endpoint: Some("http://localhost:11434/v1".into()),
            ark_model_id: Some("qwen".into()),
            ..snapshot()
        };
        assert!(llm_configured_for_provider("custom", &keyless_ready));
        assert!(llm_configured_for_provider("self-hosted", &keyless_ready));
        assert!(llm_configured_for_provider(
            "openrouterFree",
            &keyless_ready
        ));

        let hosted_keyless = CredentialsSnapshot {
            ark_endpoint: Some("https://openrouter.ai/api/v1".into()),
            ark_model_id: Some("qwen/qwen3-coder:free".into()),
            ..snapshot()
        };
        assert!(!llm_configured_for_provider(
            "openrouterFree",
            &hosted_keyless
        ));

        let hosted_ready = CredentialsSnapshot {
            ark_api_key: Some("key".into()),
            ark_endpoint: Some("https://openrouter.ai/api/v1/chat/completions".into()),
            ark_model_id: Some("qwen/qwen3-coder:free".into()),
            ..snapshot()
        };
        assert!(llm_configured_for_provider("openrouterFree", &hosted_ready));

        let key_without_endpoint = CredentialsSnapshot {
            ark_api_key: Some("key".into()),
            ark_model_id: Some("qwen".into()),
            ..snapshot()
        };
        assert!(!llm_configured_for_provider(
            "custom",
            &key_without_endpoint
        ));

        let endpoint_without_model = CredentialsSnapshot {
            ark_endpoint: Some("http://localhost:11434/v1".into()),
            ..snapshot()
        };
        assert!(!llm_configured_for_provider(
            "custom",
            &endpoint_without_model
        ));
    }

    impl SettingsWriter for FakeSettingsWriter {
        fn write_settings(&self, prefs: UserPreferences) -> Result<(), String> {
            *self.saved.lock().unwrap() = Some(prefs);
            Ok(())
        }

        fn refresh_dictation_hotkey(&self) {
            *self.dictation_refreshes.lock().unwrap() += 1;
        }

        fn refresh_qa_hotkey(&self) {
            *self.qa_refreshes.lock().unwrap() += 1;
        }

        fn refresh_combo_hotkey(&self) {
            *self.combo_refreshes.lock().unwrap() += 1;
        }

        fn refresh_translation_hotkey(&self) {}
        fn refresh_switch_style_hotkey(&self) {}
        fn refresh_open_app_hotkey(&self) {}
        fn refresh_scene_recognition_hotkey(&self) {}
        fn refresh_output_length_level_hotkeys(&self) {}
        fn refresh_paste_last_result_hotkey(&self) {}
        fn refresh_accept_scene_suggestion_hotkey(&self) {}
        fn refresh_raw_mode_hotkey(&self) {}
        fn refresh_ai_command_hotkey(&self) {}
        fn refresh_read_aloud_hotkey(&self) {}
        fn refresh_assistant_hotkey(&self) {}
        fn refresh_screenshot_hotkeys(&self) {}
    }

    #[test]
    fn models_url_accepts_base_or_chat_endpoint() {
        assert_eq!(
            models_url("https://api.openai.com/v1"),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            models_url("https://api.openai.com/v1/chat/completions"),
            "https://api.openai.com/v1/models"
        );
    }

    #[test]
    fn asr_transcriptions_url_accepts_base_or_transcriptions_endpoint() {
        assert_eq!(
            asr_transcriptions_url("https://api.openai.com/v1").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        assert_eq!(
            asr_transcriptions_url("https://api.openai.com/v1/chat/completions").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        assert_eq!(
            asr_transcriptions_url("https://api.openai.com/v1/audio").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        assert_eq!(
            asr_transcriptions_url("https://api.openai.com/v1/audio/transcriptions").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        assert_eq!(
            asr_transcriptions_url("https://api.openai.com/v1?api-version=2024-12-01").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions?api-version=2024-12-01"
        );
    }

    #[test]
    fn insert_snippet_command_uses_saved_snippet_body() {
        let snippet = Snippet {
            id: "snippet-1".into(),
            name: "常用回复".into(),
            body: "  已搞定，稍后同步结果。  ".into(),
            enabled: true,
            ..Snippet::default()
        };

        let body = crate::coordinator::snippet_body_for_insert(&snippet)
            .expect("insert_snippet should insert saved snippet body");

        assert_eq!(body, "已搞定，稍后同步结果。");
    }

    #[test]
    fn parse_model_ids_sorts_and_deduplicates() {
        let models =
            parse_model_ids(r#"{ "data": [{ "id": "b" }, { "id": "a" }, { "id": "b" }] }"#)
                .unwrap();
        assert_eq!(models, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn parse_gemini_model_ids_strips_models_prefix_and_dedups() {
        // Google v1beta/models 真实响应的子集——name 字段带 `models/` 前缀，
        // ProviderTools 选中后写入 ark.model_id 时不能带这个前缀（generateContent
        // URL 拼接已经会加 `models/`，不去前缀就会变成 `models/models/...`）。
        // 字段缺失时保守保留（视为支持 generateContent）。
        let body = r#"{"models":[
            {"name":"models/gemini-2.5-pro"},
            {"name":"models/gemini-2.5-flash"},
            {"name":"models/gemini-2.5-flash"},
            {"name":"models/gemini-3-flash-preview"}
        ]}"#;
        let ids = parse_gemini_model_ids(body).unwrap();
        assert_eq!(
            ids,
            vec![
                "gemini-2.5-flash".to_string(),
                "gemini-2.5-pro".to_string(),
                "gemini-3-flash-preview".to_string(),
            ]
        );
    }

    #[test]
    fn parse_gemini_model_ids_filters_out_non_generate_content_families() {
        // 真实 Google v1beta/models 响应里同时有 generateContent / embedContent /
        // generateMessage 等多种家族。用户选中 embedding/TTS/image 模型写入
        // ark.model_id → polish 必败。这里是 PR #398 pr_agent advisory 的回归用例：
        // 只把 supportedGenerationMethods 里含 generateContent 的过滤出来。
        let body = r#"{"models":[
            {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","streamGenerateContent","countTokens"]},
            {"name":"models/gemini-embedding-2","supportedGenerationMethods":["embedContent"]},
            {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent","countTextTokens"]},
            {"name":"models/gemini-2.5-pro-preview-tts","supportedGenerationMethods":["generateContent"]},
            {"name":"models/gemini-2.5-flash-image","supportedGenerationMethods":["predict"]}
        ]}"#;
        let ids = parse_gemini_model_ids(body).unwrap();
        // 只剩两条声明 generateContent 的；embedding 与 image (predict-only) 必须被过滤。
        assert_eq!(
            ids,
            vec![
                "gemini-2.5-flash".to_string(),
                "gemini-2.5-pro-preview-tts".to_string(),
            ]
        );
    }

    #[test]
    fn is_gemini_base_url_matches_official_domain() {
        assert!(is_gemini_base_url(
            "https://generativelanguage.googleapis.com/v1beta"
        ));
        assert!(is_gemini_base_url(
            "https://generativelanguage.googleapis.com/v1beta/"
        ));
        assert!(!is_gemini_base_url("https://api.openai.com/v1"));
        assert!(!is_gemini_base_url(
            "https://ark.cn-beijing.volces.com/api/v3"
        ));
    }

    #[test]
    fn persist_settings_refreshes_both_hotkey_pipelines() {
        let writer = FakeSettingsWriter::default();
        let prefs = UserPreferences {
            hotkey: HotkeyBinding {
                trigger: HotkeyTrigger::RightControl,
                mode: HotkeyMode::Toggle,
                ..Default::default()
            },
            qa_hotkey: Some(ShortcutBinding {
                primary: ";".to_string(),
                modifiers: vec!["ctrl".to_string(), "shift".to_string()],
            }),
            ..Default::default()
        };

        persist_settings(&writer, prefs.clone()).unwrap();

        let saved = writer
            .saved
            .lock()
            .unwrap()
            .clone()
            .expect("settings saved");
        assert_eq!(saved.hotkey.trigger, HotkeyTrigger::RightOption);
        assert_eq!(saved.hotkey.mode, prefs.hotkey.mode);
        assert_eq!(
            saved.qa_hotkey.unwrap().primary,
            prefs.qa_hotkey.unwrap().primary
        );
        assert_eq!(*writer.dictation_refreshes.lock().unwrap(), 1);
        assert_eq!(*writer.qa_refreshes.lock().unwrap(), 1);
        assert_eq!(*writer.combo_refreshes.lock().unwrap(), 1);
    }

    #[test]
    fn sync_dictation_hotkey_sets_modifier_trigger_and_clears_combo() {
        let mut prefs = UserPreferences {
            hotkey: HotkeyBinding {
                trigger: HotkeyTrigger::Custom,
                mode: HotkeyMode::Toggle,
                keys: None,
            },
            custom_combo_hotkey: Some(ComboBinding {
                primary: "D".into(),
                modifiers: vec!["cmd".into(), "shift".into()],
            }),
            dictation_hotkey: ShortcutBinding {
                primary: "RightControl".into(),
                modifiers: vec![],
            },
            ..Default::default()
        };

        super::sync_dictation_hotkey_legacy_fields(&mut prefs);

        assert_eq!(prefs.hotkey.trigger, HotkeyTrigger::RightControl);
        assert!(prefs.custom_combo_hotkey.is_none());
    }

    #[test]
    fn sync_dictation_hotkey_sets_custom_trigger_and_combo_binding() {
        let mut prefs = UserPreferences {
            hotkey: HotkeyBinding {
                trigger: HotkeyTrigger::RightControl,
                mode: HotkeyMode::Toggle,
                keys: None,
            },
            dictation_hotkey: ShortcutBinding {
                primary: "D".into(),
                modifiers: vec!["cmd".into(), "shift".into()],
            },
            ..Default::default()
        };

        super::sync_dictation_hotkey_legacy_fields(&mut prefs);

        assert_eq!(prefs.hotkey.trigger, HotkeyTrigger::Custom);
        let combo = prefs.custom_combo_hotkey.expect("combo binding saved");
        assert_eq!(combo.primary, "D");
        assert_eq!(
            combo.modifiers,
            vec!["cmd".to_string(), "shift".to_string()]
        );
    }

    #[test]
    fn sync_dictation_hotkey_clears_empty_custom_binding() {
        let mut prefs = UserPreferences {
            hotkey: HotkeyBinding {
                trigger: HotkeyTrigger::RightControl,
                mode: HotkeyMode::Toggle,
                keys: None,
            },
            custom_combo_hotkey: Some(ComboBinding {
                primary: "D".into(),
                modifiers: vec!["cmd".into(), "shift".into()],
            }),
            dictation_hotkey: ShortcutBinding {
                primary: " ".into(),
                modifiers: vec!["cmd".into()],
            },
            ..Default::default()
        };

        super::sync_dictation_hotkey_legacy_fields(&mut prefs);

        assert_eq!(prefs.hotkey.trigger, HotkeyTrigger::Custom);
        assert!(prefs.custom_combo_hotkey.is_none());
    }

    #[test]
    fn validate_combo_hotkey_rejects_bare_shift() {
        let result = super::validate_combo_hotkey(ComboBinding {
            primary: "Shift".into(),
            modifiers: vec![],
        });

        assert!(result.is_err());
    }

    #[test]
    fn combo_hotkey_bare_shift_rejection_matches_dictation_setter() {
        let binding = ShortcutBinding {
            primary: "Shift".into(),
            modifiers: vec![],
        };

        assert_eq!(
            super::reject_bare_shift_dictation_shortcut(&binding),
            Err("Shift 单键目前只能用于翻译快捷键".into())
        );
    }

    #[test]
    fn dictation_qa_overlap_rejects_same_modifier_only_binding() {
        let binding = ShortcutBinding {
            primary: "RightControl".into(),
            modifiers: vec![],
        };

        assert_eq!(
            super::reject_dictation_qa_hotkey_overlap(&binding, &binding),
            Err("QA 快捷键不能和听写快捷键相同".into())
        );
    }

    #[test]
    fn dictation_qa_overlap_rejects_same_combo_binding() {
        let dictation = ShortcutBinding {
            primary: ";".into(),
            modifiers: vec!["ctrl".into(), "shift".into()],
        };
        let qa = ShortcutBinding {
            primary: ";".into(),
            modifiers: vec!["control".into(), "shift".into()],
        };

        assert_eq!(
            super::reject_dictation_qa_hotkey_overlap(&dictation, &qa),
            Err("QA 快捷键不能和听写快捷键相同".into())
        );
    }

    #[test]
    fn dictation_qa_overlap_allows_distinct_bindings() {
        let dictation = ShortcutBinding {
            primary: "RightControl".into(),
            modifiers: vec![],
        };
        let qa = ShortcutBinding {
            primary: ";".into(),
            modifiers: vec!["ctrl".into(), "shift".into()],
        };

        assert!(super::reject_dictation_qa_hotkey_overlap(&dictation, &qa).is_ok());
    }

    #[test]
    fn dictation_translation_overlap_rejects_same_modifier_only_binding() {
        let binding = ShortcutBinding {
            primary: "RightControl".into(),
            modifiers: vec![],
        };

        assert_eq!(
            super::reject_dictation_translation_hotkey_overlap(&binding, &binding),
            Err("翻译快捷键不能和听写快捷键相同".into())
        );
    }

    #[test]
    fn dictation_translation_overlap_rejects_same_combo_binding() {
        let dictation = ShortcutBinding {
            primary: "T".into(),
            modifiers: vec!["ctrl".into(), "shift".into()],
        };
        let translation = ShortcutBinding {
            primary: "T".into(),
            modifiers: vec!["control".into(), "shift".into()],
        };

        assert_eq!(
            super::reject_dictation_translation_hotkey_overlap(&dictation, &translation),
            Err("翻译快捷键不能和听写快捷键相同".into())
        );
    }

    #[test]
    fn dictation_translation_overlap_allows_distinct_bindings() {
        let dictation = ShortcutBinding {
            primary: "RightControl".into(),
            modifiers: vec![],
        };
        let translation = ShortcutBinding {
            primary: "Shift".into(),
            modifiers: vec![],
        };

        assert!(
            super::reject_dictation_translation_hotkey_overlap(&dictation, &translation).is_ok()
        );
    }

    #[test]
    fn persist_settings_rejects_dictation_translation_overlap() {
        let writer = FakeSettingsWriter::default();
        let binding = ShortcutBinding {
            primary: "RightControl".into(),
            modifiers: vec![],
        };
        let prefs = UserPreferences {
            dictation_hotkey: binding.clone(),
            translation_hotkey: binding,
            ..Default::default()
        };

        assert_eq!(
            persist_settings(&writer, prefs),
            Err("翻译快捷键不能和听写快捷键相同".into())
        );
        assert!(writer.saved.lock().unwrap().is_none());
    }

    #[test]
    fn persist_settings_rejects_translation_switch_style_overlap() {
        let writer = FakeSettingsWriter::default();
        let binding = ShortcutBinding {
            primary: "T".into(),
            modifiers: vec!["cmd".into(), "shift".into()],
        };
        let prefs = UserPreferences {
            translation_hotkey: binding.clone(),
            switch_style_hotkey: binding,
            ..Default::default()
        };

        assert_eq!(
            persist_settings(&writer, prefs),
            Err("切换风格快捷键不能和翻译快捷键相同".into())
        );
        assert!(writer.saved.lock().unwrap().is_none());
    }

    #[test]
    fn persist_settings_rejects_switch_style_open_app_overlap() {
        let writer = FakeSettingsWriter::default();
        let binding = ShortcutBinding {
            primary: "K".into(),
            modifiers: vec!["cmd".into(), "shift".into()],
        };
        let prefs = UserPreferences {
            switch_style_hotkey: binding.clone(),
            open_app_hotkey: binding,
            ..Default::default()
        };

        assert_eq!(
            persist_settings(&writer, prefs),
            Err("打开应用快捷键不能和切换风格快捷键相同".into())
        );
        assert!(writer.saved.lock().unwrap().is_none());
    }

    #[test]
    fn parse_latest_beta_from_atom_picks_first_beta_tagged_entry() {
        // Fixture trimmed from real `releases.atom`：包含一条 stable + 一条 Beta。
        // 解析必须跳过 stable（tag 不以 -beta-tauri 结尾），返回 Beta。
        let body = r#"<?xml version="1.0"?>
<feed>
  <entry>
    <id>tag:github.com,2008:Repository/X/v1.2.23-tauri</id>
    <updated>2026-05-07T09:05:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/appergb/openless/releases/tag/v1.2.23-tauri"/>
    <title>OpenLess v1.2.23-tauri</title>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/X/v1.2.24-2-beta-tauri</id>
    <updated>2026-05-08T01:27:23Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/appergb/openless/releases/tag/v1.2.24-2-beta-tauri"/>
    <title>OpenLess v1.2.24-2-beta-tauri</title>
  </entry>
</feed>"#;
        let got = parse_latest_beta_from_atom(body).expect("must find a Beta entry");
        assert_eq!(got.tag_name, "v1.2.24-2-beta-tauri");
        assert_eq!(
            got.html_url,
            "https://github.com/appergb/openless/releases/tag/v1.2.24-2-beta-tauri"
        );
        assert_eq!(got.published_at, "2026-05-08T01:27:23Z");
    }

    #[test]
    fn parse_latest_beta_from_atom_returns_none_when_only_stable_releases() {
        let body = r#"<feed>
  <entry>
    <link rel="alternate" type="text/html" href="https://github.com/appergb/openless/releases/tag/v1.2.23-tauri"/>
    <updated>2026-05-07T09:05:00Z</updated>
  </entry>
</feed>"#;
        assert!(parse_latest_beta_from_atom(body).is_none());
    }

    #[tokio::test]
    async fn fetch_provider_models_omits_authorization_when_api_key_is_empty() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let mut request = Vec::new();
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request_text = String::from_utf8_lossy(&request);
            assert!(!request_text.contains("Authorization: Bearer"));

            let body = r#"{"data":[{"id":"m1"},{"id":"m2"}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let models = fetch_provider_models(&ProviderConfig {
            base_url: format!("http://{}", addr),
            api_key: String::new(),
        })
        .await
        .unwrap();

        assert_eq!(models, vec!["m1".to_string(), "m2".to_string()]);
        server.join().unwrap();
    }

    #[test]
    fn parse_model_ids_filters_known_unavailable_statuses() {
        let body = r#"{"data":[
            {"id":"doubao-seed-1-6-lite-251015","status":"Shutdown"},
            {"id":"doubao-seed-1-6-flash-250828","status":"Running"},
            {"id":"custom-compatible-model"}
        ]}"#;

        let models = parse_model_ids(body).unwrap();

        assert_eq!(
            models,
            vec![
                "custom-compatible-model".to_string(),
                "doubao-seed-1-6-flash-250828".to_string()
            ]
        );
    }
}
