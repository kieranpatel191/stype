//! OpenLess Tauri backend.
//!
//! 前端重嵌标记(build-marker): 纯前端(TS/CSS)改动时 bump 这个数字,强制 cargo 重编译
//! lib.rs → 让 generate_context! 重读 dist 嵌入最新前端(否则增量编译跳过,装机看旧前端)。
//! build-marker: 35
//!
//! Modules mirror the original Swift libraries (one purpose per file):
//! - hotkey: global hotkey monitor
//! - recorder: microphone capture (16 kHz mono Int16 PCM)
//! - asr: streaming ASR providers (Volcengine SAUC bigmodel)
//! - polish: OpenAI-compatible chat completions client
//! - insertion: cursor-position text insertion (AX / paste)
//! - persistence: history + preferences + credentials vault
//! - coordinator: dictation state machine glue
//! - commands: Tauri IPC surface

mod app_catalog;
mod asr;
mod assistant;
mod assistant_hotkey;
mod audio_mute;
mod cli;
mod combo_hotkey;
mod commands;
mod coordinator;
mod coordinator_state;
mod correction;
mod global_hotkey_runtime;
mod hotkey;
mod hotkey_conflict_doctor;
mod insertion;
mod live_clipboard;
mod llm_gemini;
#[cfg(target_os = "macos")]
mod mac_side_combo_hotkey;
mod mcp_server;
mod network_doctor;
mod permissions;
mod persistence;
mod personal_terms;
mod polish;
mod post_insert_learner;
mod qa_hotkey;
mod recorder;
mod scene_recognition;
mod screenshot;
mod selection;
mod self_updater;
mod shortcut_binding;
mod speech;
mod style_diff_learner;
mod types;
mod unicode_keystroke;
mod web_grounding;
#[cfg(any(target_os = "windows", test))]
mod windows_ime_ipc;
mod windows_ime_profile;
#[cfg(any(target_os = "windows", test))]
mod windows_ime_protocol;
#[cfg(any(target_os = "windows", test))]
mod windows_ime_session;

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(target_os = "macos")]
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::menu::{
    CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder, Submenu, SubmenuBuilder,
};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, RunEvent, Runtime};

use crate::types::{
    PolishMode, SceneRecognitionMode, StylePack, BUILTIN_STYLE_PACK_FORMAL_ID,
    BUILTIN_STYLE_PACK_LIGHT_ID, BUILTIN_STYLE_PACK_RAW_ID, BUILTIN_STYLE_PACK_STRUCTURED_ID,
};

const LOG_ROTATE_LIMIT_BYTES: u64 = 10 * 1024 * 1024;

