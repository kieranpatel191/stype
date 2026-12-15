use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use tauri::{async_runtime, Emitter};

use super::*;

pub(super) const HOTKEY_MASK_QA: u32 = 1 << 0;
pub(super) const HOTKEY_MASK_COMBO: u32 = 1 << 1;
pub(super) const HOTKEY_MASK_TRANSLATION: u32 = 1 << 2;
pub(super) const HOTKEY_MASK_ASSISTANT: u32 = 1 << 3;

const ALL_ACTION_HOTKEY_KINDS: [ActionHotkeyKind; 17] = [
    ActionHotkeyKind::SwitchStyle,
    ActionHotkeyKind::OpenApp,
    ActionHotkeyKind::SceneRecognition,
    ActionHotkeyKind::OutputLengthLevel(1),
    ActionHotkeyKind::OutputLengthLevel(2),
    ActionHotkeyKind::OutputLengthLevel(3),
    ActionHotkeyKind::OutputLengthLevel(4),
    ActionHotkeyKind::OutputLengthLevel(5),
    ActionHotkeyKind::OutputLengthLevel(6),
    ActionHotkeyKind::OutputLengthLevel(7),
    ActionHotkeyKind::PasteLastResult,
    ActionHotkeyKind::AcceptSceneSuggestion,
    ActionHotkeyKind::RawMode,
    ActionHotkeyKind::AiCommand,
    ActionHotkeyKind::ReadAloud,
    ActionHotkeyKind::ScreenshotArea,
    ActionHotkeyKind::ScreenshotFull,
];

pub(super) fn action_hotkey_mask(kind: ActionHotkeyKind) -> u32 {
    match kind {
        ActionHotkeyKind::SwitchStyle => 1 << 4,
        ActionHotkeyKind::OpenApp => 1 << 5,
        ActionHotkeyKind::SceneRecognition => 1 << 6,
        ActionHotkeyKind::OutputLengthLevel(level) => 1 << (7 + output_length_level_index(level)),
        ActionHotkeyKind::PasteLastResult => 1 << 14,
        ActionHotkeyKind::AcceptSceneSuggestion => 1 << 15,
        ActionHotkeyKind::RawMode => 1 << 16,
        ActionHotkeyKind::ReadAloud => 1 << 17,
        ActionHotkeyKind::ScreenshotArea => 1 << 18,
        ActionHotkeyKind::ScreenshotFull => 1 << 19,
        ActionHotkeyKind::AiCommand => 1 << 20,
    }
}

#[derive(Default)]
pub(super) struct HotkeySupervisorSignal {
    epoch: Mutex<u64>,
    cv: Condvar,
}

impl HotkeySupervisorSignal {
    pub(super) fn current_epoch(&self) -> u64 {
        *self.epoch.lock()
    }

    pub(super) fn notify_all(&self) {
        let mut guard = self.epoch.lock();
        *guard = guard.wrapping_add(1);
        self.cv.notify_all();
    }

    pub(super) fn wait(&self, seen_epoch: &mut u64, timeout: Option<Duration>) {
        let mut guard = self.epoch.lock();
        if *guard != *seen_epoch {
            *seen_epoch = *guard;
            return;
        }
        match timeout {
            Some(dur) => {
                let _ = self.cv.wait_for(&mut guard, dur);
            }
            None => {
                self.cv.wait(&mut guard);
            }
        }
        *seen_epoch = *guard;
    }
}

#[derive(Default)]
pub(super) struct HotkeyRegistryControl {
    worker_started: AtomicBool,
    enabled_mask: AtomicU32,
    pub(super) signal: HotkeySupervisorSignal,
}

impl HotkeyRegistryControl {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn enable_mask(&self, inner: &Arc<Inner>, mask: u32) {
        self.enabled_mask.fetch_or(mask, Ordering::SeqCst);
        if self
            .worker_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            let worker_inner = Arc::clone(inner);
            std::thread::Builder::new()
                .name("openless-hotkey-registry".into())
                .spawn(move || hotkey_registry_loop(worker_inner))
                .ok();
        }
        self.signal.notify_all();
    }

    pub(super) fn disable_mask(&self, mask: u32) {
        self.enabled_mask.fetch_and(!mask, Ordering::SeqCst);
        self.signal.notify_all();
    }

    pub(super) fn is_enabled(&self, mask: u32) -> bool {
        (self.enabled_mask.load(Ordering::SeqCst) & mask) != 0
    }
}

