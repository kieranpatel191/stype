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
    http_client_builder, CodexOAuthConfig, CodexOAuthCredentials, CodexOAuthLLMProvider, LLMError,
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
    StyleMemoryProfile, StylePack, StylePackKind, StylePackRuntimeDiagnostics, StyleSystemPrompts,
    StypeDoctorCheck, StypeDoctorCheckStatus, StypeDoctorStatus, TermPriority, UpdateChannel,
    UserPreferences, VocabPresetStore, WindowsImeStatus,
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
    let _ = app.emit("prefs:changed", &prefs);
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
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("Stype/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("build http client: {e}"))?;
    let resp = client
        .get(&feed_url)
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

#[tauri::command]
pub fn get_credentials() -> CredentialsStatus {
    let snap = CredentialsVault::snapshot();
    let active_asr_provider = CredentialsVault::get_active_asr();
    let active_llm_provider = CredentialsVault::get_active_llm();
    let volcengine_configured = volcengine_configured(&snap);
    let asr_configured = asr_configured_for_provider(&active_asr_provider, &snap);
    let llm_configured = llm_configured_for_provider(&active_llm_provider, &snap);
    let asr_auth_mode = volcengine_asr_auth_mode(&snap).to_string();
    let asr_resource_id = snap.volcengine_resource_id.clone();
    CredentialsStatus {
        active_asr_provider,
        active_llm_provider,
        asr_configured,
        llm_configured,
        asr_auth_mode,
        asr_resource_id,
        volcengine_configured,
        ark_configured: llm_configured,
    }
}

#[tauri::command]
pub fn get_stype_doctor_status(coord: CoordinatorState<'_>) -> StypeDoctorStatus {
    let credentials = get_credentials();
    let (active_llm_provider, default_llm_model) = current_llm_provider_model();
    let microphone = permissions::check_microphone();
    let accessibility = permissions::check_accessibility();
    let hotkey = coord.hotkey_status();
    let history = coord.history().list();
    let vocab = coord.vocab().list();
    let latest = history
        .as_ref()
        .ok()
        .and_then(|items| items.iter().max_by_key(|session| &session.created_at));
    let latest_error = latest
        .and_then(|session| session.error_code.as_deref())
        .unwrap_or("");
    let latest_error_kind = classify_stype_doctor_error(latest_error);

    let history_check = match &history {
        Ok(items) => doctor_check(
            "historySave",
            "History 保存能力",
            StypeDoctorCheckStatus::Ok,
            format!("可读取 {} 条历史记录。", items.len()),
            "继续保留 raw/final/latency 证据链。",
        ),
        Err(error) => doctor_check(
            "historySave",
            "History 保存能力",
            StypeDoctorCheckStatus::Blocked,
            format!("History 读取失败：{error}"),
            "检查本机数据目录权限。",
        ),
    };

    let vocab_check = match &vocab {
        Ok(entries) => {
            let enabled_count = entries.iter().filter(|entry| entry.enabled).count();
            if enabled_count > 0 {
                doctor_check(
                    "personalTerms",
                    "个人词条生效能力",
                    StypeDoctorCheckStatus::Ok,
                    format!("{enabled_count} 个启用词条可用于纠错。"),
                    "继续从 History 把常错词加入词汇表。",
                )
            } else {
                doctor_check(
                    "personalTerms",
                    "个人词条生效能力",
                    StypeDoctorCheckStatus::Warning,
                    "还没有启用的个人词条。".into(),
                    "从 History 的学习入口添加常错词。",
                )
            }
        }
        Err(error) => doctor_check(
            "personalTerms",
            "个人词条生效能力",
            StypeDoctorCheckStatus::Blocked,
            format!("词汇表读取失败：{error}"),
            "检查本机词汇表文件权限。",
        ),
    };

    let asr_connection_status = if !credentials.asr_configured {
        StypeDoctorCheckStatus::Blocked
    } else if latest_error_kind == Some("asr") {
        StypeDoctorCheckStatus::Blocked
    } else if latest.is_some_and(|session| session.error_code.is_none()) {
        StypeDoctorCheckStatus::Ok
    } else {
        StypeDoctorCheckStatus::Unknown
    };
    let asr_connection_detail = match asr_connection_status {
        StypeDoctorCheckStatus::Ok => "最近一次会话没有 ASR 错误。".into(),
        StypeDoctorCheckStatus::Blocked if !credentials.asr_configured => {
            "ASR 尚未配置，无法连接。".into()
        }
        StypeDoctorCheckStatus::Blocked => format!("最近一次 ASR 错误：{latest_error}"),
        _ => "尚未完成本轮真实 ASR 连接验证。".into(),
    };

    let llm_validation = llm_validation_snapshot_for(&active_llm_provider, &default_llm_model);
    let llm_callable_status = stype_doctor_llm_callable_status(
        credentials.llm_configured,
        latest_error_kind,
        llm_validation.as_ref(),
    );
    let llm_callable_detail = match llm_callable_status {
        StypeDoctorCheckStatus::Ok => {
            let checked_at = llm_validation
                .as_ref()
                .map(|snapshot| snapshot.checked_at.as_str())
                .unwrap_or("unknown");
            format!("默认模型 {default_llm_model} 已通过主动验证：{checked_at}。")
        }
        StypeDoctorCheckStatus::Warning if !credentials.llm_configured => {
            "LLM 尚未配置；Raw 输入仍可试用，润色/QA 不可用。".into()
        }
        StypeDoctorCheckStatus::Blocked
            if latest_error_kind != Some("llm")
                && llm_validation.as_ref().is_some_and(|snapshot| !snapshot.ok) =>
        {
            let error_class = llm_validation
                .as_ref()
                .and_then(|snapshot| snapshot.error_class.as_deref())
                .unwrap_or("ValidationFailed");
            format!("默认模型 {default_llm_model} 最近主动验证失败：{error_class}。")
        }
        StypeDoctorCheckStatus::Blocked => format!("最近一次 LLM 错误：{latest_error}"),
        _ => format!(
            "默认模型 {default_llm_model} 尚未主动验证；最近 Raw 输入成功不会被当作模型可调用。"
        ),
    };

    let insertion_check = match latest {
        Some(session)
            if matches!(
                session.insert_status,
                InsertStatus::Inserted | InsertStatus::PasteSent
            ) =>
        {
            doctor_check(
                "targetInsertion",
                "目标应用插入能力",
                StypeDoctorCheckStatus::Ok,
                "最近一次会话已写入目标应用。".into(),
                "继续用 TextEdit 做发版前 smoke。",
            )
        }
        Some(session) if session.insert_status == InsertStatus::CopiedFallback => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Warning,
            "最近一次使用剪贴板兜底。".into(),
            "确认辅助功能权限后重试目标应用插入。",
        ),
        Some(session) if session.insert_status == InsertStatus::Failed => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Blocked,
            "最近一次插入失败。".into(),
            "先用 TextEdit 重测；失败时保留日志。",
        ),
        _ => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Unknown,
            "尚无可判断的插入记录。".into(),
            "打开 TextEdit 说一句测试文本。",
        ),
    };

    let checks = vec![
        doctor_check(
            "microphone",
            "麦克风权限",
            permission_status_to_doctor(microphone),
            format!("当前状态：{microphone:?}"),
            "在系统设置里允许 Stype 使用麦克风。",
        ),
        doctor_check(
            "accessibility",
            "辅助功能权限",
            permission_status_to_doctor(accessibility),
            format!("当前状态：{accessibility:?}"),
            "打开系统设置并重新勾选 Stype。",
        ),
        doctor_check(
            "asrConfigured",
            "ASR 配置",
            if credentials.asr_configured {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Blocked
            },
            format!("当前 ASR：{}", credentials.active_asr_provider),
            "前往 Settings 填写火山 API Key 或选择本地 ASR。",
        ),
        doctor_check(
            "asrConnection",
            "ASR 连接",
            asr_connection_status,
            asr_connection_detail,
            "用 TextEdit 做一次真实语音输入验证。",
        ),
        doctor_check(
            "llmConfigured",
            "LLM 配置",
            if credentials.llm_configured {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Warning
            },
            format!("当前 LLM：{}", credentials.active_llm_provider),
            "LLM 可缺省，未配置时先用原文输入；需要润色再填 Ark Key。",
        ),
        doctor_check(
            "llmCallable",
            "默认 LLM 模型可调用性",
            llm_callable_status,
            llm_callable_detail,
            "使用 doubao-1-5-lite-32k-250115，或在火山方舟开通当前模型。",
        ),
        doctor_check(
            "hotkey",
            "热键安装状态",
            if hotkey.state == HotkeyStatusState::Installed {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Blocked
            },
            hotkey
                .message
                .unwrap_or_else(|| format!("当前状态：{:?}", hotkey.state)),
            "重启 App；如仍失败，检查辅助功能权限。",
        ),
        insertion_check,
        history_check,
        vocab_check,
    ];
    let ready_for_trial = checks
        .iter()
        .all(|check| check.status != StypeDoctorCheckStatus::Blocked);

    StypeDoctorStatus {
        ready_for_trial,
        generated_at: Utc::now().to_rfc3339(),
        checks,
    }
}