/// 第一次 show 时把 QA 浮窗摆到屏幕底部居中；之后的 show 不再 reposition，
/// 让用户拖动后的位置在 hide → show 之间得以保持。详见 issue #118 v2。
static QA_WINDOW_POSITIONED: AtomicBool = AtomicBool::new(false);
static ASSISTANT_WINDOW_POSITIONED: AtomicBool = AtomicBool::new(false);
static TRAY_MICROPHONE_WATCHER_STOPPING: AtomicBool = AtomicBool::new(false);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--version" || arg == "-V")
    {
        println!("Stype {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    if std::env::args().skip(1).any(|arg| arg == "--mcp-server") {
        let dir = persistence::data_dir().unwrap_or_else(|_| std::env::temp_dir());
        let _ = mcp_server::run_stdio_server(&dir);
        return;
    }

    if std::env::args().skip(1).any(|arg| arg == "--eval-accuracy") {
        let code = coordinator::run_cli_accuracy_benchmark();
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }

    tauri::Builder::default()
        // 单实例锁：第二个进程启动时立即退出，激活信号转给已运行实例的主窗口。
        // 注意：必须在 `.setup()` 内（即 single-instance 锁获取成功后）再构造 Coordinator，
        // 彻底杜绝两份进程在启动窗口期同时注册 CGEventTap 导致一次说话重复插入两遍！
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(intent) = cli::parse_cli_intent(&argv) {
                log::info!(
                    "[single-instance] another instance launched with intent={intent:?}, dispatching"
                );
                dispatch_cli_intent(app, intent);
                return;
            }
            if argv.iter().skip(1).any(|arg| arg == "--autostart") {
                log::info!(
                    "[single-instance] duplicate --autostart launch ignored quietly"
                );
                return;
            }
            log::info!(
                "[single-instance] another instance launched, focusing existing main window"
            );
            show_main_window(app);
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        // 跨平台开机自启：mac 写 LaunchAgent plist，linux 写 ~/.config/autostart/*.desktop，
        // windows 写 HKCU\Software\Microsoft\Windows\CurrentVersion\Run。前端 toggle 直接
        // 调插件 isEnabled / enable / disable，不维持本地 prefs，让 OS 当唯一真相。issue #194。
        // 传入 `--autostart` 让登录自启永远静默驻留菜单栏，不弹窗打扰。
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .manage(commands::MicrophoneMonitorState::new(None))
        .manage(commands::TrayMicrophoneMenuState::new(Vec::new()))
        .manage(assistant::AssistantRuntime::new())
        .manage(TrayExpertStylePackMenuState::new(Vec::new()))
        .setup(move |app| {
            init_file_logger();
            log::info!("=== Stype 启动 ===");
            let foundry_local_runtime = Arc::new(asr::local::FoundryLocalRuntime::new());
            #[cfg(target_os = "windows")]
            let coordinator = Arc::new(coordinator::Coordinator::new_with_foundry_runtime(
                Arc::clone(&foundry_local_runtime),
            ));
            #[cfg(not(target_os = "windows"))]
            let coordinator = Arc::new(coordinator::Coordinator::new());
            let local_asr_download_manager = Arc::new(asr::local::DownloadManager::new());
            let updater_runtime_state = Arc::new(self_updater::UpdaterRuntimeState::new());
            app.manage(coordinator.clone());
            app.manage(local_asr_download_manager);
            app.manage(updater_runtime_state);
            app.manage(foundry_local_runtime);
            let _ = std::thread::Builder::new()
                .name("stype-vault-warmup".into())
                .spawn(|| {
                    persistence::CredentialsVault::warm_cache();
                });

            // Capsule 启动时定位到屏幕底部居中并隐藏；coordinator 按需显示。
            // 与 Swift `CapsuleWindowController.repositionToBottomCenter` 同语义。
            if let Some(capsule) = app.get_webview_window("capsule") {
                if let Err(e) = position_capsule_bottom_center(
                    &capsule,
                    false,
                    types::CapsuleMonitorPolicy::ActiveCursor,
                ) {
                    log::warn!("[capsule] position failed: {e}");
                }
                let _ = capsule.hide();
            }

            // QA 浮窗（issue #118）：紧贴胶囊上方 8pt、屏幕底部居中、380×440。
            // 启动时 hide()，等 coordinator 在 open_qa_panel 时再 show + 首次定位。
            // tauri.conf.json 里需要声明 label="qa" 的窗口（前端 agent 负责）；
            // 这里 get_webview_window 返回 None 时直接跳过，不影响主流程。
            if let Some(qa) = app.get_webview_window("qa") {
                if let Err(e) = position_qa_window(&qa) {
                    log::warn!("[qa] position failed: {e}");
                }
                #[cfg(target_os = "macos")]
                make_qa_window_draggable_macos(&qa);
                let _ = qa.hide();
            } else {
                log::info!("[qa] qa 窗口未在 tauri.conf.json 中声明，前端 agent 会补上");
            }

            if let Some(assistant) = app.get_webview_window("assistant") {
                if let Err(e) = position_assistant_window(&assistant) {
                    log::warn!("[assistant] position failed: {e}");
                }
                #[cfg(target_os = "macos")]
                make_assistant_window_draggable_macos(&assistant);
                let _ = assistant.hide();
            } else {
                log::info!("[assistant] assistant 窗口未在 tauri.conf.json 中声明");
            }

            // 主窗口实体绘制：macOS 关闭 NSVisualEffectView，避免部分机器前端已 render
            // 但 WebView 仍白屏的 composition 问题。Windows 仍保留 Mica。
            //
            // decorations 留给运行时分平台决定：macOS 默认 true 用系统红黄绿；
            // Windows 这里关掉 native chrome 让 React 端 WinTitleBar 接管。
            if let Some(main) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                {
                    if let Err(e) = main.set_decorations(true) {
                        log::warn!("[main] enable native decorations failed: {e}");
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    use window_vibrancy::apply_mica;
                    // Windows 走 Tauri decorations:true 原生 Win11 标题栏 / 关闭按钮 /
                    // 拖动 / 圆角 / resize border。保留 apply_mica 给原生 chrome 提供
                    // 磨砂材质，配合 WindowChrome 半透明 background 让 sidebar 透出玻璃感。
                    if let Err(e) = apply_mica(&main, None) {
                        log::warn!("[main] mica failed: {e}");
                    }
                    // Win11 22H2+: 把原生标题栏底色调成白色，与应用 sidebar 视觉统一。
                    // 老版 Windows 静默失败，不阻塞。
                    apply_windows_caption_color(&main);
                }
                // 静默启动开关：prefs.start_minimized = true → 不弹主窗口，
                // 用户从菜单栏 / 托盘点击访问。开机自启时尤其有用，避免每次
                // 登录都被主窗口打扰。OPENLESS_SHOW_MAIN_ON_START=1 仍保留
                // 老的强制 show 路径（手动 dispatch 测试 / dev 用），优先级高
                // 于 prefs。
                let is_autostart_launch =
                    std::env::args().skip(1).any(|arg| arg == "--autostart");
                let force_show =
                    std::env::var("OPENLESS_SHOW_MAIN_ON_START").ok().as_deref() == Some("1");
                let suppress_show = !force_show
                    && (is_autostart_launch || coordinator.prefs().get().start_minimized);
                if suppress_show {
                    log::info!(
                        "[main] silent menu-bar launch (autostart={is_autostart_launch}, start_minimized={}) → 跳过初始 show",
                        coordinator.prefs().get().start_minimized
                    );
                } else if let Err(e) = main.show() {
                    log::warn!("[main] initial show failed: {e}");
                }
            }

            // 启动时只检查 Accessibility 状态，不主动弹系统授权框。
            // 主动弹框只保留给前端「打开系统设置」按钮，避免本地重签名后反复打扰用户。
            #[cfg(target_os = "macos")]
            {
                let status = permissions::check_accessibility();
                log::info!("[startup] Accessibility status = {:?}", status);
            }

            let coord_for_warmup = Arc::clone(&coordinator);
            tauri::async_runtime::spawn(async move {
                let started_at = std::time::Instant::now();
                let result =
                    tauri::async_runtime::spawn_blocking(persistence::CredentialsVault::snapshot)
                        .await;
                match result {
                    Ok(_) => {
                        log::info!(
                            "[startup] credentials cache warmed in {}ms",
                            started_at.elapsed().as_millis()
                        );
                        coord_for_warmup.prewarm_asr_standby();
                    }
                    Err(err) => log::warn!("[startup] credentials cache warm failed: {err}"),
                }
            });

            // 菜单栏图标 — 与 Swift `MenuBarController` 同语义：
            // 左键点 → 显示/聚焦主窗口；菜单含「显示主窗口」「退出」。
            let tray_menu = build_tray_menu(app, &coordinator)?;
            let menu = tray_menu.menu;

            // 与 Swift `StatusBarIcon.swift` 行为一致：用全彩 AppIcon，**不**走 template 模式
            // （走 template 会被 macOS 染成单色 → 看起来像个黑方块）。
            if let Some(icon) = app.default_window_icon() {
                {
                    let state = app.state::<commands::TrayMicrophoneMenuState>();
                    *state.lock() = tray_menu.microphone_items;
                    let state = app.state::<TrayExpertStylePackMenuState>();
                    *state.lock() = tray_menu.expert_style_pack_items;
                }
                let _tray = TrayIconBuilder::with_id("main-tray")
                    .icon(icon.clone())
                    .icon_as_template(false)
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(move |app, event| match event.id.as_ref() {
                        "toggle" => show_main_window(app),
                        "quit" => app.exit(0),
                        id => {
                            if handle_style_tray_menu_event(app, id) {
                                return;
                            }
                            if handle_expert_style_pack_tray_menu_event(app, id) {
                                return;
                            }
                            if handle_scene_recognition_tray_menu_event(app, id) {
                                return;
                            }
                            handle_microphone_tray_menu_event(app, id);
                        }
                    })
                    .on_tray_icon_event({
                        // 单击/双击分流:单击延迟 260ms 执行(开面板),期间收到双击
                        // 就作废单击,直接进设置。计数器每次点击自增,延迟任务只在
                        // 自己仍是最新一次点击时才执行。
                        let click_gen: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
                        move |tray, event| {
                            log::info!("[tray] icon event: {event:?}");
                            match event {
                            TrayIconEvent::Enter { .. } => {
                                if let Err(err) = refresh_tray_microphone_menu(tray.app_handle()) {
                                    log::warn!("[tray] refresh microphone menu on hover failed: {err}");
                                }
                            }
                            TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                rect,
                                ..
                            } => {
                                let gen = click_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                let click_gen = click_gen.clone();
                                let app = tray.app_handle().clone();
                                tauri::async_runtime::spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(260)).await;
                                    if click_gen.load(Ordering::SeqCst) != gen {
                                        return; // 已被双击(或更新的单击)取代
                                    }
                                    let _ = app.clone().run_on_main_thread(move || {
                                        let opens_panel = app
                                            .try_state::<Arc<coordinator::Coordinator>>()
                                            .map(|coord| coord.prefs().get().tray_left_click_opens_panel)
                                            .unwrap_or(true);
                                        if opens_panel {
                                            toggle_tray_panel(&app, &rect);
                                        } else {
                                            show_main_window(&app);
                                        }
                                    });
                                });
                            }
                            TrayIconEvent::DoubleClick {
                                button: MouseButton::Left,
                                ..
                            } => {
                                click_gen.fetch_add(1, Ordering::SeqCst); // 作废挂起的单击
                                let app = tray.app_handle();
                                if let Some(panel) = app.get_webview_window("panel") {
                                    let _ = panel.hide();
                                }
                                show_main_window(app);
                                let _ = app.emit_to("main", "main:open-settings", ());
                            }
                            _ => {}
                        }
                        }
                    })
                    .build(app)?;
                start_tray_microphone_watcher(app.handle().clone());
            } else {
                log::warn!("[startup] default window icon missing; tray icon disabled");
            }

            // Spin up hotkey listener; coordinator owns the lifecycle.
            let app_handle = app.handle().clone();
            coordinator.bind_app(app_handle);
            coordinator.start_hotkey_listener();
            // QA / custom combo hotkeys use `global-hotkey` (Carbon on macOS).
            // Start those after RunEvent::Ready, when the AppKit event loop is live.
            if std::env::var("OPENLESS_SHOW_MAIN_ON_START").ok().as_deref() == Some("1") {
                show_main_window(app.handle());
            }

            // Wayland 下没有可用的全局键盘监听（issue #420）。Coordinator 已通过 stub adapter
            // 把 hotkey 状态标记为 Installed，整个应用照常起来。前端走 pull 模型：RecordingSection
            // mount 时调 `is_wayland_cli_mode` 取状态再渲染 CLI 引导 callout。原本用一次性 event 通知
            // 行不通——Settings 模态是按需 mount，事件不缓冲不 replay，listener 几乎必然错过。
            if hotkey::is_wayland_session() {
                log::info!("[startup] Wayland session — frontend will pull via is_wayland_cli_mode");
            }

            // 首次启动也可能带 CLI flag（用户双击 .desktop 之前先用 CLI 起一遍）。
            // 等 coordinator 准备好后再 dispatch；GUI 仍然照常起来。
            let first_run_args: Vec<String> = std::env::args().collect();
            if let Some(intent) = cli::parse_cli_intent(&first_run_args) {
                log::info!("[startup] first-run CLI intent={intent:?}, dispatching");
                dispatch_cli_intent(app.handle(), intent);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::frontend_startup_probe,
            commands::get_settings,
            commands::get_usage_summary,
            commands::reset_usage,
            commands::get_default_style_system_prompts,
            commands::set_settings,
            commands::set_scene_recognition_mode,
            commands::set_tray_left_click_opens_panel,
            commands::upsert_scene_recognition_rule,
            commands::get_update_channel,
            commands::set_update_channel,
            commands::get_auto_check_updates,
            commands::set_auto_check_updates,
            commands::fetch_latest_beta_release,
            commands::get_hotkey_status,
            commands::get_hotkey_capability,
            commands::is_wayland_cli_mode,
            commands::set_shortcut_recording_active,
            commands::get_windows_ime_status,
            commands::list_microphone_devices,
            commands::start_microphone_level_monitor,
            commands::stop_microphone_level_monitor,
            commands::get_credentials,
            commands::get_stype_doctor_status,
            commands::get_speed_doctor_snapshot,
            commands::run_speed_doctor_probe,
            commands::set_credential,
            commands::list_history,
            commands::search_history_entries,
            commands::get_session_trace,
            commands::get_v2_storage_health,
            commands::sync_v2_storage_now,
            commands::get_audio_vault_summary,
            commands::clear_audio_vault,
            commands::inspect_workspace_symbol_radar,
            commands::test_phonetic_lexicon,
            commands::probe_mcp_server_status,
            commands::list_running_host_apps,
            commands::has_audio_recording,
            commands::retranscribe_history_entry,
            commands::scan_local_lexicon_sources,
            commands::import_discovered_lexicon_source,
            commands::capsule_apply_surgical_edit,
            commands::capsule_discard_surgical_edit,
            commands::capsule_refine_surgical_edit,
            commands::capsule_offline_rescue_retry,
            commands::capsule_revert_xray_to_raw,
            commands::capsule_accept_learned_edit,
            commands::delete_history_entry,
            commands::delete_history_entries,
            commands::export_history_entries,
            commands::clear_history,
            commands::update_history_final_text,
            commands::analyze_style_edit_diff,
            commands::list_pending_style_learning,
            commands::dismiss_pending_style_learning,
            commands::clear_pending_style_learning,
            commands::list_app_catalog,
            commands::insert_text,
            commands::insert_snippet,
            commands::confirm_pending_snippet,
            commands::dismiss_pending_snippet,
            commands::insert_history_entry,
            commands::paste_last_result,
            commands::read_audio_recording,
            commands::list_snippets,
            commands::create_snippet,
            commands::save_snippet,
            commands::delete_snippet,
            commands::set_snippet_enabled,
            commands::match_snippet_trigger,
            commands::get_style_memory,
            commands::organize_style_memory_instruction,
            commands::save_style_memory,
            commands::clear_style_memory,
            commands::list_vocab,
            commands::add_vocab,
            commands::remove_vocab,
            commands::set_vocab_enabled,
            commands::list_correction_rules,
            commands::add_correction_rule,
            commands::remove_correction_rule,
            commands::set_correction_rule_enabled,
            commands::import_vocab_from_file,
            commands::export_vocab_to_file,
            commands::compute_truth_lock_diff,
            commands::execute_inline_voice_command,
            commands::list_vocab_presets,
            commands::save_vocab_presets,
            commands::start_dictation,
            commands::stop_dictation,
            commands::cancel_dictation,
            commands::handle_window_hotkey_event,
            #[cfg(debug_assertions)]
            commands::inject_hotkey_click_for_dev,
            commands::repolish,
            commands::repolish_with_style_pack,
            commands::list_style_packs,
            commands::create_style_pack_from_template,
            commands::save_style_pack,
            commands::preview_style_pack_runtime,
            commands::set_active_style_pack,
            commands::set_style_pack_enabled,
            commands::reset_builtin_style_pack,
            commands::delete_style_pack,
            commands::restore_default_builtin_style_packs,
            commands::import_style_pack_from_zip,
            commands::export_style_pack_to_zip,
            commands::set_default_polish_mode,
            commands::set_style_enabled,
            commands::check_accessibility_permission,
            commands::request_accessibility_permission,
            commands::check_microphone_permission,
            commands::request_microphone_permission,
            commands::open_system_settings,
            commands::reveal_stype_app_in_finder,
            commands::trigger_microphone_prompt,
            commands::read_credential,
            commands::set_active_asr_provider,
            commands::set_active_llm_provider,
            commands::get_qa_hotkey_label,
            commands::set_qa_hotkey,
            commands::validate_shortcut_binding,
            commands::set_dictation_hotkey,
            commands::set_translation_hotkey,
            commands::set_switch_style_hotkey,
            commands::set_open_app_hotkey,
            commands::set_scene_recognition_hotkey,
            commands::set_output_length_level_hotkey,
            commands::set_paste_last_result_hotkey,
            commands::set_accept_scene_suggestion_hotkey,
            commands::set_raw_mode_hotkey,
            commands::screenshot_read_png,
            commands::screenshot_copy_annotated,
            commands::screenshot_annotate_ready,
            commands::set_screenshot_area_hotkey,
            commands::set_screenshot_full_hotkey,
            commands::set_screenshot_save_dir,
            commands::set_read_aloud_hotkey,
            commands::qa_window_dismiss,
            commands::qa_submit_text_question,
            commands::read_aloud_text,
            commands::read_aloud_stop,
            commands::read_aloud_status,
            commands::qa_speak_text,
            commands::qa_stop_speaking,
            commands::assistant_send,
            commands::assistant_confirm_reply,
            commands::assistant_list_sessions,
            commands::assistant_get_session,
            commands::assistant_delete_session,
            commands::assistant_delete_sessions,
            commands::assistant_rename_session,
            commands::assistant_set_session_pinned,
            commands::assistant_session_markdown,
            commands::assistant_export_session_markdown,
            commands::assistant_new_session,
            commands::assistant_read_memory_files,
            commands::assistant_write_persona,
            commands::assistant_write_memory_file,
            commands::assistant_apply_memory,
            commands::assistant_list_skills,
            commands::assistant_view_skill,
            commands::assistant_write_skill,
            commands::assistant_reveal_skills_dir,
            commands::set_assistant_hotkey,
            commands::set_assistant_hotkey_mode,
            commands::assistant_submit_text_question,
            commands::assistant_window_dismiss,
            commands::assistant_cancel_current,
            commands::assistant_new_panel_session,
            commands::assistant_panel_snapshot,
            commands::assistant_insert_current_answer,
            commands::set_assistant_model_id,
            commands::set_assistant_custom_base_url,
            commands::set_assistant_api_key,
            commands::assistant_get_model_source_status,
            commands::assistant_list_models,
            commands::set_assistant_expert_model_id,
            commands::set_assistant_expert_mode,
            commands::set_assistant_aux_model_id,
            commands::set_assistant_auto_speak,
            commands::set_assistant_reset_minutes,
            commands::set_assistant_cloud_tts,
            commands::qa_window_pin,
            commands::qa_replace_rewrite_preview,
            commands::validate_combo_hotkey,
            commands::set_combo_hotkey,
            commands::inspect_hotkey_conflicts,
            commands::resolve_hotkey_conflict,
            commands::toggle_dictation_command_mode,
            commands::set_ai_command_hotkey,
            commands::validate_provider_credentials,
            commands::list_provider_models,
            commands::local_asr_get_settings,
            commands::local_asr_set_active_model,
            commands::local_asr_set_mirror,
            commands::local_asr_list_models,
            commands::local_asr_fetch_remote_info,
            commands::local_asr_download_model,
            commands::local_asr_cancel_download,
            commands::local_asr_delete_model,
            commands::local_asr_test_model,
            commands::local_asr_engine_status,
            commands::local_asr_release_engine,
            commands::local_asr_preload,
            commands::local_asr_set_keep_loaded_secs,
            commands::foundry_local_asr_status,
            commands::foundry_local_asr_catalog,
            commands::foundry_local_asr_set_model,
            commands::foundry_local_asr_set_language_hint,
            commands::foundry_local_asr_set_runtime_source,
            commands::foundry_local_asr_prepare,
            commands::foundry_local_asr_cancel_prepare,
            commands::foundry_local_asr_release,
            commands::export_error_log,
            self_updater::updater_check,
            self_updater::updater_download_and_install,
            self_updater::updater_confirm_restart,
            self_updater::updater_consume_post_update_notes,
            self_updater::updater_ack_post_update_notes,
            restart_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::Ready => {
                let coordinator = app.state::<Arc<coordinator::Coordinator>>();
                // 同步启动 QA hotkey listener。和 dictation hotkey 平行，互不抢状态。
                coordinator.start_qa_hotkey_listener();
                // 启动自定义组合键监听器。当 trigger == Custom 时替代 modifier-only 监听器。
                coordinator.start_combo_hotkey_listener();
                coordinator.start_translation_hotkey_listener();
                coordinator.start_switch_style_hotkey_listener();
                coordinator.start_open_app_hotkey_listener();
                coordinator.start_scene_recognition_hotkey_listener();
                coordinator.start_output_length_level_hotkey_listeners();
                coordinator.start_paste_last_result_hotkey_listener();
                coordinator.start_accept_scene_suggestion_hotkey_listener();
                coordinator.start_raw_mode_hotkey_listener();
                coordinator.start_ai_command_hotkey_listener();
                coordinator.start_read_aloud_hotkey_listener();
                coordinator.start_assistant_hotkey_listener();
                coordinator.start_screenshot_hotkey_listeners();
                // 本地 182MB MeloTTS 保持严格按需懒加载（首次点击朗读时初始化），不再启动无条件预热占驻 ~350MB RSS。
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => show_main_window(app),
            // 拖放诊断(webview 级——Tauri v2 拖放事件可能走这条而非 WindowEvent)
            RunEvent::WebviewEvent { ref label, ref event, .. } => {
                if label == "main" {
                    if let tauri::WebviewEvent::DragDrop(dd) = event {
                        log::info!("[dragdrop] main webview event: {dd:?}");
                    }
                }
            }
            RunEvent::WindowEvent { label, event, .. } => {
                if label == "panel" {
                    if let tauri::WindowEvent::Focused(false) = event {
                        if let Some(panel) = app.get_webview_window("panel") {
                            let _ = panel.hide();
                        }
                    }
                }
                if label == "main" {
                    if let tauri::WindowEvent::CloseRequested { ref api, .. } = event {
                        api.prevent_close();
                        hide_main_window(app);
                    }
                    // 拖放诊断:确认系统级 drag 事件是否到达窗口(排查"拖图无反应"时看这行)
                    if let tauri::WindowEvent::DragDrop(ref dd) = event {
                        log::info!("[dragdrop] main window event: {dd:?}");
                    }
                }
            }
            RunEvent::Exit => {
                TRAY_MICROPHONE_WATCHER_STOPPING.store(true, Ordering::Relaxed);
                let coordinator = app.state::<Arc<coordinator::Coordinator>>();
                coordinator.stop_hotkey_listener();
                coordinator.stop_qa_hotkey_listener();
                coordinator.stop_combo_hotkey_listener();
                coordinator.stop_translation_hotkey_listener();
                coordinator.stop_switch_style_hotkey_listener();
                coordinator.stop_open_app_hotkey_listener();
                coordinator.stop_scene_recognition_hotkey_listener();
                coordinator.stop_output_length_level_hotkey_listeners();
                coordinator.stop_paste_last_result_hotkey_listener();
                coordinator.stop_accept_scene_suggestion_hotkey_listener();
                coordinator.stop_raw_mode_hotkey_listener();
                coordinator.stop_ai_command_hotkey_listener();
                coordinator.stop_read_aloud_hotkey_listener();
                coordinator.stop_assistant_hotkey_listener();
                coordinator.stop_screenshot_hotkey_listeners();
            }
            _ => {}
        });
}