// ─────────────────────────── modifier hotkey supervisor ───────────────────────────

pub(super) fn hotkey_supervisor_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    let mut seen_epoch = inner.hotkey_registry.signal.current_epoch();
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
            inner
                .hotkey_registry
                .signal
                .wait(&mut seen_epoch, Some(Duration::from_secs(3)));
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
                    monitor.set_exclusive_double_tap_takeover(prefs.exclusive_hotkey_takeover);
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
                inner
                    .hotkey_registry
                    .signal
                    .wait(&mut seen_epoch, Some(Duration::from_secs(3)));
            }
        }
    }
}

// ───────────────────── unified event-driven hotkey registry ─────────────────────

enum PendingMainThreadInstall {
    Qa(ShortcutBinding),
    Assistant(ShortcutBinding),
    Combo(ShortcutBinding),
    Translation(ShortcutBinding),
    Action(ActionHotkeyKind, ShortcutBinding),
}

fn hotkey_registry_loop(inner: Arc<Inner>) {
    let mut attempts: u32 = 0;
    let mut seen_epoch = inner.hotkey_registry.signal.current_epoch();

    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }

        let mask = inner.hotkey_registry.enabled_mask.load(Ordering::SeqCst);
        let prefs = inner.prefs.get();
        let mut pending = Vec::new();
        let mut sync_modifier_shortcuts = false;

        // 1. QA hotkey
        if (mask & HOTKEY_MASK_QA) == 0 {
            take_qa_hotkey_on_main_thread(&inner);
        } else {
            match prefs.qa_hotkey.clone() {
                None => {
                    take_qa_hotkey_on_main_thread(&inner);
                }
                Some(binding) if crate::shortcut_binding::legacy_modifier_trigger(&binding).is_some() => {
                    take_qa_hotkey_on_main_thread(&inner);
                    sync_modifier_shortcuts = true;
                }
                Some(binding) => {
                    if inner.qa_hotkey.lock().is_none() {
                        pending.push(PendingMainThreadInstall::Qa(binding));
                    }
                }
            }
        }

        // 2. Assistant hotkey
        if (mask & HOTKEY_MASK_ASSISTANT) == 0 {
            take_assistant_hotkey_on_main_thread(&inner);
        } else {
            match prefs.assistant_hotkey.clone() {
                None => take_assistant_hotkey_on_main_thread(&inner),
                Some(binding) if is_modifier_only_shortcut(&binding) || is_unconfigured_shortcut(&binding) => {
                    take_assistant_hotkey_on_main_thread(&inner);
                }
                Some(binding) => {
                    if inner.assistant_hotkey.lock().is_none() {
                        pending.push(PendingMainThreadInstall::Assistant(binding));
                    }
                }
            }
        }

        // 3. Custom dictation combo hotkey
        if (mask & HOTKEY_MASK_COMBO) == 0 {
            take_combo_hotkey_on_main_thread(&inner);
        } else if crate::shortcut_binding::legacy_modifier_trigger(&prefs.dictation_hotkey).is_some()
            || is_unconfigured_shortcut(&prefs.dictation_hotkey)
        {
            take_combo_hotkey_on_main_thread(&inner);
        } else if inner.combo_hotkey.lock().is_none() {
            pending.push(PendingMainThreadInstall::Combo(prefs.dictation_hotkey.clone()));
        }

        // 4. Translation hotkey
        if (mask & HOTKEY_MASK_TRANSLATION) == 0 {
            take_translation_hotkey_on_main_thread(&inner);
        } else if is_builtin_translation_shift(&prefs.translation_hotkey)
            || crate::shortcut_binding::legacy_modifier_trigger(&prefs.translation_hotkey).is_some()
            || is_unconfigured_shortcut(&prefs.translation_hotkey)
        {
            take_translation_hotkey_on_main_thread(&inner);
            sync_modifier_shortcuts = true;
        } else if inner.translation_hotkey.lock().is_none() {
            pending.push(PendingMainThreadInstall::Translation(
                prefs.translation_hotkey.clone(),
            ));
        }

        if sync_modifier_shortcuts {
            if let Some(monitor) = inner.hotkey.lock().as_ref() {
                let (qa_trigger, translation_trigger) = modifier_shortcut_triggers(&inner);
                monitor.update_modifier_shortcuts(qa_trigger, translation_trigger);
            }
        }

        // 5. All 16 action hotkeys
        for kind in ALL_ACTION_HOTKEY_KINDS {
            let bit = action_hotkey_mask(kind);
            if (mask & bit) == 0 {
                take_action_hotkey_on_main_thread(&inner, kind);
                continue;
            }
            let binding = action_hotkey_binding_from_prefs(&prefs, kind);
            if is_modifier_only_shortcut(&binding) || is_unconfigured_shortcut(&binding) {
                take_action_hotkey_on_main_thread(&inner, kind);
                continue;
            }
            if action_hotkey_slot(&inner, kind).lock().is_none() {
                pending.push(PendingMainThreadInstall::Action(kind, binding));
            }
        }

        if pending.is_empty() {
            attempts = 0;
            // 所有已启用且配置有效的快捷键均已就绪：进入 Condvar 零唤醒休眠，直到配置变更或退出。
            inner.hotkey_registry.signal.wait(&mut seen_epoch, None);
            continue;
        }

        let Some(app) = inner.app.lock().clone() else {
            inner
                .hotkey_registry
                .signal
                .wait(&mut seen_epoch, Some(Duration::from_millis(500)));
            continue;
        };

        let (done_tx, done_rx) = mpsc::sync_channel::<usize>(1);
        let inner_for_main = Arc::clone(&inner);
        let attempt_num = attempts + 1;
        let _ = app.run_on_main_thread(move || {
            let mut failures = 0usize;
            for item in pending {
                match item {
                    PendingMainThreadInstall::Qa(binding) => {
                        if inner_for_main.qa_hotkey.lock().is_some() {
                            continue;
                        }
                        let (tx, rx) = mpsc::channel::<QaHotkeyEvent>();
                        match QaHotkeyMonitor::start(binding, tx) {
                            Ok(monitor) => {
                                *inner_for_main.qa_hotkey.lock() = Some(monitor);
                                log::info!(
                                    "[coord] QA hotkey listener installed on main thread (attempt #{attempt_num})"
                                );
                                let bridge_inner = Arc::clone(&inner_for_main);
                                std::thread::Builder::new()
                                    .name("openless-qa-hotkey-bridge".into())
                                    .spawn(move || qa_hotkey_bridge_loop(bridge_inner, rx))
                                    .ok();
                            }
                            Err(e) => {
                                failures += 1;
                                if attempt_num <= 3 || attempt_num % 10 == 0 {
                                    log::warn!(
                                        "[coord] QA hotkey 第 {attempt_num} 次注册失败: {e}; 3s 后重试"
                                    );
                                }
                            }
                        }
                    }
                    PendingMainThreadInstall::Assistant(binding) => {
                        if inner_for_main.assistant_hotkey.lock().is_some() {
                            continue;
                        }
                        let (tx, rx) = mpsc::channel::<AssistantHotkeyEvent>();
                        match AssistantHotkeyMonitor::start(binding, tx) {
                            Ok(monitor) => {
                                *inner_for_main.assistant_hotkey.lock() = Some(monitor);
                                log::info!(
                                    "[coord] assistant hotkey listener installed on main thread (attempt #{attempt_num})"
                                );
                                let bridge_inner = Arc::clone(&inner_for_main);
                                std::thread::Builder::new()
                                    .name("openless-assistant-hotkey-bridge".into())
                                    .spawn(move || assistant_hotkey_bridge_loop(bridge_inner, rx))
                                    .ok();
                            }
                            Err(e) => {
                                failures += 1;
                                if attempt_num <= 3 || attempt_num % 10 == 0 {
                                    log::warn!(
                                        "[coord] assistant hotkey 第 {attempt_num} 次注册失败: {e}; 3s 后重试"
                                    );
                                }
                            }
                        }
                    }
                    PendingMainThreadInstall::Combo(binding) => {
                        if inner_for_main.combo_hotkey.lock().is_some() {
                            continue;
                        }
                        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
                        match ComboHotkeyMonitor::start(binding, tx) {
                            Ok(monitor) => {
                                *inner_for_main.combo_hotkey.lock() = Some(monitor);
                                log::info!(
                                    "[coord] combo hotkey listener installed on main thread (attempt #{attempt_num})"
                                );
                                let bridge_inner = Arc::clone(&inner_for_main);
                                std::thread::Builder::new()
                                    .name("openless-combo-hotkey-bridge".into())
                                    .spawn(move || combo_hotkey_bridge_loop(bridge_inner, rx))
                                    .ok();
                            }
                            Err(e) => {
                                failures += 1;
                                if attempt_num <= 3 || attempt_num % 10 == 0 {
                                    log::warn!(
                                        "[coord] combo hotkey 第 {attempt_num} 次注册失败: {e}; 3s 后重试"
                                    );
                                }
                            }
                        }
                    }
                    PendingMainThreadInstall::Translation(binding) => {
                        if inner_for_main.translation_hotkey.lock().is_some() {
                            continue;
                        }
                        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
                        match ComboHotkeyMonitor::start(binding, tx) {
                            Ok(monitor) => {
                                *inner_for_main.translation_hotkey.lock() = Some(monitor);
                                let bridge_inner = Arc::clone(&inner_for_main);
                                std::thread::Builder::new()
                                    .name("openless-translation-hotkey-bridge".into())
                                    .spawn(move || translation_hotkey_bridge_loop(bridge_inner, rx))
                                    .ok();
                            }
                            Err(e) => {
                                failures += 1;
                                if attempt_num <= 3 || attempt_num % 10 == 0 {
                                    log::warn!(
                                        "[coord] translation hotkey 第 {attempt_num} 次注册失败: {e}; 3s 后重试"
                                    );
                                }
                            }
                        }
                    }
                    PendingMainThreadInstall::Action(kind, binding) => {
                        if action_hotkey_slot(&inner_for_main, kind).lock().is_some() {
                            continue;
                        }
                        let (tx, rx) = mpsc::channel::<ComboHotkeyEvent>();
                        match ComboHotkeyMonitor::start(binding, tx) {
                            Ok(monitor) => {
                                *action_hotkey_slot(&inner_for_main, kind).lock() = Some(monitor);
                                log::info!(
                                    "[coord] action hotkey {kind:?} listener installed (attempt #{attempt_num})"
                                );
                                let bridge_inner = Arc::clone(&inner_for_main);
                                std::thread::Builder::new()
                                    .name(action_hotkey_bridge_thread_name(kind).into())
                                    .spawn(move || action_hotkey_bridge_loop(bridge_inner, rx, kind))
                                    .ok();
                            }
                            Err(e) => {
                                failures += 1;
                                if attempt_num <= 3 || attempt_num % 10 == 0 {
                                    log::warn!(
                                        "[coord] action hotkey {kind:?} 第 {attempt_num} 次注册失败: {e}; 3s 后重试"
                                    );
                                }
                            }
                        }
                    }
                }
            }
            let _ = done_tx.send(failures);
        });

        match done_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(0) => {
                attempts = 0;
            }
            Ok(_) => {
                attempts += 1;
                inner
                    .hotkey_registry
                    .signal
                    .wait(&mut seen_epoch, Some(Duration::from_secs(3)));
            }
            Err(_) => {
                attempts += 1;
                if attempts <= 3 || attempts % 10 == 0 {
                    log::warn!(
                        "[coord] hotkey registry 第 {attempts} 次批量注册超时（主线程未回执）；3s 后重试"
                    );
                }
                inner
                    .hotkey_registry
                    .signal
                    .wait(&mut seen_epoch, Some(Duration::from_secs(3)));
            }
        }
    }
}