fn doctor_check(
    id: &str,
    label: &str,
    status: StypeDoctorCheckStatus,
    detail: String,
    next_action: &str,
) -> StypeDoctorCheck {
    StypeDoctorCheck {
        id: id.into(),
        label: label.into(),
        status,
        detail,
        next_action: next_action.into(),
    }
}

fn permission_status_to_doctor(status: PermissionStatus) -> StypeDoctorCheckStatus {
    match status {
        PermissionStatus::Granted | PermissionStatus::NotApplicable => StypeDoctorCheckStatus::Ok,
        PermissionStatus::Denied | PermissionStatus::Restricted => StypeDoctorCheckStatus::Blocked,
        PermissionStatus::NotDetermined => StypeDoctorCheckStatus::Warning,
    }
}

fn stype_doctor_llm_callable_status(
    llm_configured: bool,
    latest_error_kind: Option<&str>,
    validation: Option<&ProviderValidationSnapshot>,
) -> StypeDoctorCheckStatus {
    if !llm_configured {
        return StypeDoctorCheckStatus::Warning;
    }
    if latest_error_kind == Some("llm") {
        return StypeDoctorCheckStatus::Blocked;
    }
    if let Some(validation) = validation {
        return if validation.ok {
            StypeDoctorCheckStatus::Ok
        } else {
            StypeDoctorCheckStatus::Blocked
        };
    }
    StypeDoctorCheckStatus::Unknown
}

fn current_llm_provider_model() -> (String, String) {
    let provider = CredentialsVault::get_active_llm();
    let snap = CredentialsVault::snapshot();
    let fallback = if provider == CODEX_OAUTH_PROVIDER_ID {
        CODEX_DEFAULT_MODEL
    } else {
        ARK_DEFAULT_LLM_MODEL
    };
    let model = snap
        .ark_model_id
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .unwrap_or(fallback)
        .to_string();
    let normalized = normalize_active_llm_model(&provider, model);
    (provider, normalized)
}

fn normalize_active_llm_model(provider: &str, model: String) -> String {
    let trimmed = model.trim();
    if provider == "ark" && trimmed.eq_ignore_ascii_case(ARK_DEFAULT_LLM_MODEL) {
        ARK_DEFAULT_LLM_MODEL.to_string()
    } else {
        trimmed.to_string()
    }
}

fn llm_validation_snapshot_for(provider: &str, model: &str) -> Option<ProviderValidationSnapshot> {
    LLM_VALIDATION_CACHE
        .lock()
        .clone()
        .filter(|snapshot| snapshot.provider == provider && snapshot.model == model)
}

fn remember_llm_validation(provider: String, model: String, result: &Result<(), String>) {
    let snapshot = ProviderValidationSnapshot {
        provider,
        model,
        ok: result.is_ok(),
        checked_at: Utc::now().to_rfc3339(),
        error_class: result
            .as_ref()
            .err()
            .map(|error| provider_validation_error_class(error).to_string()),
    };
    *LLM_VALIDATION_CACHE.lock() = Some(snapshot);
}

fn clear_llm_validation_cache() {
    *LLM_VALIDATION_CACHE.lock() = None;
}

fn credential_account_affects_llm_validation(account: CredentialAccount) -> bool {
    matches!(
        account,
        CredentialAccount::ArkApiKey
            | CredentialAccount::ArkModelId
            | CredentialAccount::ArkEndpoint
    )
}

fn provider_validation_error_class(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("modelnotopen") {
        "ModelNotOpen"
    } else if lower.contains("providerhttpstatus:401") || lower.contains("http 401") {
        "HTTP_401"
    } else if lower.contains("providerhttpstatus:403") || lower.contains("http 403") {
        "HTTP_403"
    } else if lower.contains("providerhttpstatus:429") || lower.contains("http 429") {
        "HTTP_429"
    } else if lower.contains("llmmodelmissing") {
        "ModelMissing"
    } else if lower.contains("endpoint") {
        "EndpointMissing"
    } else if lower.contains("api key") || lower.contains("authentication") {
        "Authentication"
    } else if lower.contains("timeout") {
        "Timeout"
    } else if lower.contains("network") {
        "Network"
    } else {
        "ValidationFailed"
    }
}

fn classify_stype_doctor_error(error: &str) -> Option<&'static str> {
    let lower = error.to_ascii_lowercase();
    if lower.contains("modelnotopen")
        || lower.contains("authentication")
        || lower.contains("llm")
        || lower.contains("ark")
    {
        Some("llm")
    } else if lower.contains("asr")
        || lower.contains("volc")
        || lower.contains("403")
        || lower.contains("4500")
    {
        Some("asr")
    } else {
        None
    }
}

fn volcengine_configured(snap: &CredentialsSnapshot) -> bool {
    let resource_ready = snap
        .volcengine_resource_id
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(true);
    resource_ready
        && (configured(&snap.asr_api_key)
            || (configured(&snap.volcengine_app_key) && configured(&snap.volcengine_access_key)))
}

fn volcengine_asr_auth_mode(snap: &CredentialsSnapshot) -> &'static str {
    if configured(&snap.asr_api_key) {
        "apiKey"
    } else if configured(&snap.volcengine_app_key) && configured(&snap.volcengine_access_key) {
        "legacy"
    } else {
        "missing"
    }
}

fn asr_configured_for_provider(provider: &str, snap: &CredentialsSnapshot) -> bool {
    if matches!(provider, "volcengine" | "morewater") {
        return volcengine_configured(snap);
    }
    if provider == crate::asr::local::PROVIDER_ID || active_foundry_asr_is_supported(provider) {
        // 本地 ASR 不依赖云端凭据。
        return true;
    }
    if provider == crate::asr::bailian::PROVIDER_ID {
        return configured(&snap.asr_api_key);
    }
    configured(&snap.asr_endpoint) && configured(&snap.asr_model)
}

fn llm_configured_for_provider(provider: &str, snap: &CredentialsSnapshot) -> bool {
    if provider == CODEX_OAUTH_PROVIDER_ID {
        return CodexOAuthCredentials::load_default().is_ok();
    }
    let endpoint = snap.ark_endpoint.as_deref().unwrap_or_default();
    let endpoint_and_model = configured(&snap.ark_endpoint) && configured(&snap.ark_model_id);
    if endpoint_and_model
        && llm_provider_default_endpoint(provider)
            .map(|default| same_llm_endpoint(endpoint, default))
            .unwrap_or(false)
    {
        return configured(&snap.ark_api_key);
    }
    endpoint_and_model
}