struct MicrophoneTrayMenu {
    submenu: Submenu<tauri::Wry>,
    items: Vec<commands::TrayMicrophoneMenuItem>,
}

struct StyleTrayMenu {
    submenu: Submenu<tauri::Wry>,
}

struct ExpertStylePackTrayMenu {
    submenu: Submenu<tauri::Wry>,
    items: Vec<TrayExpertStylePackMenuItem>,
}

struct SceneRecognitionTrayMenu {
    submenu: Submenu<tauri::Wry>,
}

struct TrayMenu {
    menu: Menu<tauri::Wry>,
    microphone_items: Vec<commands::TrayMicrophoneMenuItem>,
    expert_style_pack_items: Vec<TrayExpertStylePackMenuItem>,
}

#[derive(Debug, Clone)]
struct TrayExpertStylePackMenuItem {
    id: String,
    style_pack_id: String,
}

type TrayExpertStylePackMenuState = Mutex<Vec<TrayExpertStylePackMenuItem>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayPolishModeMenuEntry {
    id: String,
    label: &'static str,
    mode: PolishMode,
    checked: bool,
}

fn tray_style_menu_enabled() -> bool {
    cfg!(target_os = "windows")
}

fn tray_polish_mode_menu_entries(selected: PolishMode) -> Vec<TrayPolishModeMenuEntry> {
    [
        (PolishMode::Raw, "style-raw"),
        (PolishMode::Light, "style-light"),
        (PolishMode::Structured, "style-structured"),
        (PolishMode::Formal, "style-formal"),
    ]
    .into_iter()
    .map(|(mode, id)| TrayPolishModeMenuEntry {
        id: id.to_string(),
        label: mode.display_name(),
        mode,
        checked: mode == selected,
    })
    .collect()
}

fn parse_tray_polish_mode_id(id: &str) -> Option<PolishMode> {
    match id {
        "style-raw" => Some(PolishMode::Raw),
        "style-light" => Some(PolishMode::Light),
        "style-structured" => Some(PolishMode::Structured),
        "style-formal" => Some(PolishMode::Formal),
        _ => None,
    }
}

fn tray_scene_recognition_menu_entries(
    selected: SceneRecognitionMode,
) -> Vec<(String, &'static str, SceneRecognitionMode, bool)> {
    [
        (SceneRecognitionMode::Off, "scene-recognition-off"),
        (SceneRecognitionMode::Suggest, "scene-recognition-suggest"),
        (SceneRecognitionMode::Auto, "scene-recognition-auto"),
    ]
    .into_iter()
    .map(|(mode, id)| (id.to_string(), mode.display_name(), mode, mode == selected))
    .collect()
}

fn parse_tray_scene_recognition_mode_id(id: &str) -> Option<SceneRecognitionMode> {
    match id {
        "scene-recognition-off" => Some(SceneRecognitionMode::Off),
        "scene-recognition-suggest" => Some(SceneRecognitionMode::Suggest),
        "scene-recognition-auto" => Some(SceneRecognitionMode::Auto),
        _ => None,
    }
}