// ─────────────────────────── event bridges & helpers ───────────────────────────

pub(super) fn qa_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<QaHotkeyEvent>) {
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

pub(super) fn assistant_hotkey_bridge_loop(
    inner: Arc<Inner>,
    rx: mpsc::Receiver<AssistantHotkeyEvent>,
) {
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

pub(super) fn combo_hotkey_bridge_loop(inner: Arc<Inner>, rx: mpsc::Receiver<ComboHotkeyEvent>) {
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

pub(super) fn update_translation_hotkey_on_main_thread(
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

pub(super) fn translation_hotkey_bridge_loop(
    inner: Arc<Inner>,
    rx: mpsc::Receiver<ComboHotkeyEvent>,
) {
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

pub(super) fn action_hotkey_bridge_loop(
    inner: Arc<Inner>,
    rx: mpsc::Receiver<ComboHotkeyEvent>,
    kind: ActionHotkeyKind,
) {
    while let Ok(evt) = rx.recv() {
        if inner.shortcut_recording_active.load(Ordering::SeqCst) {
            continue;
        }
        match evt {
            ComboHotkeyEvent::Pressed => handle_action_hotkey_pressed(&inner, kind),
            ComboHotkeyEvent::Released => handle_action_hotkey_released(&inner, kind),
        }
    }
}

pub(super) fn install_pending_snippet_hotkeys(inner: &Arc<Inner>, id: String) {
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

pub(super) fn clear_pending_snippet_hotkeys(inner: &Arc<Inner>) {
    let has_any = pending_snippet_hotkey_slot(inner, PendingSnippetHotkeyAction::Confirm)
        .lock()
        .is_some()
        || pending_snippet_hotkey_slot(inner, PendingSnippetHotkeyAction::Dismiss)
            .lock()
            .is_some();
    if !has_any {
        return;
    }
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

pub(super) fn emit_snippet_confirmation_resolved(inner: &Arc<Inner>, id: &str, status: &str) {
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

pub(super) fn take_qa_hotkey_on_main_thread(inner: &Arc<Inner>) {
    if inner.qa_hotkey.lock().is_none() {
        return;
    }
    let app = inner.app.lock().clone();
    if let Some(app) = app {
        let inner = Arc::clone(inner);
        let _ = app.run_on_main_thread(move || {
            inner.qa_hotkey.lock().take();
        });
    } else {
        inner.qa_hotkey.lock().take();
    }
}

pub(super) fn take_combo_hotkey_on_main_thread(inner: &Arc<Inner>) {
    if inner.combo_hotkey.lock().is_none() {
        return;
    }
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

pub(super) fn take_translation_hotkey_on_main_thread(inner: &Arc<Inner>) {
    if inner.translation_hotkey.lock().is_none() {
        return;
    }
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

pub(super) fn take_assistant_hotkey_on_main_thread(inner: &Arc<Inner>) {
    if inner.assistant_hotkey.lock().is_none() {
        return;
    }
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

pub(super) fn take_action_hotkey_on_main_thread(inner: &Arc<Inner>, kind: ActionHotkeyKind) {
    if action_hotkey_slot(inner, kind).lock().is_none() {
        return;
    }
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

pub(super) fn action_hotkey_slot(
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
        ActionHotkeyKind::AiCommand => &inner.ai_command_hotkey,
        ActionHotkeyKind::ReadAloud => &inner.read_aloud_hotkey,
        ActionHotkeyKind::ScreenshotArea => &inner.screenshot_area_hotkey,
        ActionHotkeyKind::ScreenshotFull => &inner.screenshot_full_hotkey,
    }
}

fn action_hotkey_binding_from_prefs(
    prefs: &crate::types::UserPreferences,
    kind: ActionHotkeyKind,
) -> crate::types::ShortcutBinding {
    match kind {
        ActionHotkeyKind::SwitchStyle => prefs.switch_style_hotkey.clone(),
        ActionHotkeyKind::OpenApp => prefs.open_app_hotkey.clone(),
        ActionHotkeyKind::SceneRecognition => prefs.scene_recognition_hotkey.clone(),
        ActionHotkeyKind::OutputLengthLevel(level) => prefs
            .output_length_level_hotkeys
            .get(output_length_level_index(level))
            .cloned()
            .unwrap_or_else(|| crate::types::ShortcutBinding {
                primary: String::new(),
                modifiers: Vec::new(),
            }),
        ActionHotkeyKind::PasteLastResult => prefs.paste_last_result_hotkey.clone(),
        ActionHotkeyKind::AcceptSceneSuggestion => prefs.accept_scene_suggestion_hotkey.clone(),
        ActionHotkeyKind::RawMode => prefs.raw_mode_hotkey.clone(),
        ActionHotkeyKind::AiCommand => prefs.ai_command_hotkey.clone(),
        ActionHotkeyKind::ReadAloud => prefs.read_aloud_hotkey.clone(),
        ActionHotkeyKind::ScreenshotArea => prefs.screenshot_area_hotkey.clone(),
        ActionHotkeyKind::ScreenshotFull => prefs.screenshot_full_hotkey.clone(),
    }
}

pub(super) fn action_hotkey_binding(
    inner: &Arc<Inner>,
    kind: ActionHotkeyKind,
) -> crate::types::ShortcutBinding {
    let prefs = inner.prefs.get();
    action_hotkey_binding_from_prefs(&prefs, kind)
}

pub(super) fn is_modifier_only_shortcut(binding: &crate::types::ShortcutBinding) -> bool {
    binding.modifiers.is_empty()
        && (binding.primary.eq_ignore_ascii_case("shift")
            || crate::shortcut_binding::legacy_modifier_trigger(binding).is_some())
}

pub(super) fn is_unconfigured_shortcut(binding: &crate::types::ShortcutBinding) -> bool {
    binding.primary.trim().is_empty()
}

pub(super) fn action_hotkey_bridge_thread_name(kind: ActionHotkeyKind) -> &'static str {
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
        ActionHotkeyKind::AiCommand => "openless-ai-command-hotkey-bridge",
        ActionHotkeyKind::ReadAloud => "openless-read-aloud-hotkey-bridge",
        ActionHotkeyKind::ScreenshotArea => "openless-shot-area-hotkey-bridge",
        ActionHotkeyKind::ScreenshotFull => "openless-shot-full-hotkey-bridge",
    }
}

pub(super) fn output_length_level_index(level: u8) -> usize {
    level.clamp(1, 7) as usize - 1
}

pub(super) fn empty_output_length_level_hotkey_slots() -> Vec<Mutex<Option<ComboHotkeyMonitor>>> {
    (0..7).map(|_| Mutex::new(None)).collect()
}

pub(super) fn is_builtin_translation_shift(binding: &crate::types::ShortcutBinding) -> bool {
    binding.modifiers.is_empty() && binding.primary.eq_ignore_ascii_case("shift")
}

pub(super) fn modifier_shortcut_triggers(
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::Instant;

    #[test]
    fn all_hotkey_masks_are_distinct_single_bits() {
        let mut seen = HashSet::new();
        for bit in [
            HOTKEY_MASK_QA,
            HOTKEY_MASK_COMBO,
            HOTKEY_MASK_TRANSLATION,
            HOTKEY_MASK_ASSISTANT,
        ] {
            assert_eq!(bit.count_ones(), 1);
            assert!(seen.insert(bit));
        }
        for kind in ALL_ACTION_HOTKEY_KINDS {
            let bit = action_hotkey_mask(kind);
            assert_eq!(bit.count_ones(), 1);
            assert!(seen.insert(bit), "duplicate bitmask for {kind:?}");
        }
        assert_eq!(seen.len(), 21);
    }

    #[test]
    fn hotkey_signal_consumes_pre_notified_epoch_without_blocking() {
        let signal = HotkeySupervisorSignal::default();
        let mut seen = signal.current_epoch();
        signal.notify_all();

        let started = Instant::now();
        signal.wait(&mut seen, None);
        assert!(started.elapsed() < Duration::from_millis(50));
        assert_eq!(seen, signal.current_epoch());
    }

    #[test]
    fn hotkey_signal_wakes_parked_waiter_immediately() {
        let signal = Arc::new(HotkeySupervisorSignal::default());
        let waiter_signal = Arc::clone(&signal);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);

        let handle = std::thread::spawn(move || {
            let mut seen = waiter_signal.current_epoch();
            let _ = ready_tx.send(());
            let started = Instant::now();
            waiter_signal.wait(&mut seen, None);
            started.elapsed()
        });

        ready_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        signal.notify_all();

        let elapsed = handle.join().unwrap();
        assert!(elapsed < Duration::from_millis(250));
    }
}