fn llm_provider_default_endpoint(provider: &str) -> Option<&'static str> {
    match provider {
        "ark" => Some("https://ark.cn-beijing.volces.com/api/v3"),
        "deepseek" => Some("https://api.deepseek.com/v1"),
        "siliconflow" => Some("https://api.siliconflow.cn/v1"),
        "openai" => Some("https://api.openai.com/v1"),
        // 谷歌 Gemini 原生 API（v1beta）。后端 llm_gemini.rs 会拼成
        // `{baseUrl}/models/{model}:generateContent`，认证用 x-goog-api-key 头。
        "gemini" => Some("https://generativelanguage.googleapis.com/v1beta"),
        "mimo" => Some("https://api.xiaomimimo.com/v1"),
        "cometapi" => Some("https://api.cometapi.com/v1"),
        "openrouterFree" => Some("https://openrouter.ai/api/v1"),
        "alibabaCoding" => Some("https://coding-intl.dashscope.aliyuncs.com/v1"),
        "codingPlanX" => Some("https://api.codingplanx.ai/v1"),
        _ => None,
    }
}

fn same_llm_endpoint(a: &str, b: &str) -> bool {
    fn normalize(value: &str) -> &str {
        value
            .trim()
            .trim_end_matches('/')
            .trim_end_matches("/chat/completions")
            .trim_end_matches('/')
    }
    normalize(a).eq_ignore_ascii_case(normalize(b))
}

fn configured(field: &Option<String>) -> bool {
    field
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalAsrReleasePlan {
    qwen: bool,
    foundry: bool,
}

fn local_asr_release_plan_for_provider(provider: &str) -> LocalAsrReleasePlan {
    LocalAsrReleasePlan {
        qwen: provider != crate::asr::local::PROVIDER_ID,
        foundry: provider != FOUNDRY_LOCAL_PROVIDER_ID,
    }
}

async fn release_foundry_runtime_if_inactive(
    runtime: &Arc<FoundryLocalRuntime>,
    release_foundry: bool,
) {
    if release_foundry {
        runtime.request_cancel_prepare();
        if let Err(error) = runtime.release_now().await {
            log::warn!("[foundry-asr] release inactive runtime failed: {error:#}");
        }
    }
}

#[tauri::command]
pub fn set_credential(window: Window, account: String, value: String) -> Result<(), String> {
    ensure_main_window(&window)?;
    let acc = parse_account(&account)?;
    let result = if value.is_empty() {
        CredentialsVault::remove(acc).map_err(|e| e.to_string())
    } else {
        CredentialsVault::set(acc, &value).map_err(|e| e.to_string())
    };
    if result.is_ok() && credential_account_affects_llm_validation(acc) {
        clear_llm_validation_cache();
    }
    result
}

#[tauri::command]
pub async fn set_active_asr_provider(
    coord: CoordinatorState<'_>,
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
    provider: String,
) -> Result<(), String> {
    if provider == FOUNDRY_LOCAL_PROVIDER_ID && !active_foundry_asr_is_supported(&provider) {
        return Err("Foundry Local Whisper is only available on Windows".to_string());
    }
    CredentialsVault::set_active_asr_provider(&provider).map_err(|e| e.to_string())?;
    let release_plan = local_asr_release_plan_for_provider(&provider);
    if provider == crate::asr::local::PROVIDER_ID {
        // 切到本地 ASR → 后台预加载模型，下次按 hotkey 时不必等数秒。
        coord.preload_local_asr_in_background();
    }
    if release_plan.qwen {
        // 切回云端 → 用户已不需要本地引擎，立刻释放 1.2GB+ RAM；不释放的话只会等到
        // schedule_local_asr_release 的下一次 dictation 才触发，而切回云端后根本不会
        // 再走 local 路径，引擎会驻留到进程退出。
        coord.release_local_asr_engine();
    }
    release_foundry_runtime_if_inactive(runtime.inner(), release_plan.foundry).await;
    Ok(())
}

#[tauri::command]
pub fn set_active_llm_provider(provider: String) -> Result<(), String> {
    let result = CredentialsVault::set_active_llm_provider(&provider).map_err(|e| e.to_string());
    if result.is_ok() {
        clear_llm_validation_cache();
    }
    result
}

/// 读出某个账号的实际值（用于设置页预填表单）。
/// 凭据来自系统凭据库；只允许主设置窗口读取 raw secret，避免胶囊 / QA 等辅助窗口默认暴露。
#[tauri::command]
pub fn read_credential(window: Window, account: String) -> Result<Option<String>, String> {
    ensure_main_window(&window)?;
    let acc = parse_account(&account)?;
    CredentialsVault::get(acc).map_err(|e| e.to_string())
}

fn ensure_main_window(window: &Window) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("credential access is only allowed from the main window".to_string())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCheckResult {
    ok: bool,
}

#[derive(Serialize)]
pub struct ProviderModelsResult {
    models: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantModelSourceStatus {
    custom_base_url: String,
    api_key_configured: bool,
}

#[tauri::command]
pub async fn validate_provider_credentials(kind: String) -> Result<ProviderCheckResult, String> {
    match kind.as_str() {
        "llm" => {
            let (provider, model) = current_llm_provider_model();
            log::info!("[provider-check] validate llm start provider={provider} model={model}");
            let result = validate_llm_provider().await;
            if let Err(error) = &result {
                log::warn!(
                    "[provider-check] validate llm failed provider={provider} model={model} error_class={}",
                    provider_validation_error_class(error)
                );
            } else {
                log::info!("[provider-check] validate llm ok provider={provider} model={model}");
            }
            remember_llm_validation(provider, model, &result);
            result.map(|()| ProviderCheckResult { ok: true })
        }
        "asr" => {
            let provider = CredentialsVault::get_active_asr();
            log::info!("[provider-check] validate asr start provider={provider}");
            let result = validate_asr_provider().await;
            if let Err(error) = &result {
                log::warn!(
                    "[provider-check] validate asr failed provider={provider} error_class={}",
                    provider_validation_error_class(error)
                );
            } else {
                log::info!("[provider-check] validate asr ok provider={provider}");
            }
            result.map(|()| ProviderCheckResult { ok: true })
        }
        _ => Err(format!("unknown provider kind: {kind}")),
    }
}

#[tauri::command]
pub async fn list_provider_models(kind: String) -> Result<ProviderModelsResult, String> {
    if kind == "asr" && matches!(CredentialsVault::get_active_asr().as_str(), "volcengine" | "morewater") {
        return Ok(ProviderModelsResult {
            models: crate::asr::VolcengineCredentials::known_resource_ids()
                .iter()
                .map(|resource_id| (*resource_id).to_string())
                .collect(),
        });
    }
    if kind == "asr" && CredentialsVault::get_active_asr() == crate::asr::bailian::PROVIDER_ID {
        return Ok(ProviderModelsResult {
            models: vec![crate::asr::bailian::DEFAULT_MODEL.to_string()],
        });
    }
    if kind == "llm" && CredentialsVault::get_active_llm() == CODEX_OAUTH_PROVIDER_ID {
        return Ok(ProviderModelsResult {
            models: vec![
                CODEX_DEFAULT_MODEL.to_string(),
                "gpt-5.3-codex".to_string(),
                "gpt-5.4".to_string(),
                "gpt-5.5".to_string(),
            ],
        });
    }
    let config = read_openai_provider_config(&kind)?;
    fetch_provider_models(&config)
        .await
        .map(|models| ProviderModelsResult { models })
}

#[tauri::command]
pub fn assistant_get_model_source_status(
    coord: CoordinatorState<'_>,
) -> Result<AssistantModelSourceStatus, String> {
    let prefs = coord.prefs().get();
    let api_key_configured = CredentialsVault::get(CredentialAccount::AssistantApiKey)
        .map_err(|e| e.to_string())?
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    Ok(AssistantModelSourceStatus {
        custom_base_url: prefs.assistant_custom_base_url,
        api_key_configured,
    })
}

#[tauri::command]
pub async fn assistant_list_models(
    coord: CoordinatorState<'_>,
) -> Result<ProviderModelsResult, String> {
    let prefs = coord.prefs().get();
    let custom_base_url = prefs.assistant_custom_base_url.trim().to_string();
    if custom_base_url.is_empty() {
        return list_provider_models("llm".to_string()).await;
    }
    let api_key = CredentialsVault::get(CredentialAccount::AssistantApiKey)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if api_key.trim().is_empty() {
        return Err("助手 API Key 为空".to_string());
    }
    fetch_provider_models(&ProviderConfig {
        base_url: custom_base_url,
        api_key,
    })
    .await
    .map(|models| ProviderModelsResult { models })
}

struct ProviderConfig {
    base_url: String,
    api_key: String,
}

fn read_openai_provider_config(kind: &str) -> Result<ProviderConfig, String> {
    let (api_key_account, endpoint_account, api_key_required) = match kind {
        "llm" => (
            CredentialAccount::ArkApiKey,
            CredentialAccount::ArkEndpoint,
            false,
        ),
        "asr" => (
            CredentialAccount::AsrApiKey,
            CredentialAccount::AsrEndpoint,
            true,
        ),
        _ => return Err(format!("unknown provider kind: {kind}")),
    };
    let api_key = CredentialsVault::get(api_key_account)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let base_url = CredentialsVault::get(endpoint_account)
        .map_err(|e| e.to_string())?
        .or_else(|| {
            if kind == "llm" {
                llm_provider_default_endpoint(&CredentialsVault::get_active_llm())
                    .map(str::to_string)
            } else {
                None
            }
        })
        .unwrap_or_default();
    if api_key_required && api_key.trim().is_empty() {
        return Err("API Key 为空".to_string());
    }
    if base_url.trim().is_empty() {
        return Err("Endpoint 为空".to_string());
    }
    Ok(ProviderConfig { base_url, api_key })
}

async fn validate_llm_provider() -> Result<(), String> {
    let llm_thinking_enabled = PreferencesStore::new()
        .map_err(|e| e.to_string())?
        .get()
        .llm_thinking_enabled;
    if CredentialsVault::get_active_llm() == CODEX_OAUTH_PROVIDER_ID {
        let model = CredentialsVault::get(CredentialAccount::ArkModelId)
            .map_err(|e| e.to_string())?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| CODEX_DEFAULT_MODEL.to_string());
        let model = normalize_active_llm_model(CODEX_OAUTH_PROVIDER_ID, model);
        let provider = CodexOAuthLLMProvider::new(
            CodexOAuthConfig::new(model).with_thinking_enabled(llm_thinking_enabled),
        );
        return provider
            .polish(
                "验证连接",
                PolishMode::Raw,
                &[],
                "",
                &[],
                ChineseScriptPreference::Auto,
                OutputLanguagePreference::Auto,
                None,
                &[],
            )
            .await
            .map(|_| ())
            .map_err(llm_validation_error_message);
    }

    let config = read_openai_provider_config("llm")?;
    let active_llm = CredentialsVault::get_active_llm();
    let model = CredentialsVault::get(CredentialAccount::ArkModelId)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "llmModelMissing".to_string())?;
    let model = normalize_active_llm_model(&active_llm, model);
    let provider = OpenAICompatibleLLMProvider::new(
        OpenAICompatibleConfig::new(
            active_llm.clone(),
            active_llm,
            config.base_url,
            config.api_key,
            model,
        )
        .with_thinking_enabled(llm_thinking_enabled),
    );
    provider
        .polish(
            "验证连接",
            PolishMode::Raw,
            &[],
            "",
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            None,
            &[],
        )
        .await
        .map(|_| ())
        .map_err(llm_validation_error_message)
}