fn is_expert_style_pack(pack: &StylePack) -> bool {
    pack.expert_profile.is_some() || pack.id.starts_with("builtin.expert.")
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TrayPanelPlacement {
    x: f64,
    y: f64,
}

fn tray_panel_position(
    icon_x: f64,
    icon_y: f64,
    icon_width: f64,
    icon_height: f64,
    panel_width: f64,
    panel_height: f64,
    work_x: f64,
    work_y: f64,
    work_width: f64,
    work_height: f64,
    gap: f64,
    margin: f64,
) -> TrayPanelPlacement {
    let left = work_x + margin;
    let top = work_y + margin;
    let right = work_x + work_width - margin;
    let bottom = work_y + work_height - margin;
    let max_x = (right - panel_width).max(left);
    let max_y = (bottom - panel_height).max(top);
    let clamp = |value: f64, min: f64, max: f64| value.max(min).min(max);

    let centered_x = icon_x + icon_width / 2.0 - panel_width / 2.0;
    let below_y = icon_y + icon_height + gap;
    let above_y = icon_y - panel_height - gap;
    let y = if below_y + panel_height <= bottom {
        below_y.max(top)
    } else if above_y >= top {
        above_y.min(max_y)
    } else {
        clamp(below_y, top, max_y)
    };

    TrayPanelPlacement {
        x: clamp(centered_x, left, max_x),
        y,
    }
}

/// 托盘自绘面板开关:根据托盘所在显示器的可用工作区自动向上或向下弹出;
/// 只 show() 不 set_focus(),
/// 避免弹出瞬间抢走目标 App 的键盘焦点(听写插入链路依赖目标 App 焦点)。
/// 已知边界:用户点击面板内控件时 macOS 仍会激活本 App(标准窗口语义);
/// 彻底的 nonactivating NSPanel 方案见 UI redesign 计划文档 Phase 4 附注。
fn toggle_tray_panel(app: &tauri::AppHandle, rect: &tauri::Rect) {
    let Some(panel) = app.get_webview_window("panel") else {
        log::warn!("[tray] panel window missing; fallback to main window");
        show_main_window(app);
        return;
    };
    if panel.is_visible().unwrap_or(false) {
        let _ = panel.hide();
        return;
    }
    let fallback_monitor = panel
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| panel.primary_monitor().ok().flatten());
    let fallback_scale = fallback_monitor
        .as_ref()
        .map(|monitor| monitor.scale_factor())
        .unwrap_or(1.0);
    let candidate_pos = rect.position.to_physical::<f64>(fallback_scale);
    let candidate_size = rect.size.to_physical::<f64>(fallback_scale);
    let monitor = panel
        .monitor_from_point(
            candidate_pos.x + candidate_size.width / 2.0,
            candidate_pos.y + candidate_size.height / 2.0,
        )
        .ok()
        .flatten()
        .or(fallback_monitor);
    let scale = monitor
        .as_ref()
        .map(|monitor| monitor.scale_factor())
        .unwrap_or(fallback_scale);
    let icon_pos = rect.position.to_physical::<f64>(scale);
    let icon_size = rect.size.to_physical::<f64>(scale);
    let panel_size = panel
        .outer_size()
        .map(|size| (size.width as f64, size.height as f64))
        .unwrap_or((340.0 * scale, 368.0 * scale));
    let placement = monitor
        .as_ref()
        .map(|monitor| {
            let work_area = monitor.work_area();
            tray_panel_position(
                icon_pos.x,
                icon_pos.y,
                icon_size.width,
                icon_size.height,
                panel_size.0,
                panel_size.1,
                work_area.position.x as f64,
                work_area.position.y as f64,
                work_area.size.width as f64,
                work_area.size.height as f64,
                6.0 * scale,
                8.0 * scale,
            )
        })
        .unwrap_or(TrayPanelPlacement {
            x: icon_pos.x + icon_size.width / 2.0 - panel_size.0 / 2.0,
            y: icon_pos.y + icon_size.height + 6.0 * scale,
        });
    let _ = panel.set_position(tauri::PhysicalPosition::new(placement.x, placement.y));
    let _ = panel.show();
}

fn build_tray_menu<M: Manager<tauri::Wry>>(
    app: &M,
    coordinator: &Arc<coordinator::Coordinator>,
) -> tauri::Result<TrayMenu> {
    let toggle = MenuItemBuilder::with_id("toggle", "显示主窗口").build(app)?;
    let microphone_menu = build_microphone_tray_menu(app, coordinator)?;
    let scene_recognition_menu = build_scene_recognition_tray_menu(app, coordinator)?;
    let expert_style_pack_menu = build_expert_style_pack_tray_menu(app, coordinator)?;
    let quit = MenuItemBuilder::with_id("quit", "退出 Stype").build(app)?;
    let mut builder = MenuBuilder::new(app);
    let style_menu = if tray_style_menu_enabled() {
        Some(build_style_tray_menu(app, coordinator)?)
    } else {
        None
    };
    if let Some(style_menu) = &style_menu {
        builder = builder.item(&style_menu.submenu);
    }
    let menu = builder
        .items(&[
            &toggle,
            &microphone_menu.submenu,
            &scene_recognition_menu.submenu,
            &expert_style_pack_menu.submenu,
            &quit,
        ])
        .build()?;
    Ok(TrayMenu {
        menu,
        microphone_items: microphone_menu.items,
        expert_style_pack_items: expert_style_pack_menu.items,
    })
}

fn build_scene_recognition_tray_menu<M: Manager<tauri::Wry>>(
    app: &M,
    coordinator: &Arc<coordinator::Coordinator>,
) -> tauri::Result<SceneRecognitionTrayMenu> {
    let selected = coordinator.prefs().get().scene_recognition.global_mode;
    let mut submenu = SubmenuBuilder::with_id(app, "scene-recognition", "场景识别");
    for (id, label, _mode, checked) in tray_scene_recognition_menu_entries(selected) {
        let item = CheckMenuItemBuilder::with_id(&id, label)
            .checked(checked)
            .build(app)?;
        submenu = submenu.item(&item);
    }
    Ok(SceneRecognitionTrayMenu {
        submenu: submenu.build()?,
    })
}

fn build_style_tray_menu<M: Manager<tauri::Wry>>(
    app: &M,
    coordinator: &Arc<coordinator::Coordinator>,
) -> tauri::Result<StyleTrayMenu> {
    let prefs = coordinator.prefs().get();
    let selected = coordinator
        .style_packs()
        .get_or_default_active(&prefs.active_style_pack_id)
        .map(|pack| pack.base_mode)
        .unwrap_or(prefs.default_mode);
    let mut submenu = SubmenuBuilder::with_id(app, "style", "输出风格");
    for entry in tray_polish_mode_menu_entries(selected) {
        let item = CheckMenuItemBuilder::with_id(&entry.id, entry.label)
            .checked(entry.checked)
            .build(app)?;
        submenu = submenu.item(&item);
    }
    Ok(StyleTrayMenu {
        submenu: submenu.build()?,
    })
}

fn build_expert_style_pack_tray_menu<M: Manager<tauri::Wry>>(
    app: &M,
    coordinator: &Arc<coordinator::Coordinator>,
) -> tauri::Result<ExpertStylePackTrayMenu> {
    let prefs = coordinator.prefs().get();
    let active_style_pack_id = coordinator
        .style_packs()
        .get_or_default_active(&prefs.active_style_pack_id)
        .map(|pack| pack.id)
        .unwrap_or(prefs.active_style_pack_id);
    let mut submenu = SubmenuBuilder::with_id(app, "expert-style-pack", "选择专家包");
    let packs = match coordinator.style_packs().list() {
        Ok(packs) => packs,
        Err(err) => {
            log::warn!("[tray] list expert style packs failed: {err}");
            Vec::new()
        }
    };
    let builtin_pack_ids = [
        BUILTIN_STYLE_PACK_RAW_ID,
        BUILTIN_STYLE_PACK_LIGHT_ID,
        BUILTIN_STYLE_PACK_STRUCTURED_ID,
        BUILTIN_STYLE_PACK_FORMAL_ID,
    ];
    let builtin_packs = builtin_pack_ids
        .iter()
        .filter_map(|id| {
            packs
                .iter()
                .find(|pack| pack.enabled && pack.id == *id)
                .cloned()
        })
        .collect::<Vec<_>>();
    let expert_packs = packs
        .into_iter()
        .filter(|pack| {
            pack.enabled
                && is_expert_style_pack(pack)
                && !builtin_pack_ids
                    .iter()
                    .any(|builtin_id| pack.id == *builtin_id)
        })
        .collect::<Vec<_>>();
    let mut items = Vec::new();

    for (index, pack) in builtin_packs.into_iter().enumerate() {
        let id = format!("expert-style-pack-builtin-{index}");
        let label = if pack.name.trim().is_empty() {
            pack.base_mode.display_name().to_string()
        } else {
            pack.name.clone()
        };
        let item = CheckMenuItemBuilder::with_id(&id, label)
            .checked(pack.id == active_style_pack_id)
            .build(app)?;
        submenu = submenu.item(&item);
        items.push(TrayExpertStylePackMenuItem {
            id,
            style_pack_id: pack.id,
        });
    }

    for (index, pack) in expert_packs.into_iter().enumerate() {
        let id = format!("expert-style-pack-{index}");
        let label = if pack.name.trim().is_empty() {
            pack.id.clone()
        } else {
            pack.name.clone()
        };
        let item = CheckMenuItemBuilder::with_id(&id, label)
            .checked(pack.id == active_style_pack_id)
            .build(app)?;
        submenu = submenu.item(&item);
        items.push(TrayExpertStylePackMenuItem {
            id,
            style_pack_id: pack.id,
        });
    }

    Ok(ExpertStylePackTrayMenu {
        submenu: submenu.build()?,
        items,
    })
}

fn build_microphone_tray_menu<M: Manager<tauri::Wry>>(
    app: &M,
    coordinator: &Arc<coordinator::Coordinator>,
) -> tauri::Result<MicrophoneTrayMenu> {
    let selected = coordinator.prefs().get().microphone_device_name;
    let mut items = Vec::new();
    let mut submenu = SubmenuBuilder::with_id(app, "microphone", "选择麦克风");
    let devices = match recorder::list_input_devices() {
        Ok(devices) => devices,
        Err(err) => {
            log::warn!("[tray] list microphone devices failed: {err}");
            Vec::new()
        }
    };
    let selected_available =
        selected.trim().is_empty() || devices.iter().any(|device| device.name == selected);

    let default_item = CheckMenuItemBuilder::with_id("mic-default", "系统默认麦克风")
        .checked(selected.trim().is_empty() || !selected_available)
        .build(app)?;
    submenu = submenu.item(&default_item);
    items.push(commands::TrayMicrophoneMenuItem {
        id: "mic-default".to_string(),
        device_name: String::new(),
        item: default_item,
    });

    if devices.is_empty() {
        let empty = MenuItemBuilder::with_id("mic-empty", "未发现麦克风")
            .enabled(false)
            .build(app)?;
        submenu = submenu.item(&empty);
    } else {
        for (index, device) in devices.into_iter().enumerate() {
            let id = format!("mic-device-{index}");
            let label = if device.is_default {
                format!("{}（系统默认）", device.name)
            } else {
                device.name.clone()
            };
            let item = CheckMenuItemBuilder::with_id(&id, label)
                .checked(selected == device.name)
                .build(app)?;
            submenu = submenu.item(&item);
            items.push(commands::TrayMicrophoneMenuItem {
                id,
                device_name: device.name,
                item,
            });
        }
    }

    Ok(MicrophoneTrayMenu {
        submenu: submenu.build()?,
        items,
    })
}

pub(crate) fn refresh_tray_microphone_menu(app: &AppHandle) -> tauri::Result<()> {
    let coordinator = app.state::<Arc<coordinator::Coordinator>>();
    let tray_menu = build_tray_menu(app, &coordinator)?;
    if let Some(tray) = app.tray_by_id("main-tray") {
        tray.set_menu(Some(tray_menu.menu))?;
    }
    let state = app.state::<commands::TrayMicrophoneMenuState>();
    *state.lock() = tray_menu.microphone_items;
    let state = app.state::<TrayExpertStylePackMenuState>();
    *state.lock() = tray_menu.expert_style_pack_items;
    Ok(())
}

fn microphone_device_signature() -> Option<Vec<(String, bool)>> {
    match recorder::list_input_devices() {
        Ok(devices) => Some(
            devices
                .into_iter()
                .map(|device| (device.name, device.is_default))
                .collect(),
        ),
        Err(err) => {
            log::warn!("[tray] watch microphone devices failed: {err}");
            None
        }
    }
}

fn start_tray_microphone_watcher(app: AppHandle) {
    TRAY_MICROPHONE_WATCHER_STOPPING.store(false, Ordering::Relaxed);
    if let Err(err) = std::thread::Builder::new()
        .name("openless-tray-mic-watch".into())
        .spawn(move || {
            let mut last_signature = microphone_device_signature();
            while !TRAY_MICROPHONE_WATCHER_STOPPING.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5000));
                if TRAY_MICROPHONE_WATCHER_STOPPING.load(Ordering::Relaxed) {
                    break;
                }
                let signature = microphone_device_signature();
                if signature == last_signature {
                    continue;
                }
                last_signature = signature;
                let app = app.clone();
                let refresh_app = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Err(err) = refresh_tray_microphone_menu(&refresh_app) {
                        log::warn!(
                            "[tray] refresh microphone menu after device change failed: {err}"
                        );
                    }
                    let _ = refresh_app.emit("microphone:devices-changed", serde_json::json!({}));
                });
            }
        })
    {
        log::warn!("[tray] start microphone watcher failed: {err}");
    }
}

fn handle_microphone_tray_menu_event(app: &AppHandle, id: &str) {
    let tray_items = app.state::<commands::TrayMicrophoneMenuState>();
    let items = tray_items.lock();
    let Some(selected) = items.iter().find(|item| item.id == id) else {
        return;
    };

    let coord = app.state::<Arc<coordinator::Coordinator>>();
    let mut prefs = coord.prefs().get();
    prefs.microphone_device_name = selected.device_name.clone();
    if let Err(err) = coord.prefs().set(prefs.clone()) {
        log::warn!("[tray] save microphone preference failed: {err}");
        return;
    }
    let _ = app.emit("prefs:changed", &prefs);

    commands::sync_tray_microphone_selection(&items, &selected.device_name);
}

fn handle_style_tray_menu_event(app: &AppHandle, id: &str) -> bool {
    let Some(mode) = parse_tray_polish_mode_id(id) else {
        return false;
    };
    let coord = app.state::<Arc<coordinator::Coordinator>>();
    if let Err(err) = commands::activate_builtin_style_mode(&coord, app, mode) {
        log::warn!("[tray] activate builtin style mode failed: {err}");
        return true;
    }
    if let Err(err) = refresh_tray_microphone_menu(app) {
        log::warn!("[tray] refresh style menu after polish mode change failed: {err}");
    }
    true
}

fn handle_expert_style_pack_tray_menu_event(app: &AppHandle, id: &str) -> bool {
    let style_pack_id = {
        let tray_items = app.state::<TrayExpertStylePackMenuState>();
        let items = tray_items.lock();
        let Some(selected) = items.iter().find(|item| item.id == id) else {
            return false;
        };
        selected.style_pack_id.clone()
    };
    let coord = app.state::<Arc<coordinator::Coordinator>>();
    if let Err(err) = commands::activate_style_pack_by_id(&coord, app, &style_pack_id) {
        log::warn!("[tray] activate expert style pack failed: {err}");
        return true;
    }
    if let Err(err) = refresh_tray_microphone_menu(app) {
        log::warn!("[tray] refresh expert style pack menu failed: {err}");
    }
    true
}

fn handle_scene_recognition_tray_menu_event(app: &AppHandle, id: &str) -> bool {
    let Some(mode) = parse_tray_scene_recognition_mode_id(id) else {
        return false;
    };
    let coord = app.state::<Arc<coordinator::Coordinator>>();
    let prefs = match coord.prefs().update(|prefs| {
        prefs.scene_recognition.global_mode = mode;
        Ok(())
    }) {
        Ok(prefs) => prefs,
        Err(err) => {
            log::warn!("[tray] save scene recognition mode failed: {err}");
            return true;
        }
    };
    let _ = app.emit("prefs:changed", &prefs);
    let _ = app.emit_to("main", "prefs:changed", &prefs);
    if let Err(err) = refresh_tray_microphone_menu(app) {
        log::warn!("[tray] refresh scene recognition menu failed: {err}");
    }
    true
}

/// 把 Win11 原生标题栏底色刷成白色，与应用 sidebar 视觉统一。需要 Win11 22H2+
/// (Build 22621+) 才支持 `DWMWA_CAPTION_COLOR`(35)；老 Windows 上 DwmSetWindowAttribute
/// 返回错误，仅打 warn 不阻塞启动。
#[cfg(target_os = "windows")]
fn apply_windows_caption_color<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};

    let handle = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle,
        Ok(other) => {
            log::warn!("[main] unexpected raw window handle for caption color: {other:?}");
            return;
        }
        Err(e) => {
            log::warn!("[main] read raw window handle for caption color failed: {e}");
            return;
        }
    };
    let hwnd = HWND(handle.hwnd.get() as *mut core::ffi::c_void);

    // COLORREF 0x00BBGGRR 编码——选用 rgb(245,245,247) 跟 WindowChrome 的 glass linear-gradient
    // 起始色一致，减小原生 caption bar 跟应用磨砂玻璃的色差（用户反馈：纯白 caption + 半透灰 glass
    // 色差很丑）。R=0xF5 G=0xF5 B=0xF7 → COLORREF = 0x00F7F5F5。
    let glass_match: u32 = 0x00F7F5F5;
    unsafe {
        if let Err(e) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &glass_match as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&glass_match) as u32,
        ) {
            log::warn!("[main] set caption color failed (likely pre-22H2 Win): {e}");
        }
    }
}

#[tauri::command]
async fn restart_app(app: AppHandle) -> Result<(), String> {
    if let Some(coord) = app.try_state::<Arc<coordinator::Coordinator>>() {
        coord.quiesce_for_final_restart().await;
    }
    #[cfg(target_os = "macos")]
    self_updater::strip_macos_quarantine_on_current_bundle();
    app.restart();
}

/// 把日志同时写到 stderr + ~/Library/Logs/OpenLess/openless.log（match Swift `Log.swift`）。
fn init_file_logger() {
    use simplelog::{
        ColorChoice, CombinedLogger, ConfigBuilder, LevelFilter, TermLogger, TerminalMode,
        WriteLogger,
    };
    let log_dir = log_dir_path();
    let _ = std::fs::create_dir_all(&log_dir);
    let log_file = log_dir.join("openless.log");
    if let Err(e) = rotate_log_if_too_large(&log_file) {
        eprintln!("[logger] WARN 日志轮转失败: {e}");
    }
    let config = ConfigBuilder::new().set_time_format_rfc3339().build();
    let mut loggers: Vec<Box<dyn simplelog::SharedLogger>> = vec![TermLogger::new(
        LevelFilter::Info,
        config.clone(),
        TerminalMode::Mixed,
        ColorChoice::Auto,
    )];
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
    {
        loggers.push(WriteLogger::new(LevelFilter::Info, config, file));
    }
    let _ = CombinedLogger::init(loggers);
}

fn rotate_log_if_too_large(path: &std::path::Path) -> std::io::Result<()> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return Ok(());
    };
    if metadata.len() <= LOG_ROTATE_LIMIT_BYTES {
        return Ok(());
    }

    let archive = path.with_file_name("openless.log.1");
    match std::fs::remove_file(&archive) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::fs::rename(path, archive)
}

pub fn log_dir_path() -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(home)
                .join("Library")
                .join("Logs")
                .join("OpenLess");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return std::path::PathBuf::from(local)
                .join("OpenLess")
                .join("Logs");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("OpenLess")
                .join("logs");
        }
    }
    std::env::temp_dir().join("OpenLess")
}

pub(crate) fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    activate_window_mode(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    activate_app(app);
}

pub(crate) fn show_main_assistant_tab<R: Runtime>(app: &AppHandle<R>) {
    show_main_window(app);
    let _ = app.emit_to("main", "openless:navigate-assistant", ());
}