fn llm_validation_error_message(error: LLMError) -> String {
    match error {
        LLMError::InvalidResponse { body, .. }
            if body.to_ascii_lowercase().contains("modelnotopen") =>
        {
            "llmModelNotOpen".to_string()
        }
        LLMError::InvalidResponse { status, .. } => {
            format!("providerHttpStatus:{status}")
        }
        other => other.to_string(),
    }
}

async fn validate_asr_provider() -> Result<(), String> {
    let active_asr = CredentialsVault::get_active_asr();
    match asr_validation_route(&active_asr) {
        AsrValidationRoute::Keyless => return Ok(()),
        AsrValidationRoute::Volcengine => return validate_volcengine_asr_provider().await,
        AsrValidationRoute::Bailian => return validate_bailian_asr_provider().await,
        AsrValidationRoute::OpenAiCompatible => {}
    }

    let config = read_openai_provider_config("asr")?;
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "asrModelMissing".to_string())?;
    validate_asr_transcription(&config, model.trim()).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AsrValidationRoute {
    Keyless,
    Volcengine,
    Bailian,
    OpenAiCompatible,
}

fn asr_validation_route(provider: &str) -> AsrValidationRoute {
    if active_asr_is_keyless_for_validation(provider) {
        AsrValidationRoute::Keyless
    } else if matches!(provider, "volcengine" | "morewater") {
        AsrValidationRoute::Volcengine
    } else if provider == crate::asr::bailian::PROVIDER_ID {
        AsrValidationRoute::Bailian
    } else {
        AsrValidationRoute::OpenAiCompatible
    }
}

fn validate_volcengine_asr_credentials_shape(
    credentials: &crate::asr::VolcengineCredentials,
) -> Result<(), String> {
    let looks_like_ark_key = [
        credentials.api_key.as_str(),
        credentials.app_id.as_str(),
        credentials.access_token.as_str(),
    ]
    .iter()
    .any(|value| value.trim().to_ascii_lowercase().starts_with("ark-"));
    if looks_like_ark_key {
        return Err("volcengineAsrKeyLooksLikeArk".to_string());
    }
    Ok(())
}

fn volcengine_asr_validation_error_message(error: crate::asr::VolcengineASRError) -> String {
    let message = error.to_string();
    if message.contains("HTTP 401") {
        "volcengineAsrUnauthorized".to_string()
    } else {
        message
    }
}

async fn validate_volcengine_asr_provider() -> Result<(), String> {
    let snap = CredentialsVault::snapshot();
    let credentials = crate::asr::VolcengineCredentials {
        endpoint: snap.asr_endpoint.unwrap_or_default(),
        api_key: snap.asr_api_key.unwrap_or_default(),
        app_id: snap.volcengine_app_key.unwrap_or_default(),
        access_token: snap.volcengine_access_key.unwrap_or_default(),
        resource_id: snap.volcengine_resource_id.unwrap_or_else(|| {
            crate::asr::VolcengineCredentials::default_resource_id().to_string()
        }),
    };
    if !credentials.is_configured() {
        return Err("API Key 为空".to_string());
    }
    validate_volcengine_asr_credentials_shape(&credentials)?;
    let asr = Arc::new(crate::asr::VolcengineStreamingASR::new(
        credentials,
        Vec::new(),
    ));
    let result = asr
        .open_session()
        .await
        .map_err(volcengine_asr_validation_error_message);
    asr.cancel();
    result
}