/// 把 CLI intent 路由到 coordinator。两个入口共用：
/// 1. 首次启动（lib.rs setup 末尾）
/// 2. single-instance 回调（第二个进程被拦截后转发 argv）
///
/// 异步动作（start_dictation / stop_dictation 是 async）通过 tauri 自带 runtime spawn，
/// 不阻塞回调线程。所有动作都按 coordinator 当前状态自检：
/// - ToggleDictation 在 Idle → start，在 Listening → stop，Starting/Processing/Inserting 忽略并记日志
/// - ToggleQa 直接转发到 handle_qa_hotkey_pressed（语义等同于按一次 QA 热键）
/// - CancelDictation 直接调 cancel（cancel 本身在非 Listening 时也安全）
fn dispatch_cli_intent<R: Runtime>(app: &AppHandle<R>, intent: cli::CliIntent) {
    let coordinator = app
        .try_state::<Arc<coordinator::Coordinator>>()
        .map(|s| Arc::clone(&*s));
    let Some(coordinator) = coordinator else {
        log::warn!("[cli] coordinator not yet managed; dropping intent={intent:?}");
        return;
    };
    match intent {
        cli::CliIntent::ToggleDictation => {
            let coord = Arc::clone(&coordinator);
            spawn_cli_async_task("dictation", async move {
                let phase = coord.dictation_phase_for_cli();
                use coordinator_state::SessionPhase;
                match phase {
                    SessionPhase::Idle => {
                        log::info!("[cli] toggle-dictation: Idle → start_dictation");
                        if let Err(e) = coord.start_dictation().await {
                            log::warn!("[cli] start_dictation failed: {e}");
                        }
                    }
                    SessionPhase::Listening => {
                        log::info!("[cli] toggle-dictation: Listening → stop_dictation");
                        if let Err(e) = coord.stop_dictation().await {
                            log::warn!("[cli] stop_dictation failed: {e}");
                        }
                    }
                    SessionPhase::Starting => {
                        // 复用 stop_dictation 自身的 Starting → pending_stop 处理，
                        // 与按一次主热键的行为对齐（issue #51）。
                        log::info!("[cli] toggle-dictation: Starting → stop_dictation (pending)");
                        if let Err(e) = coord.stop_dictation().await {
                            log::warn!("[cli] stop_dictation failed: {e}");
                        }
                    }
                    other => {
                        log::info!("[cli] toggle-dictation ignored (phase={other:?})");
                    }
                }
            });
        }
        cli::CliIntent::ToggleQa => {
            let coord = Arc::clone(&coordinator);
            spawn_cli_async_task("qa", async move {
                log::info!("[cli] toggle-qa: dispatching to qa hotkey handler");
                coord.cli_toggle_qa_panel().await;
            });
        }
        cli::CliIntent::ToggleAiCommand => {
            log::info!("[cli] toggle-ai-command: dispatching to AI Command hotkey handler");
            coordinator.cli_toggle_ai_command();
        }
        cli::CliIntent::ToggleAssistant => {
            let coord = Arc::clone(&coordinator);
            spawn_cli_async_task("assistant", async move {
                log::info!("[cli] toggle-assistant: dispatching to assistant hotkey handler");
                coord.cli_toggle_assistant_panel().await;
            });
        }
        cli::CliIntent::AssistantAsk(question) => {
            let coord = Arc::clone(&coordinator);
            spawn_cli_async_task("assistant-ask", async move {
                log::info!("[cli] assistant-ask: 唤起助手并以文字提问");
                // submit_assistant_text_question 内部会 open 浮窗 + 走引擎问答 + 落盘会话。
                if let Err(e) = coord.submit_assistant_text_question(question, false).await {
                    log::warn!("[cli] assistant-ask failed: {e}");
                }
            });
        }
        cli::CliIntent::CancelDictation => {
            log::info!("[cli] cancel-dictation: invoking cancel");
            coordinator.cancel_dictation();
        }
        cli::CliIntent::ReloadPrefs => {
            log::info!("[cli] reload-prefs: re-reading preferences.json");
            let coord = Arc::clone(&coordinator);
            let app = app.clone();
            // persist_settings 里的热键刷新会碰主线程资源,与 set_settings 同栈安全;
            // 放主线程跑,避免 IPC/回调线程上的 NSStatusItem 断言。
            let _ = app.clone().run_on_main_thread(move || {
                if let Err(e) = commands::reload_settings_from_disk(&coord, &app) {
                    log::warn!("[cli] reload-prefs failed: {e}");
                }
            });
        }
        cli::CliIntent::McpVoiceReply {
            output_path,
            timeout_secs,
        } => {
            let coord = Arc::clone(&coordinator);
            spawn_cli_async_task("mcp-voice-reply", async move {
                log::info!(
                    "[cli] mcp-voice-reply: starting hands-free isolated voice capture (timeout={}s)",
                    timeout_secs
                );
                coord
                    .run_mcp_voice_reply_capture(output_path, timeout_secs)
                    .await;
            });
        }
    }
}

fn spawn_cli_async_task<F>(name: &'static str, task: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    let thread_name = format!("openless-cli-{name}");
    if let Err(e) = std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || tauri::async_runtime::block_on(task))
    {
        log::warn!("[cli] failed to spawn {name} task: {e}");
    }
}

pub(crate) fn request_microphone_from_foreground<R: Runtime>(
    app: &AppHandle<R>,
) -> permissions::PermissionStatus {
    show_main_window(app);
    wait_for_app_activation(app);
    permissions::request_microphone()
}

fn hide_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    activate_menu_bar_mode(app);
}

#[cfg(target_os = "macos")]
fn activate_window_mode<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let _ = app.set_dock_visibility(true);
    let _ = app.show();
}

#[cfg(not(target_os = "macos"))]
fn activate_window_mode<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(target_os = "macos")]
fn activate_menu_bar_mode<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    let _ = app.set_dock_visibility(false);
}

#[cfg(not(target_os = "macos"))]
fn activate_menu_bar_mode<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(target_os = "macos")]
fn activate_app<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.run_on_main_thread(|| {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Bool};

        unsafe {
            let Some(cls) = AnyClass::get("NSApplication") else {
                return;
            };
            let ns_app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !ns_app.is_null() {
                let _: () = msg_send![ns_app, activateIgnoringOtherApps: Bool::YES];
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn activate_app<R: Runtime>(_app: &AppHandle<R>) {}

/// 展示胶囊后调用：若 OpenLess 已是前台 app，用 makeKeyWindow 还原主窗口焦点。
/// 不调 NSApp.activate，不抢其他 app 焦点，符合 CLAUDE.md 约束。
#[cfg(target_os = "macos")]
pub(crate) fn restore_main_window_key_if_active<R: Runtime>(app: &AppHandle<R>) {
    let main = app.get_webview_window("main");
    let _ = app.run_on_main_thread(move || {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Bool};
        unsafe {
            let Some(cls) = AnyClass::get("NSApplication") else {
                return;
            };
            let ns_app: *mut AnyObject = msg_send![cls, sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let is_active: Bool = msg_send![ns_app, isActive];
            if !is_active.as_bool() {
                return;
            }
            let Some(main) = main else {
                return;
            };
            match main.ns_window() {
                Ok(handle) => {
                    let main_win = handle as *mut AnyObject;
                    if !main_win.is_null() {
                        let _: () = msg_send![main_win, makeKeyWindow];
                    }
                }
                Err(e) => log::warn!("[main] ns_window unavailable for key restore: {e}"),
            };
        }
    });
}

#[cfg(target_os = "macos")]
fn wait_for_app_activation<R: Runtime>(app: &AppHandle<R>) {
    let (tx, rx) = mpsc::channel();
    let _ = app.run_on_main_thread(move || {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Bool};

        unsafe {
            let Some(cls) = AnyClass::get("NSApplication") else {
                let _ = tx.send(());
                return;
            };
            let ns_app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !ns_app.is_null() {
                let _: () = msg_send![ns_app, activateIgnoringOtherApps: Bool::YES];
            }
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_millis(800));
    std::thread::sleep(Duration::from_millis(150));
}

#[cfg(not(target_os = "macos"))]
fn wait_for_app_activation<R: Runtime>(_app: &AppHandle<R>) {}

/// QA 浮窗的目标尺寸（issue #118）。胶囊默认 220×96 + Dock 80pt + 8pt gap，
/// 算下来 QA 窗口顶部坐标 = h - 80 - 96 - 8 - 280。
const QA_WINDOW_WIDTH: f64 = 380.0;
const QA_WINDOW_HEIGHT: f64 = 440.0;
const ASSISTANT_WINDOW_WIDTH: f64 = 440.0;
const ASSISTANT_WINDOW_HEIGHT: f64 = 560.0;
/// 胶囊与 QA 窗口的间距，与设计稿一致。
const QA_WINDOW_GAP_TO_CAPSULE: f64 = 8.0;
/// 给 macOS Dock 留的下边距（与 capsule 同源）。
const DOCK_BOTTOM_PADDING_FOR_QA: f64 = 80.0;

/// 把 QA 浮窗放到屏幕底部居中、紧贴胶囊上方。tauri 启动期 + show 之前都会调一次，
/// 防止用户切换显示器后位置错乱。
fn position_qa_window<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<()> {
    let monitor = match window.current_monitor()? {
        Some(m) => m,
        None => return Ok(()),
    };
    let scale = monitor.scale_factor();
    let size = monitor.size();
    let logical_w = size.width as f64 / scale;
    let logical_h = size.height as f64 / scale;
    let capsule_height = capsule_height_for_qa();
    let x = ((logical_w - QA_WINDOW_WIDTH) / 2.0).max(0.0);
    let y = (logical_h
        - DOCK_BOTTOM_PADDING_FOR_QA
        - capsule_height
        - QA_WINDOW_GAP_TO_CAPSULE
        - QA_WINDOW_HEIGHT)
        .max(0.0);
    window.set_size(tauri::LogicalSize::new(QA_WINDOW_WIDTH, QA_WINDOW_HEIGHT))?;
    window.set_position(LogicalPosition::new(x, y))?;
    Ok(())
}

fn position_assistant_window<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
) -> tauri::Result<()> {
    let monitor = match window.current_monitor()? {
        Some(monitor) => monitor,
        None => return Ok(()),
    };
    let scale = monitor.scale_factor();
    let size = monitor.size();
    let logical_w = size.width as f64 / scale;
    let logical_h = size.height as f64 / scale;
    let capsule_height = capsule_height_for_qa();
    let x = ((logical_w - ASSISTANT_WINDOW_WIDTH) / 2.0).max(0.0);
    let y = (logical_h
        - DOCK_BOTTOM_PADDING_FOR_QA
        - capsule_height
        - QA_WINDOW_GAP_TO_CAPSULE
        - ASSISTANT_WINDOW_HEIGHT)
        .max(0.0);
    window.set_size(tauri::LogicalSize::new(
        ASSISTANT_WINDOW_WIDTH,
        ASSISTANT_WINDOW_HEIGHT,
    ))?;
    window.set_position(LogicalPosition::new(x, y))?;
    Ok(())
}

/// 显示 QA 窗口并发一条状态事件（前端订阅 `qa:state`）。
/// `content_kind` 是不透明字符串（"loading" / "answer" / "idle" 等），
/// 让前端 React 视图自行决定渲染哪一种。**不**抢前台 app 焦点（保证 Cmd+C
/// fallback 仍能从原 app 拿到选区）。
/// 准备截图标注窗:发截图路径事件,等前端读图并画完后再显示。窗口是常驻隐藏的
/// (tauri.conf label=annotate),前端 Annotate 页监听 shot:annotate 换底图。
/// 必须在主线程调用(调用方已 run_on_main_thread)。
pub(crate) fn show_annotate_window<R: tauri::Runtime>(app: &AppHandle<R>, png_path: &str) {
    let Some(window) = app.get_webview_window("annotate") else {
        log::warn!("[shot] annotate 窗口不存在");
        return;
    };
    // 冻屏蒙层:铺满主屏原位覆盖(含菜单栏),让截图看起来"原地冻结"。
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let _ = window.set_position(tauri::PhysicalPosition::new(0, 0));
        let _ = window.set_size(*monitor.size());
    }
    let _ = app.emit_to("annotate", "shot:annotate", png_path);
}

pub(crate) fn show_prepared_annotate_window<R: tauri::Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window("annotate") else {
        log::warn!("[shot] annotate 窗口不存在");
        return;
    };
    if let Err(e) = window.show() {
        log::warn!("[shot] annotate show failed: {e}");
    }
    // 提窗口层级到 screen-saver 级,盖住菜单栏/Dock(微信截图同款姿势)。
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        if let Ok(handle) = window.ns_window() {
            let ns = handle as *mut AnyObject;
            if !ns.is_null() {
                unsafe {
                    let _: () = msg_send![ns, setLevel: 1000_i64];
                }
            }
        }
    }
    let _ = window.set_focus();
}