async fn validate_bailian_asr_provider() -> Result<(), String> {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if api_key.trim().is_empty() {
        return Err("API Key 为空".to_string());
    }
    let endpoint = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_ENDPOINT.to_string());
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_MODEL.to_string());
    let vocabulary_id = CredentialsVault::get(CredentialAccount::AsrVocabularyId)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty());
    let asr = std::sync::Arc::new(crate::asr::BailianRealtimeASR::new(
        crate::asr::BailianCredentials {
            api_key,
            endpoint,
            model,
            vocabulary_id,
        },
    ));
    asr.open_session().await.map_err(|e| e.to_string())?;
    crate::asr::AudioConsumer::consume_pcm_chunk(
        &*asr,
        &vec![0u8; crate::asr::bailian::TARGET_AUDIO_CHUNK_BYTES],
    );
    asr.send_last_frame().await.map_err(|e| e.to_string())?;
    asr.await_final_result()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn active_asr_is_keyless_for_validation(provider: &str) -> bool {
    provider == crate::asr::local::PROVIDER_ID || active_foundry_asr_is_supported(provider)
}

fn active_foundry_asr_is_supported(provider: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        provider == FOUNDRY_LOCAL_PROVIDER_ID
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = provider;
        false
    }
}

async fn validate_asr_transcription(config: &ProviderConfig, model: &str) -> Result<(), String> {
    const MAX_ASR_VALIDATE_BODY_BYTES: usize = 1024 * 1024;
    let url = asr_transcriptions_url(&config.base_url)?;
    let wav = encode_wav_16k_mono_silence(250);
    let wav_part = reqwest::multipart::Part::bytes(wav)
        .file_name("openless-asr-check.wav")
        .mime_str("audio/wav")
        .map_err(|e| format!("请求体构建失败: {e}"))?;
    let form = reqwest::multipart::Form::new()
        .part("file", wav_part)
        .text("model", model.to_string());
    let client = http_client_builder(&url, 20)
        .build()
        .map_err(|_| "providerClientInitFailed".to_string())?;
    let response = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", config.api_key))
        .multipart(form)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "providerRequestTimeout".to_string()
            } else {
                "providerNetworkError".to_string()
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("providerHttpStatus:{}", status.as_u16()));
    }
    if let Some(len) = response.content_length() {
        if len as usize > MAX_ASR_VALIDATE_BODY_BYTES {
            return Err("providerResponseTooLarge".to_string());
        }
    }
    use futures_util::StreamExt;
    let mut body = Vec::<u8>::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "providerReadResponseFailed".to_string())?;
        if body.len().saturating_add(chunk.len()) > MAX_ASR_VALIDATE_BODY_BYTES {
            return Err("providerResponseTooLarge".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value = serde_json::from_slice(&body).map_err(|_| "asrInvalidJson".to_string())?;
    if !json.is_object() || json.get("text").is_none() {
        return Err("asrMissingTextField".to_string());
    }
    Ok(())
}

fn asr_transcriptions_url(base_url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(base_url.trim()).map_err(|_| "endpointInvalid".to_string())?;
    let host = parsed.host_str().unwrap_or_default();
    let localhost = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
    if parsed.scheme() != "https" && !localhost {
        return Err("endpointMustUseHttps".to_string());
    }

    // Work on the URL path only so we don't corrupt query parameters.
    let mut url = parsed.clone();
    let path = parsed.path().trim_end_matches('/');
    let next_path = if path.ends_with("/audio/transcriptions") {
        path.to_string()
    } else if path.ends_with("/audio") {
        format!("{path}/transcriptions")
    } else if let Some(prefix) = path.strip_suffix("/chat/completions") {
        format!("{prefix}/audio/transcriptions")
    } else {
        format!("{path}/audio/transcriptions")
    };
    url.set_path(&next_path);
    Ok(url.to_string())
}

fn encode_wav_16k_mono_silence(duration_ms: u32) -> Vec<u8> {
    let sample_rate: u32 = 16_000;
    let num_channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let samples = (sample_rate as usize * duration_ms as usize) / 1000;
    let pcm_len = samples * bytes_per_sample;
    let data_size = pcm_len as u32;
    let byte_rate = sample_rate * num_channels as u32 * bits_per_sample as u32 / 8;
    let block_align = num_channels * bits_per_sample / 8;
    let chunk_size = 36 + data_size;

    let mut wav = Vec::with_capacity(44 + pcm_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&chunk_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&num_channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    wav.resize(44 + pcm_len, 0);
    wav
}

async fn fetch_provider_models(config: &ProviderConfig) -> Result<Vec<String>, String> {
    let url = models_url(&config.base_url);
    let is_gemini = is_gemini_base_url(&config.base_url);
    log::info!("[provider-check] GET {url} (gemini={is_gemini})");
    let client = http_client_builder(&config.base_url, 15)
        .build()
        .map_err(|e| format!("HTTP client 初始化失败: {e}"))?;
    let mut request = client.get(&url);
    if !config.api_key.trim().is_empty() {
        // 谷歌原生 generativelanguage.googleapis.com 不识别 Bearer Authorization,
        // 必须用 x-goog-api-key 头。其它 OpenAI 兼容 provider 仍走 Bearer。
        if is_gemini {
            request = request.header("x-goog-api-key", config.api_key.as_str());
        } else {
            request = request.header("Authorization", format!("Bearer {}", config.api_key));
        }
    }
    let response = request.send().await.map_err(|e| {
        if e.is_timeout() {
            "请求超时".to_string()
        } else {
            format!("网络错误: {e}")
        }
    })?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("读取响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("providerHttpStatus:{}", status.as_u16()));
    }
    if is_gemini {
        parse_gemini_model_ids(&body)
    } else {
        parse_model_ids(&body)
    }
}

fn is_gemini_base_url(base_url: &str) -> bool {
    base_url.contains("generativelanguage.googleapis.com")
}

fn models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/models") {
        return trimmed.to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/chat/completions") {
        return format!("{prefix}/models");
    }
    format!("{trimmed}/models")
}

fn parse_model_ids(body: &str) -> Result<Vec<String>, String> {
    let json: Value =
        serde_json::from_str(body).map_err(|e| format!("模型列表不是有效 JSON: {e}"))?;
    let data = json
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "模型列表缺少 data 数组".to_string())?;
    let mut models = data
        .iter()
        .filter(|item| model_list_item_is_available(item))
        .filter_map(|item| item.get("id").and_then(|id| id.as_str()))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    models.sort();
    models.dedup();
    Ok(models)
}

fn model_list_item_is_available(item: &Value) -> bool {
    let unavailable = ["shutdown", "offline", "disabled", "deleted"];
    ["status", "model_status", "state"]
        .iter()
        .filter_map(|key| item.get(*key).and_then(|value| value.as_str()))
        .map(|status| status.trim().to_ascii_lowercase())
        .all(|status| !unavailable.contains(&status.as_str()))
}

/// 谷歌 v1beta/models 响应形状：`{models: [{name: "models/gemini-2.5-flash",
/// supportedGenerationMethods: ["generateContent", ...], ...}, ...]}`。
/// 与 OpenAI `{data: [{id: "..."}]}` 不兼容，所以单独解析；name 字段去掉
/// "models/" 前缀后即是 ProviderTools「拉取模型」按钮可直接写入 ark.model_id
/// 的字符串。
///
/// 过滤：只保留声明支持 `generateContent` 的模型——Google 的 model list 同时
/// 暴露 embedding (`gemini-embedding-2`)、TTS、image 等不支持
/// generateContent 的家族；用户选中那种 ID 后 polish 必失败（PR #398 pr_agent
/// 漏洞反馈）。`supportedGenerationMethods` 字段缺失时保守保留——某些 preview
/// 模型可能未暴露这个字段，宁误显示也不要把新模型挡在外面。
fn parse_gemini_model_ids(body: &str) -> Result<Vec<String>, String> {
    let json: Value =
        serde_json::from_str(body).map_err(|e| format!("模型列表不是有效 JSON: {e}"))?;
    let models = json
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Gemini 模型列表缺少 models 数组".to_string())?;
    let mut ids = models
        .iter()
        .filter(|item| {
            match item
                .get("supportedGenerationMethods")
                .and_then(|v| v.as_array())
            {
                Some(methods) => methods
                    .iter()
                    .any(|m| m.as_str() == Some("generateContent")),
                None => true, // 字段缺失：保守包含
            }
        })
        .filter_map(|item| item.get("name").and_then(|n| n.as_str()))
        .map(|name| {
            name.strip_prefix("models/")
                .unwrap_or(name)
                .trim()
                .to_string()
        })
        .filter(|id| !id.is_empty())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn parse_account(s: &str) -> Result<CredentialAccount, String> {
    match s {
        "volcengine.app_key" => Ok(CredentialAccount::VolcengineAppKey),
        "volcengine.access_key" => Ok(CredentialAccount::VolcengineAccessKey),
        "volcengine.resource_id" => Ok(CredentialAccount::VolcengineResourceId),
        "ark.api_key" => Ok(CredentialAccount::ArkApiKey),
        "assistant.api_key" => Ok(CredentialAccount::AssistantApiKey),
        "ark.model_id" => Ok(CredentialAccount::ArkModelId),
        "ark.endpoint" => Ok(CredentialAccount::ArkEndpoint),
        "asr.api_key" => Ok(CredentialAccount::AsrApiKey),
        "asr.endpoint" => Ok(CredentialAccount::AsrEndpoint),
        "asr.model" => Ok(CredentialAccount::AsrModel),
        "asr.vocabulary_id" => Ok(CredentialAccount::AsrVocabularyId),
        _ => Err(format!("unknown account: {s}")),
    }
}

// ─────────────────────────── history ───────────────────────────

#[tauri::command]
pub fn list_history(coord: CoordinatorState<'_>) -> Result<Vec<DictationSession>, String> {
    coord.history().list().map_err(|e| e.to_string())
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
enum HistoryExportVariant {
    Raw,
    Agent,
    Both,
}

fn parse_history_export_variant(value: &str) -> Result<HistoryExportVariant, String> {
    match value {
        "raw" => Ok(HistoryExportVariant::Raw),
        "agent" | "final" => Ok(HistoryExportVariant::Agent),
        "both" => Ok(HistoryExportVariant::Both),
        other => Err(format!("unknown history export variant: {other}")),
    }
}

fn format_history_export(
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

fn non_empty_history_text(text: &str) -> &str {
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

fn is_valid_session_id(value: &str) -> bool {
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

/// 朗读文本(划词问答「发音」):按设置选音色来源,豆包失败降级系统音色。
#[tauri::command]
pub async fn qa_speak_text(coord: CoordinatorState<'_>, text: String) -> Result<(), String> {
    let prefs = coord.prefs().get();
    crate::speech::speak(&text, &prefs.tts_voice).await
}

#[tauri::command]
pub fn qa_stop_speaking() {
    crate::speech::stop();
}

// ─────────────────────────── Assistant Phase 1 ───────────────────────────

fn assistant_store() -> Result<AssistantStore, String> {
    AssistantStore::new().map_err(|e| e.to_string())
}

fn assistant_memory_store() -> Result<AssistantMemoryStore, String> {
    AssistantMemoryStore::new().map_err(|e| e.to_string())
}

fn assistant_skill_store() -> Result<AssistantSkillStore, String> {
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

fn format_assistant_session_markdown(session: &AssistantSession) -> String {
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

fn reject_modifier_only_action_shortcut(binding: &ShortcutBinding) -> Result<(), String> {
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

fn reject_bare_shift_dictation_shortcut(binding: &ShortcutBinding) -> Result<(), String> {
    if binding.modifiers.is_empty() && binding.primary.eq_ignore_ascii_case("shift") {
        return Err("Shift 单键目前只能用于翻译快捷键".into());
    }
    Ok(())
}

fn sync_dictation_hotkey_legacy_fields(prefs: &mut UserPreferences) {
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

fn reject_dictation_qa_hotkey_overlap(
    dictation: &ShortcutBinding,
    qa: &ShortcutBinding,
) -> Result<(), String> {
    if shortcut_bindings_overlap(dictation, qa) {
        return Err("QA 快捷键不能和听写快捷键相同".into());
    }
    Ok(())
}

fn reject_hotkey_overlap(
    left: &ShortcutBinding,
    right: &ShortcutBinding,
    message: impl Into<String>,
) -> Result<(), String> {
    if shortcut_bindings_overlap(left, right) {
        return Err(message.into());
    }
    Ok(())
}

fn normalize_output_length_hotkey_level(level: u8) -> Result<u8, String> {
    if (1..=7).contains(&level) {
        Ok(level)
    } else {
        Err("输出长短档位必须在 1-7 之间".into())
    }
}

fn output_length_hotkey_index(level: u8) -> usize {
    level.clamp(1, 7) as usize - 1
}

fn default_output_length_level_hotkeys_for_command() -> Vec<ShortcutBinding> {
    (1..=7)
        .map(|level| ShortcutBinding {
            primary: level.to_string(),
            modifiers: default_app_shortcut_modifiers_for_command(),
        })
        .collect()
}

fn default_app_shortcut_modifiers_for_command() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        vec!["cmd".into(), "shift".into()]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec!["ctrl".into(), "shift".into()]
    }
}

fn reject_output_length_level_hotkeys_overlap(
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

fn reject_output_length_level_hotkeys_collisions(
    level_hotkeys: &[ShortcutBinding],
    prefs: &UserPreferences,
) -> Result<(), String> {
    for (idx, binding) in level_hotkeys.iter().take(7).enumerate() {
        let level = (idx + 1) as u8;
        reject_output_length_level_hotkey_collisions(level, binding, prefs)?;
    }
    Ok(())
}

fn reject_output_length_level_hotkey_collisions(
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

fn reject_hotkey_collisions(prefs: &UserPreferences) -> Result<(), String> {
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

fn reject_qa_hotkey_collisions(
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

fn reject_assistant_hotkey_collisions(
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

fn reject_scene_recognition_hotkey_collisions(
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

fn reject_paste_last_result_hotkey_collisions(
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

fn reject_accept_scene_suggestion_hotkey_collisions(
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

fn reject_raw_mode_hotkey_collisions(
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

fn reject_dictation_translation_hotkey_overlap(
    dictation: &ShortcutBinding,
    translation: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(dictation, translation, "翻译快捷键不能和听写快捷键相同")
}

fn reject_dictation_switch_style_hotkey_overlap(
    dictation: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        switch_style,
        "切换风格快捷键不能和听写快捷键相同",
    )
}

fn reject_dictation_open_app_hotkey_overlap(
    dictation: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(dictation, open_app, "打开应用快捷键不能和听写快捷键相同")
}

fn reject_dictation_scene_recognition_hotkey_overlap(
    dictation: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        scene_recognition,
        "场景识别快捷键不能和听写快捷键相同",
    )
}

fn reject_dictation_output_length_shorter_hotkey_overlap(
    dictation: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        output_shorter,
        "输出更短快捷键不能和听写快捷键相同",
    )
}

fn reject_dictation_output_length_longer_hotkey_overlap(
    dictation: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        output_longer,
        "输出更长快捷键不能和听写快捷键相同",
    )
}

fn reject_dictation_paste_last_result_hotkey_overlap(
    dictation: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        dictation,
        paste_last,
        "粘贴上次结果快捷键不能和听写快捷键相同",
    )
}

fn reject_qa_translation_hotkey_overlap(
    qa: &ShortcutBinding,
    translation: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, translation, "翻译快捷键不能和 QA 快捷键相同")
}

fn reject_qa_switch_style_hotkey_overlap(
    qa: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, switch_style, "切换风格快捷键不能和 QA 快捷键相同")
}

fn reject_qa_open_app_hotkey_overlap(
    qa: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, open_app, "打开应用快捷键不能和 QA 快捷键相同")
}

fn reject_qa_scene_recognition_hotkey_overlap(
    qa: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, scene_recognition, "场景识别快捷键不能和 QA 快捷键相同")
}

fn reject_qa_output_length_shorter_hotkey_overlap(
    qa: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, output_shorter, "输出更短快捷键不能和 QA 快捷键相同")
}

fn reject_qa_output_length_longer_hotkey_overlap(
    qa: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, output_longer, "输出更长快捷键不能和 QA 快捷键相同")
}

fn reject_qa_paste_last_result_hotkey_overlap(
    qa: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(qa, paste_last, "粘贴上次结果快捷键不能和 QA 快捷键相同")
}

fn reject_translation_switch_style_hotkey_overlap(
    translation: &ShortcutBinding,
    switch_style: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        switch_style,
        "切换风格快捷键不能和翻译快捷键相同",
    )
}

fn reject_translation_open_app_hotkey_overlap(
    translation: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(translation, open_app, "打开应用快捷键不能和翻译快捷键相同")
}

fn reject_translation_scene_recognition_hotkey_overlap(
    translation: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        scene_recognition,
        "场景识别快捷键不能和翻译快捷键相同",
    )
}

fn reject_translation_output_length_shorter_hotkey_overlap(
    translation: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        output_shorter,
        "输出更短快捷键不能和翻译快捷键相同",
    )
}

fn reject_translation_output_length_longer_hotkey_overlap(
    translation: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        output_longer,
        "输出更长快捷键不能和翻译快捷键相同",
    )
}

fn reject_translation_paste_last_result_hotkey_overlap(
    translation: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        translation,
        paste_last,
        "粘贴上次结果快捷键不能和翻译快捷键相同",
    )
}