pub(crate) fn show_qa_window<R: tauri::Runtime>(app: &AppHandle<R>, content_kind: &str) {
    let Some(window) = app.get_webview_window("qa") else {
        log::info!("[qa] show 跳过：qa 窗口不存在 (content_kind={content_kind})");
        return;
    };
    // 仅首次 show 时居中；之后保留用户拖动后的位置。
    if !QA_WINDOW_POSITIONED.load(Ordering::Relaxed) {
        if let Err(e) = position_qa_window(&window) {
            log::warn!("[qa] position before first show failed: {e}");
        }
        QA_WINDOW_POSITIONED.store(true, Ordering::Relaxed);
    }
    // macOS：不用 window.show()（它会 makeKeyAndOrderFront 把 OpenLess 推成 frontmost，
    // 之后 capture_selection 的 AX read / Cmd+C fallback 都跑在 OpenLess 自己的 webview 上
    // → 抓不到原 app 选区）。改用 orderFrontRegardless 让窗口可见但**不**成为 key window，
    // frontmost 仍是用户原 app，AX 还能读到选区。这是 Spotlight / Raycast 的标准做法。
    //
    // ⚠️ 关键：NSWindow 任何操作必须在主线程，macOS 26 是硬断言（违反直接 SIGTRAP）。
    // show_qa_window 经常从 tokio worker 调（qa_hotkey_bridge_loop），所以裸 ObjC msg_send
    // 必须用 `app.run_on_main_thread` dispatch 到主线程。详见 issue #118 v2。
    #[cfg(target_os = "macos")]
    {
        let window_clone = window.clone();
        let _ = app.run_on_main_thread(move || {
            use objc2::msg_send;
            use objc2::runtime::AnyObject;
            match window_clone.ns_window() {
                Ok(handle) => {
                    let ns = handle as *mut AnyObject;
                    if ns.is_null() {
                        log::warn!("[qa] ns_window null; falling back to window.show()");
                        let _ = window_clone.show();
                    } else {
                        unsafe {
                            let _: () = msg_send![ns, orderFrontRegardless];
                        }
                    }
                }
                Err(e) => {
                    log::warn!("[qa] ns_window unavailable: {e}; falling back to window.show()");
                    let _ = window_clone.show();
                }
            }
        });
    }
    #[cfg(target_os = "windows")]
    if !show_qa_window_no_activate(&window) {
        log::warn!("[qa] show_no_activate failed; falling back to window.show()");
        if let Err(e) = window.show() {
            log::warn!("[qa] show fallback failed: {e}");
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    if let Err(e) = window.show() {
        log::warn!("[qa] show failed: {e}");
    }
    let _ = app.emit_to(
        "qa",
        "qa:state",
        serde_json::json!({ "kind": content_kind }),
    );
}

pub(crate) fn show_assistant_window<R: tauri::Runtime>(app: &AppHandle<R>, content_kind: &str) {
    let Some(window) = app.get_webview_window("assistant") else {
        log::info!("[assistant] show 跳过：assistant 窗口不存在 (content_kind={content_kind})");
        return;
    };
    if !ASSISTANT_WINDOW_POSITIONED.load(Ordering::Relaxed) {
        if let Err(e) = position_assistant_window(&window) {
            log::warn!("[assistant] position before first show failed: {e}");
        }
        ASSISTANT_WINDOW_POSITIONED.store(true, Ordering::Relaxed);
    }
    #[cfg(target_os = "macos")]
    {
        let window_clone = window.clone();
        let _ = app.run_on_main_thread(move || {
            use objc2::msg_send;
            use objc2::runtime::AnyObject;
            match window_clone.ns_window() {
                Ok(handle) => {
                    let ns = handle as *mut AnyObject;
                    if ns.is_null() {
                        log::warn!("[assistant] ns_window null; falling back to window.show()");
                        let _ = window_clone.show();
                    } else {
                        unsafe {
                            let _: () = msg_send![ns, orderFrontRegardless];
                        }
                    }
                }
                Err(e) => {
                    log::warn!(
                        "[assistant] ns_window unavailable: {e}; falling back to window.show()"
                    );
                    let _ = window_clone.show();
                }
            }
        });
    }
    #[cfg(target_os = "windows")]
    if !show_qa_window_no_activate(&window) {
        log::warn!("[assistant] show_no_activate failed; falling back to window.show()");
        if let Err(e) = window.show() {
            log::warn!("[assistant] show fallback failed: {e}");
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    if let Err(e) = window.show() {
        log::warn!("[assistant] show failed: {e}");
    }
    let _ = app.emit_to(
        "assistant",
        "assistant:state",
        serde_json::json!({ "kind": content_kind }),
    );
}

/// QA 浮窗的拖动修复（macOS）。
///
/// 配置 `focus: false` 让 Tauri 把窗口创建为 nonactivating panel 风格（避免抢前台 app
/// 焦点）。代价是 AppKit 的 `performWindowDragWithEvent:` 在 nonactivating 窗口上无效，
/// 所以 `data-tauri-drag-region` 和 `WebviewWindow::start_dragging()` 都拖不动。
///
/// 解法是把 NSWindow 的 `movableByWindowBackground` 打开——这条路径不依赖窗口是否成为
/// key window，跟 Spotlight / Raycast 的浮窗是同一手法。设一次就够，整个生命周期保持。
#[cfg(target_os = "macos")]
fn make_qa_window_draggable_macos<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    let Ok(handle) = window.ns_window() else {
        log::warn!("[qa] ns_window unavailable; drag fix skipped");
        return;
    };
    let ns_window = handle as *mut AnyObject;
    if ns_window.is_null() {
        log::warn!("[qa] ns_window null; drag fix skipped");
        return;
    }
    unsafe {
        let _: () = msg_send![ns_window, setMovableByWindowBackground: Bool::YES];
        let _: () = msg_send![ns_window, setMovable: Bool::YES];
    }
    log::info!("[qa] NSWindow movableByWindowBackground=YES");
}

#[cfg(target_os = "macos")]
fn make_assistant_window_draggable_macos<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    let Ok(handle) = window.ns_window() else {
        log::warn!("[assistant] ns_window unavailable; drag fix skipped");
        return;
    };
    let ns_window = handle as *mut AnyObject;
    if ns_window.is_null() {
        log::warn!("[assistant] ns_window null; drag fix skipped");
        return;
    }
    unsafe {
        let _: () = msg_send![ns_window, setMovableByWindowBackground: Bool::YES];
        let _: () = msg_send![ns_window, setMovable: Bool::YES];
    }
    log::info!("[assistant] NSWindow movableByWindowBackground=YES");
}

/// 隐藏 QA 窗口。供 commands::qa_window_dismiss / coordinator session 收尾共用。
pub(crate) fn hide_qa_window<R: tauri::Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("qa") {
        let _ = window.hide();
    }
}

pub(crate) fn hide_assistant_window<R: tauri::Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("assistant") {
        let _ = window.hide();
    }
}

#[cfg(target_os = "windows")]
fn show_qa_window_no_activate<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(raw.hwnd.get() as *mut _);
    if hwnd.0.is_null() {
        return false;
    }

    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    true
}

/// 把 capsule 窗口移到屏幕底部居中，与 Swift `CapsuleWindowController.repositionToBottomCenter` 同效。
/// 留 80pt 给 macOS Dock；Windows 任务栏一般在底部 48pt 以内，整体也合适。
pub(crate) fn resolve_capsule_monitor<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    policy: types::CapsuleMonitorPolicy,
) -> tauri::Result<Option<tauri::Monitor>> {
    if policy == types::CapsuleMonitorPolicy::Primary {
        if let Some(primary) = window.primary_monitor()? {
            return Ok(Some(primary));
        }
        return window.current_monitor();
    }

    if let Ok(cursor) = window.app_handle().cursor_position() {
        let monitors = window.available_monitors()?;
        // 先按物理像素矩形匹配，再按逻辑像素矩形兜底（兼容 macOS / Windows 不同 DPI 坐标系）
        for m in &monitors {
            let pos = m.position();
            let size = m.size();
            let in_phys = cursor.x >= f64::from(pos.x)
                && cursor.x < f64::from(pos.x) + f64::from(size.width)
                && cursor.y >= f64::from(pos.y)
                && cursor.y < f64::from(pos.y) + f64::from(size.height);
            if in_phys {
                return Ok(Some(m.clone()));
            }
        }
        for m in &monitors {
            let scale = m.scale_factor().max(0.5);
            let lx = f64::from(m.position().x) / scale;
            let ly = f64::from(m.position().y) / scale;
            let lw = f64::from(m.size().width) / scale;
            let lh = f64::from(m.size().height) / scale;
            if cursor.x >= lx && cursor.x < lx + lw && cursor.y >= ly && cursor.y < ly + lh {
                return Ok(Some(m.clone()));
            }
        }
    }

    if let Some(cur) = window.current_monitor()? {
        return Ok(Some(cur));
    }
    window.primary_monitor()
}

pub(crate) fn position_capsule_on_monitor<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    monitor: &tauri::Monitor,
    translation_active: bool,
) -> tauri::Result<()> {
    let bounds = capsule_window_bounds(translation_active);
    window.set_size(LogicalSize::new(bounds.width, bounds.height))?;

    let scale = monitor.scale_factor().max(0.5);
    let mon_pos = monitor.position();
    let mon_size = monitor.size();
    let phys_w = (bounds.width * scale).round() as i32;
    #[cfg(target_os = "windows")]
    let bottom_offset_logical =
        capsule_visual_height(translation_active) + 80.0 + bounds.bottom_inset;
    #[cfg(not(target_os = "windows"))]
    let bottom_offset_logical = bounds.height + 66.0;
    let bottom_offset_phys = (bottom_offset_logical * scale).round() as i32;

    let phys_x = mon_pos.x + ((mon_size.width as i32 - phys_w) / 2);
    let phys_y = mon_pos.y + (mon_size.height as i32 - bottom_offset_phys).max(0);
    window.set_position(tauri::PhysicalPosition::new(phys_x, phys_y))?;
    Ok(())
}

/// 把 capsule 窗口移到目标屏幕底部居中，与 Swift `CapsuleWindowController.repositionToBottomCenter` 同效。
pub(crate) fn position_capsule_bottom_center<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    translation_active: bool,
    policy: types::CapsuleMonitorPolicy,
) -> tauri::Result<()> {
    let Some(monitor) = resolve_capsule_monitor(window, policy)? else {
        return Ok(());
    };
    position_capsule_on_monitor(window, &monitor, translation_active)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CapsuleWindowBounds {
    width: f64,
    height: f64,
    bottom_inset: f64,
}

fn capsule_window_bounds(translation_active: bool) -> CapsuleWindowBounds {
    #[cfg(target_os = "windows")]
    {
        const WINDOWS_CAPSULE_PILL_WIDTH: f64 = 196.0;
        const WINDOWS_CAPSULE_SIDE_INSET: f64 = 12.0;
        CapsuleWindowBounds {
            // Keep the existing Windows hitbox width, but express it as
            // pill width (196) + symmetric 12px side insets for shadow room.
            width: WINDOWS_CAPSULE_PILL_WIDTH + WINDOWS_CAPSULE_SIDE_INSET * 2.0,
            height: if translation_active { 118.0 } else { 84.0 },
            bottom_inset: 12.0,
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        // macOS / Linux：168pt 安全视口高度（底部锚定单层声学胶囊，上方预留充足双行实时字幕净空，杜绝顶边削切）。
        let _ = translation_active;
        CapsuleWindowBounds {
            width: 560.0,
            height: 168.0,
            bottom_inset: 0.0,
        }
    }
}

fn capsule_visual_height(_translation_active: bool) -> f64 {
    #[cfg(target_os = "windows")]
    {
        52.0
    }

    #[cfg(not(target_os = "windows"))]
    {
        96.0
    }
}

fn capsule_height_for_qa() -> f64 {
    capsule_visual_height(false)
}

#[cfg(test)]
mod tests {
    use super::{
        capsule_height_for_qa, capsule_visual_height, capsule_window_bounds,
        parse_tray_polish_mode_id, rotate_log_if_too_large, tray_panel_position,
        tray_polish_mode_menu_entries, tray_style_menu_enabled, LOG_ROTATE_LIMIT_BYTES,
    };
    use crate::types::PolishMode;
    use std::io::Write;

    #[test]
    fn tray_style_menu_is_windows_only() {
        #[cfg(target_os = "windows")]
        assert!(tray_style_menu_enabled());

        #[cfg(not(target_os = "windows"))]
        assert!(!tray_style_menu_enabled());
    }

    #[test]
    fn tray_panel_opens_above_a_bottom_taskbar() {
        let placement = tray_panel_position(
            1740.0, 1040.0, 32.0, 32.0, 340.0, 368.0, 0.0, 0.0, 1920.0, 1040.0, 6.0, 8.0,
        );

        assert_eq!(placement.y, 664.0);
        assert!(placement.x + 340.0 <= 1912.0);
    }

    #[test]
    fn tray_panel_opens_below_a_top_menu_bar() {
        let placement = tray_panel_position(
            1500.0, 0.0, 24.0, 24.0, 340.0, 368.0, 0.0, 24.0, 1728.0, 1093.0, 6.0, 8.0,
        );

        assert_eq!(placement.y, 32.0);
    }

    #[test]
    fn tray_panel_stays_inside_horizontal_work_area_edges() {
        let left = tray_panel_position(
            -20.0, 500.0, 32.0, 32.0, 340.0, 368.0, 0.0, 0.0, 1920.0, 1040.0, 6.0, 8.0,
        );
        let right = tray_panel_position(
            1910.0, 500.0, 32.0, 32.0, 340.0, 368.0, 0.0, 0.0, 1920.0, 1040.0, 6.0, 8.0,
        );

        assert_eq!(left.x, 8.0);
        assert_eq!(right.x, 1572.0);
    }

    #[test]
    fn tray_style_menu_lists_builtin_modes_in_expected_order() {
        let entries = tray_polish_mode_menu_entries(PolishMode::Structured);

        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.id.as_str(), entry.label, entry.mode, entry.checked))
                .collect::<Vec<_>>(),
            vec![
                ("style-raw", "原文", PolishMode::Raw, false),
                ("style-light", "轻度润色", PolishMode::Light, false),
                ("style-structured", "清晰结构", PolishMode::Structured, true),
                ("style-formal", "正式表达", PolishMode::Formal, false),
            ]
        );
    }

    #[test]
    fn tray_style_menu_id_parsing_accepts_only_style_items() {
        assert_eq!(
            parse_tray_polish_mode_id("style-raw"),
            Some(PolishMode::Raw)
        );
        assert_eq!(
            parse_tray_polish_mode_id("style-light"),
            Some(PolishMode::Light)
        );
        assert_eq!(
            parse_tray_polish_mode_id("style-structured"),
            Some(PolishMode::Structured)
        );
        assert_eq!(
            parse_tray_polish_mode_id("style-formal"),
            Some(PolishMode::Formal)
        );
        assert_eq!(parse_tray_polish_mode_id("toggle"), None);
        assert_eq!(parse_tray_polish_mode_id("mic-default"), None);
    }

    #[test]
    fn capsule_window_bounds_leave_room_for_windows_shadow() {
        let bounds = capsule_window_bounds(false);
        #[cfg(target_os = "windows")]
        assert_eq!(
            (bounds.width, bounds.height, bounds.bottom_inset),
            (220.0, 84.0, 12.0)
        );

        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            (bounds.width, bounds.height, bounds.bottom_inset),
            (560.0, 168.0, 0.0)
        );
    }

    #[test]
    fn capsule_window_bounds_expand_for_translation_badge() {
        let bounds = capsule_window_bounds(true);
        #[cfg(target_os = "windows")]
        assert_eq!(
            (bounds.width, bounds.height, bounds.bottom_inset),
            (220.0, 118.0, 12.0)
        );

        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            (bounds.width, bounds.height, bounds.bottom_inset),
            (560.0, 168.0, 0.0)
        );
    }

    #[test]
    fn capsule_visual_height_matches_frontend_pill() {
        #[cfg(target_os = "windows")]
        assert_eq!(capsule_visual_height(true), 52.0);

        #[cfg(not(target_os = "windows"))]
        assert_eq!(capsule_visual_height(true), 96.0);
    }

    #[test]
    fn qa_anchor_uses_normal_capsule_height_source() {
        #[cfg(target_os = "windows")]
        assert_eq!(capsule_height_for_qa(), 52.0);

        #[cfg(not(target_os = "windows"))]
        assert_eq!(capsule_height_for_qa(), 96.0);
    }

    #[test]
    fn oversized_log_rotates_to_single_archive() {
        let dir = std::env::temp_dir().join(format!("openless-log-rotate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("openless.log");
        let archive = dir.join("openless.log.1");

        {
            let mut file = std::fs::File::create(&log).unwrap();
            file.set_len(LOG_ROTATE_LIMIT_BYTES + 1).unwrap();
            file.write_all(b"x").unwrap();
        }
        std::fs::write(&archive, b"old").unwrap();

        rotate_log_if_too_large(&log).unwrap();

        assert!(!log.exists());
        assert!(archive.exists());
        assert!(std::fs::metadata(&archive).unwrap().len() > LOG_ROTATE_LIMIT_BYTES);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn small_log_does_not_rotate() {
        let dir = std::env::temp_dir().join(format!("openless-log-small-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("openless.log");
        let archive = dir.join("openless.log.1");
        std::fs::write(&log, b"small").unwrap();

        rotate_log_if_too_large(&log).unwrap();

        assert!(log.exists());
        assert!(!archive.exists());
        assert_eq!(std::fs::read(&log).unwrap(), b"small");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_log_does_not_rotate() {
        let dir = std::env::temp_dir().join(format!("openless-log-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("openless.log");
        let archive = dir.join("openless.log.1");

        rotate_log_if_too_large(&log).unwrap();

        assert!(!log.exists());
        assert!(!archive.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