fn reject_switch_style_open_app_hotkey_overlap(
    switch_style: &ShortcutBinding,
    open_app: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        open_app,
        "打开应用快捷键不能和切换风格快捷键相同",
    )
}

fn reject_switch_style_scene_recognition_hotkey_overlap(
    switch_style: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        scene_recognition,
        "场景识别快捷键不能和切换风格快捷键相同",
    )
}

fn reject_switch_style_output_length_shorter_hotkey_overlap(
    switch_style: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        output_shorter,
        "输出更短快捷键不能和切换风格快捷键相同",
    )
}

fn reject_switch_style_output_length_longer_hotkey_overlap(
    switch_style: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        output_longer,
        "输出更长快捷键不能和切换风格快捷键相同",
    )
}

fn reject_switch_style_paste_last_result_hotkey_overlap(
    switch_style: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        switch_style,
        paste_last,
        "粘贴上次结果快捷键不能和切换风格快捷键相同",
    )
}

fn reject_open_app_scene_recognition_hotkey_overlap(
    open_app: &ShortcutBinding,
    scene_recognition: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        scene_recognition,
        "场景识别快捷键不能和打开应用快捷键相同",
    )
}

fn reject_open_app_output_length_shorter_hotkey_overlap(
    open_app: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        output_shorter,
        "输出更短快捷键不能和打开应用快捷键相同",
    )
}

fn reject_open_app_output_length_longer_hotkey_overlap(
    open_app: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        output_longer,
        "输出更长快捷键不能和打开应用快捷键相同",
    )
}

fn reject_open_app_paste_last_result_hotkey_overlap(
    open_app: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        open_app,
        paste_last,
        "粘贴上次结果快捷键不能和打开应用快捷键相同",
    )
}

fn reject_scene_recognition_output_length_shorter_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    output_shorter: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        output_shorter,
        "输出更短快捷键不能和场景识别快捷键相同",
    )
}

fn reject_scene_recognition_output_length_longer_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        output_longer,
        "输出更长快捷键不能和场景识别快捷键相同",
    )
}

fn reject_scene_recognition_paste_last_result_hotkey_overlap(
    scene_recognition: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        scene_recognition,
        paste_last,
        "粘贴上次结果快捷键不能和场景识别快捷键相同",
    )
}

fn reject_output_length_shorter_longer_hotkey_overlap(
    output_shorter: &ShortcutBinding,
    output_longer: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_shorter,
        output_longer,
        "输出更短快捷键不能和输出更长快捷键相同",
    )
}

fn reject_output_length_shorter_paste_last_result_hotkey_overlap(
    output_shorter: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_shorter,
        paste_last,
        "粘贴上次结果快捷键不能和输出更短快捷键相同",
    )
}

fn reject_output_length_longer_paste_last_result_hotkey_overlap(
    output_longer: &ShortcutBinding,
    paste_last: &ShortcutBinding,
) -> Result<(), String> {
    reject_hotkey_overlap(
        output_longer,
        paste_last,
        "粘贴上次结果快捷键不能和输出更长快捷键相同",
    )
}

fn shortcut_bindings_overlap(left: &ShortcutBinding, right: &ShortcutBinding) -> bool {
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

fn shortcut_binding_fingerprint(binding: &ShortcutBinding) -> String {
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

fn shortcut_modifier_fingerprint(raw: &str) -> String {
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

// ─────────────────────────── local ASR (Qwen3-ASR) ───────────────────────────

use crate::asr::local::{
    download::{fetch_remote_info, RemoteInfo},
    DownloadManager, Mirror, ModelId, ModelStatus, PROVIDER_ID as LOCAL_PROVIDER_ID,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrSettings {
    pub provider_id: String,
    pub active_model: String,
    pub mirror: String,
    /// macOS 才编入引擎；Windows 端 UI 需要据此把"开始下载"按钮灰掉。
    pub engine_available: bool,
}

#[tauri::command]
pub fn local_asr_get_settings(coord: CoordinatorState<'_>) -> LocalAsrSettings {
    let prefs = coord.prefs().get();
    LocalAsrSettings {
        provider_id: LOCAL_PROVIDER_ID.into(),
        active_model: prefs.local_asr_active_model,
        mirror: prefs.local_asr_mirror,
        engine_available: cfg!(target_os = "macos"),
    }
}

#[tauri::command]
pub fn local_asr_set_active_model(
    coord: CoordinatorState<'_>,
    model_id: String,
) -> Result<(), String> {
    if ModelId::from_str(&model_id).is_none() {
        return Err(format!("unknown model id: {model_id}"));
    }
    let mut prefs = coord.prefs().get();
    prefs.local_asr_active_model = model_id;
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn local_asr_set_mirror(coord: CoordinatorState<'_>, mirror: String) -> Result<(), String> {
    let _normalized = Mirror::from_str(&mirror);
    let mut prefs = coord.prefs().get();
    prefs.local_asr_mirror = mirror;
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn local_asr_list_models() -> Vec<ModelStatus> {
    crate::asr::local::models::list_status()
}

/// 实时去 HuggingFace API 拉某个模型的真实文件清单 + 总尺寸；
/// 前端在显示模型卡时调一次，避免硬编码尺寸过期。
#[tauri::command]
pub async fn local_asr_fetch_remote_info(
    model_id: String,
    mirror: Option<String>,
) -> Result<RemoteInfo, String> {
    let id = ModelId::from_str(&model_id).ok_or_else(|| format!("unknown model id: {model_id}"))?;
    let m = mirror.as_deref().map(Mirror::from_str).unwrap_or_default();
    fetch_remote_info(id, m).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn local_asr_download_model(
    app: AppHandle,
    manager: State<'_, Arc<DownloadManager>>,
    model_id: String,
    mirror: Option<String>,
) -> Result<(), String> {
    let id = ModelId::from_str(&model_id).ok_or_else(|| format!("unknown model id: {model_id}"))?;
    let m = mirror.as_deref().map(Mirror::from_str).unwrap_or_default();
    manager.start(app, id, m);
    Ok(())
}

#[tauri::command]
pub fn local_asr_cancel_download(
    manager: State<'_, Arc<DownloadManager>>,
    model_id: String,
) -> Result<(), String> {
    let id = ModelId::from_str(&model_id).ok_or_else(|| format!("unknown model id: {model_id}"))?;
    manager.cancel(id);
    Ok(())
}

#[tauri::command]
pub fn local_asr_delete_model(coord: CoordinatorState<'_>, model_id: String) -> Result<(), String> {
    let id = ModelId::from_str(&model_id).ok_or_else(|| format!("unknown model id: {model_id}"))?;
    // 如果内存里加载的就是要删的这个模型，先释放：否则 mmap 残留指向已 unlink 的文件，
    // 且 RAM 直到下次切模型 / 用户手动按"释放"才回收。
    if coord.local_asr_loaded_model().as_deref() == Some(id.as_str()) {
        coord.release_local_asr_engine();
    }
    crate::asr::local::models::delete_model(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn local_asr_test_model(
    model_id: String,
) -> Result<crate::asr::local::test_run::TestResult, String> {
    let id = ModelId::from_str(&model_id).ok_or_else(|| format!("unknown model id: {model_id}"))?;
    crate::asr::local::test_run::run_test(id)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrEngineStatus {
    pub loaded: bool,
    pub model_id: Option<String>,
    pub keep_loaded_secs: u32,
}

#[tauri::command]
pub fn local_asr_engine_status(coord: CoordinatorState<'_>) -> LocalAsrEngineStatus {
    let prefs = coord.prefs().get();
    LocalAsrEngineStatus {
        loaded: coord.local_asr_loaded_model().is_some(),
        model_id: coord.local_asr_loaded_model(),
        keep_loaded_secs: prefs.local_asr_keep_loaded_secs,
    }
}

#[tauri::command]
pub fn local_asr_release_engine(coord: CoordinatorState<'_>) {
    coord.release_local_asr_engine();
}

#[tauri::command]
pub fn local_asr_preload(coord: tauri::State<'_, std::sync::Arc<crate::coordinator::Coordinator>>) {
    coord.preload_local_asr_in_background();
}

#[tauri::command]
pub fn local_asr_set_keep_loaded_secs(
    coord: CoordinatorState<'_>,
    seconds: u32,
) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    prefs.local_asr_keep_loaded_secs = seconds;
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

// ───────────────────── Windows local ASR (Foundry Local Whisper) ─────────────────────

fn active_foundry_model_from_prefs(prefs: &UserPreferences) -> String {
    if model_alias_is_known(&prefs.foundry_local_asr_model) {
        prefs.foundry_local_asr_model.clone()
    } else {
        DEFAULT_MODEL_ALIAS.to_string()
    }
}

fn validate_foundry_model_alias(model_alias: &str) -> Result<(), String> {
    if model_alias_is_known(model_alias) {
        Ok(())
    } else {
        Err(format!(
            "unknown Foundry Whisper model alias: {model_alias}"
        ))
    }
}

fn normalize_foundry_language_hint(language_hint: &str) -> Result<String, String> {
    let normalized = language_hint.trim().to_string();
    if normalized.is_empty()
        || (normalized.len() == 2 && normalized.bytes().all(|b| b.is_ascii_lowercase()))
    {
        Ok(normalized)
    } else {
        Err("language hint must be empty or ISO 639-1 lowercase code".to_string())
    }
}

fn normalize_foundry_runtime_source(source: &str) -> String {
    crate::asr::local::foundry_native::normalize_runtime_source_str(source)
}

#[tauri::command]
pub async fn foundry_local_asr_status(
    coord: CoordinatorState<'_>,
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
) -> Result<FoundryRuntimeStatus, String> {
    let prefs = coord.prefs().get();
    let active_model = active_foundry_model_from_prefs(&prefs);
    Ok(runtime
        .status_snapshot(&active_model, &prefs.foundry_local_runtime_source)
        .await)
}

#[tauri::command]
pub async fn foundry_local_asr_catalog(
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
) -> Result<Vec<FoundryCatalogModel>, String> {
    runtime
        .catalog_snapshot()
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn foundry_local_asr_set_model(
    coord: CoordinatorState<'_>,
    model_alias: String,
) -> Result<(), String> {
    validate_foundry_model_alias(&model_alias)?;
    let mut prefs = coord.prefs().get();
    prefs.foundry_local_asr_model = model_alias;
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn foundry_local_asr_set_language_hint(
    coord: CoordinatorState<'_>,
    language_hint: String,
) -> Result<(), String> {
    let normalized = normalize_foundry_language_hint(&language_hint)?;
    let mut prefs = coord.prefs().get();
    prefs.foundry_local_asr_language_hint = normalized;
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn foundry_local_asr_set_runtime_source(
    coord: CoordinatorState<'_>,
    source: String,
) -> Result<(), String> {
    let mut prefs = coord.prefs().get();
    prefs.foundry_local_runtime_source = normalize_foundry_runtime_source(&source);
    coord.prefs().set(prefs).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn foundry_local_asr_prepare(
    app: AppHandle,
    coord: CoordinatorState<'_>,
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
    model_alias: String,
) -> Result<String, String> {
    validate_foundry_model_alias(&model_alias)?;
    let prefs = coord.prefs().get();
    let runtime_source = prefs.foundry_local_runtime_source.clone();
    let progress_app = app.clone();
    let result = runtime
        .ensure_loaded_with_progress(&model_alias, &runtime_source, move |payload| {
            emit_foundry_prepare_progress(&progress_app, payload);
        })
        .await;
    match result {
        Ok(model_id) => Ok(model_id),
        Err(error) => {
            let message = format!("{error:#}");
            emit_foundry_prepare_progress(
                &app,
                FoundryPrepareProgressPayload::failed(
                    model_alias,
                    "Foundry Local Whisper prepare failed",
                    message.clone(),
                ),
            );
            Err(message)
        }
    }
}

#[tauri::command]
pub fn foundry_local_asr_cancel_prepare(
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
) -> Result<(), String> {
    runtime.request_cancel_prepare();
    Ok(())
}

#[tauri::command]
pub async fn foundry_local_asr_release(
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
) -> Result<(), String> {
    runtime.release_now().await.map_err(|e| format!("{e:#}"))
}

fn emit_foundry_prepare_progress(app: &AppHandle, payload: FoundryPrepareProgressPayload) {
    if let Err(error) = app.emit("foundry-local-asr-prepare-progress", payload) {
        log::warn!("[foundry-asr] emit prepare progress failed: {error}");
    }
}

/// 把当前会话的 openless.log 复制到用户选择的位置（前端用 plugin-dialog 拿 target_path）。
/// 路径来自 lib::log_dir_path() —— mac: ~/Library/Logs/OpenLess/openless.log，
/// windows: %LOCALAPPDATA%\OpenLess\Logs\openless.log。
#[tauri::command]
pub fn export_error_log(target_path: String) -> Result<(), String> {
    let src = crate::log_dir_path().join("openless.log");
    if !src.exists() {
        return Err(format!("日志文件不存在：{}", src.display()));
    }
    std::fs::copy(&src, std::path::Path::new(&target_path))
        .map(|_| ())
        .map_err(|e| format!("复制日志失败：{}", e))
}

// ─────────────────────────── unused but exported (silences dead_code) ───────────────────────────

#[allow(dead_code)]
fn _ensure_snapshot_used(_: CredentialsSnapshot) {}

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
