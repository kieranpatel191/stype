//! Cross-platform text insertion at the current cursor position.
//!
//! Strategy:
//! 1. Always copy the text to the clipboard first (so the user can manually
//!    `Cmd+V` / `Ctrl+V` if simulation fails).
//! 2. On macOS, simulate Cmd+V via raw `CGEventPost` FFI — **不能用 enigo**：
//!    enigo 在 macOS 上的 keycode_to_string 会同步调 `TSMGetInputSourceProperty`，
//!    macOS 14+ 强制断言主线程，从 tokio worker 线程调就 SIGTRAP（已踩坑）。
//!    Swift 原版 `TextInserter.simulatePaste()` 用的就是 CGEventCreateKeyboardEvent
//!    → CGEventPost，跟我们这里完全同源。
//! 3. 其他平台 (Windows/Linux) 仍用 enigo。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use once_cell::sync::Lazy;
use parking_lot::Mutex;

use crate::types::{InsertStatus, PasteShortcut};

#[cfg(target_os = "macos")]
const MACOS_CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(450);

#[cfg(target_os = "windows")]
const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(750);

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(750);

pub struct TextInserter;

impl TextInserter {
    pub fn new() -> Self {
        Self
    }

    /// Insert `text` at the current cursor position on Windows/Linux via clipboard + synthetic paste.
    /// `restore_clipboard_after_paste` 决定模拟粘贴之后是否异步恢复用户原剪贴板
    /// （macOS 的同名分支同样支持多类型 NSPasteboard 快照恢复）。详见 issue #111。
    /// `paste_shortcut` 决定 Windows/Linux 上模拟按下的粘贴快捷键。详见 issue #360：
    /// kitty/alacritty 等终端只接受 Ctrl+Shift+V，硬编码 Ctrl+V 会被吞掉。
    #[cfg(not(target_os = "macos"))]
    pub fn insert(
        &self,
        text: &str,
        restore_clipboard_after_paste: bool,
        paste_shortcut: PasteShortcut,
    ) -> InsertStatus {
        if text.is_empty() {
            return InsertStatus::CopiedFallback;
        }
        insert_with_clipboard_restore(text, restore_clipboard_after_paste, paste_shortcut)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn insert_via_clipboard_fallback(
        &self,
        text: &str,
        restore_clipboard_after_paste: bool,
        paste_shortcut: PasteShortcut,
    ) -> InsertStatus {
        self.insert(text, restore_clipboard_after_paste, paste_shortcut)
    }

    #[cfg(target_os = "windows")]
    pub fn insert_via_unicode_keystrokes(&self, text: &str) -> InsertStatus {
        if text.is_empty() {
            return InsertStatus::CopiedFallback;
        }
        match windows_unicode::send_text(text) {
            Ok(()) => InsertStatus::Inserted,
            Err(err) => {
                log::warn!("[insertion] Unicode SendInput failed: {err}");
                InsertStatus::CopiedFallback
            }
        }
    }

    /// Insert `text` at the current cursor position on macOS via clipboard + CGEvent Cmd+V.
    /// When `restore_clipboard_after_paste` is enabled and `simulate_paste()` succeeds, the
    /// user's prior NSPasteboard items (images, RTF, file URLs, plain text) are snapshotted
    /// beforehand and restored asynchronously if `changeCount` indicates no intervening copy.
    #[cfg(target_os = "macos")]
    pub fn insert(
        &self,
        text: &str,
        restore_clipboard_after_paste: bool,
        paste_shortcut: PasteShortcut,
    ) -> InsertStatus {
        self.insert_macos_with_ax_preference(
            text,
            restore_clipboard_after_paste,
            false,
            None,
            paste_shortcut,
        )
    }

    /// Insert `text` on macOS, optionally attempting verified native Cocoa `AXSelectedText`
    /// direct write first (`< 2ms`, zero clipboard touch) and falling back seamlessly to
    /// `NSPasteboard snapshot + Cmd+V + lossless restore` whenever the target is Electron/Web
    /// or fails read-after-write verification.
    #[cfg(target_os = "macos")]
    pub fn insert_macos_with_ax_preference(
        &self,
        text: &str,
        restore_clipboard_after_paste: bool,
        prefer_ax_direct: bool,
        front_app_bundle_id: Option<&str>,
        _paste_shortcut: PasteShortcut,
    ) -> InsertStatus {
        if text.is_empty() {
            return InsertStatus::CopiedFallback;
        }
        // Safe Harbor: if user is on Finder / Desktop with no active text field (e.g. clicked desktop wallpaper),
        // do not fire a blind Cmd+V (which could paste a file or beep); preserve in clipboard cleanly.
        if front_app_bundle_id == Some("com.apple.finder")
            && !macos_ax_direct::is_focused_element_text_input()
        {
            log::info!(
                "[insertion] Finder/Desktop has no focused text input; routing to safe clipboard fallback"
            );
            return self.copy_fallback(text);
        }
        if prefer_ax_direct
            && is_safe_native_cocoa_bundle(front_app_bundle_id)
            && macos_ax_direct::try_verified_selected_text_insert(text)
        {
            log::info!(
                "[insertion] macOS native AX direct write verified OK (chars={}, bundle={:?})",
                text.chars().count(),
                front_app_bundle_id
            );
            return InsertStatus::Inserted;
        }
        let pre_snapshot = if restore_clipboard_after_paste {
            macos_pasteboard::snapshot_general_pasteboard()
        } else {
            None
        };
        if !copy_to_clipboard(text) {
            return InsertStatus::Failed;
        }
        let written_change_count = macos_pasteboard::general_pasteboard_change_count();
        let paste_result = simulate_paste();
        let status = macos_insert_status_after_paste(paste_result.clone());
        if paste_result.is_ok() && restore_clipboard_after_paste {
            if let (Some(snapshot), Some(expected_change_count)) =
                (pre_snapshot, written_change_count)
            {
                schedule_macos_clipboard_restore(snapshot, expected_change_count);
            }
        }
        status
    }

    /// Copy text without attempting a synthetic paste. Used when the platform cannot
    /// prove the original input target is active enough to safely receive Ctrl/Cmd+V.
    pub fn copy_fallback(&self, text: &str) -> InsertStatus {
        if text.is_empty() {
            return InsertStatus::CopiedFallback;
        }
        if copy_to_clipboard(text) {
            InsertStatus::CopiedFallback
        } else {
            InsertStatus::Failed
        }
    }

    pub fn simulate_return_key(&self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            macos::post_return_key()
        }
        #[cfg(not(target_os = "macos"))]
        {
            use enigo::{Direction, Enigo, Key, Keyboard, Settings};
            let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
            enigo
                .key(Key::Return, Direction::Click)
                .map_err(|e| e.to_string())
        }
    }

    pub fn simulate_undo_shortcut(&self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            macos::post_cmd_z()
        }
        #[cfg(not(target_os = "macos"))]
        {
            use enigo::{Direction, Enigo, Key, Keyboard, Settings};
            let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
            enigo
                .key(Key::Control, Direction::Press)
                .map_err(|e| e.to_string())?;
            let click_res = enigo
                .key(Key::Unicode('z'), Direction::Click)
                .map_err(|e| e.to_string());
            let _ = enigo.key(Key::Control, Direction::Release);
            click_res
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn is_safe_native_cocoa_bundle(bundle_id: Option<&str>) -> bool {
    let Some(raw) = bundle_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let b = raw.to_ascii_lowercase();
    // Exclude browsers, Electron/Chromium/CEF shells, Java/JetBrains, and terminals where
    // AXSelectedText either mutates URL bars or bypasses web/PTY input event loops.
    const EXCLUDED_FRAGMENTS: &[&str] = &[
        "chrome",
        "safari",
        "firefox",
        "browser",
        "edgemac",
        "brave",
        "electron",
        "vscode",
        "todesktop",
        "cursor",
        "windsurf",
        "zed",
        "jetbrains",
        "slack",
        "discord",
        "lark",
        "feishu",
        "xinwechat",
        "wechat",
        "qq",
        "notion",
        "obsidian",
        "figma",
        "linear",
        "terminal",
        "iterm",
        "warp",
        "ghostty",
        "alacritty",
        "wezterm",
    ];
    if EXCLUDED_FRAGMENTS.iter().any(|frag| b.contains(frag)) {
        return false;
    }
    b.starts_with("com.apple.")
        || b.starts_with("com.coteditor.")
        || b.starts_with("com.barebones.")
        || b.starts_with("abnerworks.typora")
}

#[cfg(target_os = "macos")]
mod macos_ax_direct {
    use std::ffi::{c_void, CStr, CString};
    use std::os::raw::c_char;

    #[repr(C)]
    struct OpaqueAxRef(c_void);
    type AxUiElementRef = *mut OpaqueAxRef;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type AxError = i32;

    const AX_ERROR_SUCCESS: AxError = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const MAX_VERIFY_CHARS: isize = 32_768;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AxUiElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AxError;
        fn AXUIElementIsAttributeSettable(
            element: AxUiElementRef,
            attribute: CFStringRef,
            settable: *mut bool,
        ) -> AxError;
        fn AXUIElementSetAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: CFTypeRef,
        ) -> AxError;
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

    unsafe fn cf_str_from_bytes(cstr_bytes: &[u8]) -> Option<CfGuard> {
        let ptr = CFStringCreateWithCString(
            std::ptr::null(),
            cstr_bytes.as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ptr.is_null() {
            None
        } else {
            Some(CfGuard(ptr))
        }
    }

    unsafe fn cf_to_string(cf: CFTypeRef) -> Option<String> {
        if cf.is_null() || CFGetTypeID(cf) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(cf);
        if len < 0 || len > MAX_VERIFY_CHARS {
            return None;
        }
        if len == 0 {
            return Some(String::new());
        }
        let max_bytes = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        if max_bytes <= 1 {
            return None;
        }
        let mut buf = vec![0 as c_char; max_bytes as usize];
        if !CFStringGetCString(cf, buf.as_mut_ptr(), max_bytes, K_CF_STRING_ENCODING_UTF8) {
            return None;
        }
        CStr::from_ptr(buf.as_ptr()).to_str().ok().map(|s| s.to_string())
    }

    unsafe fn read_string_attr(el: AxUiElementRef, attr_cstr: &[u8]) -> Option<String> {
        let attr = cf_str_from_bytes(attr_cstr)?;
        let mut val: CFTypeRef = std::ptr::null();
        if AXUIElementCopyAttributeValue(el, attr.0, &mut val) != AX_ERROR_SUCCESS || val.is_null() {
            return None;
        }
        let _guard = CfGuard(val);
        cf_to_string(val)
    }

    pub fn try_verified_selected_text_insert(text: &str) -> bool {
        let Ok(c_text) = CString::new(text) else {
            return false;
        };
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() {
                return false;
            }
            let _sys_guard = CfGuard(sys as CFTypeRef);

            let Some(attr_focused) = cf_str_from_bytes(b"AXFocusedUIElement\0") else {
                return false;
            };
            let mut focused_ref: CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(sys, attr_focused.0, &mut focused_ref)
                != AX_ERROR_SUCCESS
                || focused_ref.is_null()
            {
                return false;
            }
            let _focused_guard = CfGuard(focused_ref);
            let focused = focused_ref as AxUiElementRef;

            let Some(role) = read_string_attr(focused, b"AXRole\0") else {
                return false;
            };
            if role.contains("Secure")
                || !matches!(role.as_str(), "AXTextArea" | "AXTextField" | "AXComboBox")
            {
                return false;
            }

            let Some(attr_selected) = cf_str_from_bytes(b"AXSelectedText\0") else {
                return false;
            };
            let mut settable = false;
            if AXUIElementIsAttributeSettable(focused, attr_selected.0, &mut settable)
                != AX_ERROR_SUCCESS
                || !settable
            {
                return false;
            }

            let Some(before_val) = read_string_attr(focused, b"AXValue\0") else {
                return false;
            };
            let Some(cf_payload) = cf_str_from_bytes(c_text.as_bytes_with_nul()) else {
                return false;
            };
            if AXUIElementSetAttributeValue(focused, attr_selected.0, cf_payload.0)
                != AX_ERROR_SUCCESS
            {
                return false;
            }
            let Some(after_val) = read_string_attr(focused, b"AXValue\0") else {
                return false;
            };
            after_val != before_val && after_val.contains(text)
        }
    }

    pub fn is_focused_element_text_input() -> bool {
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() {
                return false;
            }
            let _sys_guard = CfGuard(sys as CFTypeRef);
            let Some(attr_focused) = cf_str_from_bytes(b"AXFocusedUIElement\0") else {
                return false;
            };
            let mut focused_ref: CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(sys, attr_focused.0, &mut focused_ref)
                != AX_ERROR_SUCCESS
                || focused_ref.is_null()
            {
                return false;
            }
            let _focused_guard = CfGuard(focused_ref);
            let focused = focused_ref as AxUiElementRef;
            let Some(role) = read_string_attr(focused, b"AXRole\0") else {
                return false;
            };
            matches!(
                role.as_str(),
                "AXTextArea" | "AXTextField" | "AXComboBox" | "AXSearchField" | "AXWebArea"
            )
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_insert_status_after_paste(result: Result<(), String>) -> InsertStatus {
    match result {
        Ok(()) => insertion_success_status(),
        Err(err) => {
            log::warn!("[insertion] simulated paste failed: {}", err);
            InsertStatus::CopiedFallback
        }
    }
}

impl Default for TextInserter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
struct ClipboardRestorePlan {
    inserted_text: String,
    previous_text: Option<String>,
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug, Clone)]
struct PendingClipboardRestore {
    latest_restore_id: u64,
    original_text: Option<String>,
}

#[cfg(not(target_os = "macos"))]
static NEXT_CLIPBOARD_RESTORE_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(not(target_os = "macos"))]
static PENDING_CLIPBOARD_RESTORE: Lazy<Mutex<Option<PendingClipboardRestore>>> =
    Lazy::new(|| Mutex::new(None));

fn copy_to_clipboard(text: &str) -> bool {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(err) => {
            log::error!("[insertion] clipboard init failed: {}", err);
            return false;
        }
    };
    if let Err(err) = clipboard.set_text(text.to_string()) {
        log::error!("[insertion] clipboard set_text failed: {}", err);
        return false;
    }
    true
}

#[cfg(not(target_os = "macos"))]
fn copy_to_clipboard_with_restore_plan(text: &str) -> Result<ClipboardRestorePlan, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let previous_text = match clipboard.get_text() {
        Ok(existing) => Some(existing),
        Err(err) => {
            log::warn!(
                "[insertion] clipboard get_text failed before overwrite: {}",
                err
            );
            None
        }
    };
    clipboard
        .set_text(text.to_string())
        .map_err(|e| e.to_string())?;
    Ok(ClipboardRestorePlan {
        inserted_text: text.to_string(),
        previous_text,
    })
}

#[cfg(not(target_os = "macos"))]
fn insert_with_clipboard_restore(
    text: &str,
    restore_clipboard_after_paste: bool,
    paste_shortcut: PasteShortcut,
) -> InsertStatus {
    let restore_plan = match copy_to_clipboard_with_restore_plan(text) {
        Ok(plan) => plan,
        Err(err) => {
            log::error!("[insertion] clipboard write failed: {}", err);
            return InsertStatus::Failed;
        }
    };

    if let Err(err) = simulate_paste(paste_shortcut) {
        log::warn!("[insertion] simulated paste failed: {}", err);
        return InsertStatus::CopiedFallback;
    }

    if restore_clipboard_after_paste {
        schedule_clipboard_restore(restore_plan);
    }
    // 关掉 → 听写文本留在剪贴板里，simulate_paste 没真正落地时用户能手动 Ctrl+V 找回。
    insertion_success_status()
}

#[cfg(not(target_os = "macos"))]
fn schedule_clipboard_restore(plan: ClipboardRestorePlan) {
    let (restore_id, original_text) =
        remember_pending_clipboard_restore(plan.previous_text.clone());
    std::thread::spawn(move || {
        restore_clipboard_after_delay(plan, original_text, restore_id, CLIPBOARD_RESTORE_DELAY)
    });
}

#[cfg(not(target_os = "macos"))]
fn remember_pending_clipboard_restore(previous_text: Option<String>) -> (u64, Option<String>) {
    let restore_id = NEXT_CLIPBOARD_RESTORE_ID.fetch_add(1, Ordering::SeqCst);
    let original_text = {
        let mut pending = PENDING_CLIPBOARD_RESTORE.lock();
        let original = pending
            .as_ref()
            .map(|batch| batch.original_text.clone())
            .unwrap_or(previous_text);
        *pending = Some(PendingClipboardRestore {
            latest_restore_id: restore_id,
            original_text: original.clone(),
        });
        original
    };
    (restore_id, original_text)
}

#[cfg(not(target_os = "macos"))]
fn restore_clipboard_after_delay(
    plan: ClipboardRestorePlan,
    original_text: Option<String>,
    restore_id: u64,
    delay: Duration,
) {
    std::thread::sleep(delay);

    if !is_latest_clipboard_restore(restore_id) {
        return;
    }

    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(err) => {
            log::warn!(
                "[insertion] clipboard re-open failed during restore: {}",
                err
            );
            clear_pending_clipboard_restore(restore_id);
            return;
        }
    };

    let current_text = match clipboard.get_text() {
        Ok(current) => Some(current),
        Err(err) => {
            log::warn!(
                "[insertion] clipboard get_text failed during restore: {}",
                err
            );
            None
        }
    };

    if should_restore_clipboard(current_text.as_deref(), &plan.inserted_text) {
        if let Some(previous_text) = original_text {
            if let Err(err) = clipboard.set_text(previous_text) {
                log::warn!("[insertion] clipboard restore failed: {}", err);
            }
        }
    } else {
        log::info!(
            "[insertion] skip clipboard restore: latest clipboard no longer matches inserted text"
        );
    }

    clear_pending_clipboard_restore(restore_id);
}

#[cfg(not(target_os = "macos"))]
fn is_latest_clipboard_restore(restore_id: u64) -> bool {
    matches!(
        PENDING_CLIPBOARD_RESTORE.lock().as_ref(),
        Some(batch) if batch.latest_restore_id == restore_id
    )
}

#[cfg(not(target_os = "macos"))]
fn clear_pending_clipboard_restore(restore_id: u64) {
    let mut pending = PENDING_CLIPBOARD_RESTORE.lock();
    if matches!(pending.as_ref(), Some(batch) if batch.latest_restore_id == restore_id) {
        pending.take();
    }
}

#[cfg(not(target_os = "macos"))]
fn should_restore_clipboard(current_text: Option<&str>, inserted_text: &str) -> bool {
    matches!(current_text, Some(current) if current == inserted_text)
}

#[cfg(target_os = "macos")]
fn simulate_paste() -> Result<(), String> {
    if !matches!(
        crate::permissions::check_accessibility(),
        crate::permissions::PermissionStatus::Granted
    ) {
        return Err("accessibility permission is not granted".into());
    }
    macos::post_cmd_v()
}

/// 把用户配置的 PasteShortcut 拆成 `(modifiers, primary)`。modifier 顺序决定 enigo
/// 按下/释放顺序，跟物理键盘一致：先 Ctrl 再 Shift 再主键，释放反向。
#[cfg(not(target_os = "macos"))]
fn paste_keys(shortcut: PasteShortcut) -> (Vec<enigo::Key>, enigo::Key) {
    use enigo::Key;
    match shortcut {
        PasteShortcut::CtrlV => (vec![Key::Control], Key::Unicode('v')),
        PasteShortcut::CtrlShiftV => (vec![Key::Control, Key::Shift], Key::Unicode('v')),
        PasteShortcut::ShiftInsert => (vec![Key::Shift], Key::Insert),
    }
}

#[cfg(not(target_os = "macos"))]
fn simulate_paste(shortcut: PasteShortcut) -> Result<(), String> {
    use enigo::{Direction, Enigo, Keyboard, Settings};
    let (modifiers, primary) = paste_keys(shortcut);
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;

    // 跟原版 simulate_paste 保持同一行为：按下 modifier → 点击主键 → 反向释放 modifier。
    // 任何中途失败都尽量把已经按下的 modifier 反向释放回来，避免卡键。`pressed`
    // 记录已经成功按下的 modifier 数；用切片 `modifiers[..pressed]` 控制释放范围
    // —— 切片自带 DoubleEndedIterator，可以放心 `.rev()`。
    let mut pressed = 0usize;
    let mut first_err: Option<String> = None;

    for modifier in &modifiers {
        if let Err(e) = enigo.key(*modifier, Direction::Press) {
            first_err = Some(e.to_string());
            break;
        }
        pressed += 1;
    }

    if first_err.is_none() {
        if let Err(e) = enigo.key(primary, Direction::Click) {
            first_err = Some(e.to_string());
        }
    }

    for modifier in modifiers[..pressed].iter().rev() {
        if let Err(e) = enigo.key(*modifier, Direction::Release) {
            if first_err.is_none() {
                first_err = Some(e.to_string());
            }
        }
    }

    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(target_os = "macos")]
fn insertion_success_status() -> InsertStatus {
    InsertStatus::Inserted
}

#[cfg(not(target_os = "macos"))]
fn insertion_success_status() -> InsertStatus {
    // Windows/Linux 的 Ctrl+V 只能证明粘贴快捷键已发送，不能证明目标控件已接收。
    InsertStatus::PasteSent
}

#[cfg(target_os = "windows")]
mod windows_unicode {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY,
    };

    pub fn send_text(text: &str) -> Result<(), String> {
        for unit in text.encode_utf16() {
            send_utf16_unit(unit, false)?;
            send_utf16_unit(unit, true)?;
        }
        Ok(())
    }

    fn send_utf16_unit(unit: u16, key_up: bool) -> Result<(), String> {
        let flags = if key_up {
            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
        } else {
            KEYEVENTF_UNICODE
        };
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYBD_EVENT_FLAGS(flags.0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        if sent == 1 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }
}

// ─────────────────────────── macOS native CGEvent paste ───────────────────────────

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    #[repr(C)]
    struct OpaqueCGEvent(c_void);
    type CGEventRef = *mut OpaqueCGEvent;

    #[repr(C)]
    struct OpaqueCGEventSource(c_void);
    type CGEventSourceRef = *mut OpaqueCGEventSource;

    type CGEventTapLocation = u32;
    type CGEventSourceStateID = i32;
    type CGKeyCode = u16;
    type CGEventFlags = u64;

    const KCG_HID_EVENT_TAP: CGEventTapLocation = 0;
    const KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: CGEventSourceStateID = 1;
    const KCG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x00100000;
    /// Virtual keycode for "V" on US/ANSI layouts (kVK_ANSI_V).
    const KEY_V: CGKeyCode = 9;
    /// Virtual keycode for "Z" on US/ANSI layouts (kVK_ANSI_Z).
    const KEY_Z: CGKeyCode = 6;
    /// Virtual keycode for Return (kVK_Return = 0x24).
    const KEY_RETURN: CGKeyCode = 36;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: CGKeyCode,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
        fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// 与 Swift `TextInserter.simulatePaste()` 同源:
    ///   下 V + 加 Cmd flag → post → 上 V + 加 Cmd flag → post
    /// 全部走 C 层 CGEvent，不会触发 enigo 那条 TSM 主线程断言路径。
    pub fn post_cmd_v() -> Result<(), String> {
        unsafe {
            let source = CGEventSourceCreate(KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            // 即使 source 是空也能 post（Apple 文档允许 NULL source），所以不当致命错误。
            let down = CGEventCreateKeyboardEvent(source, KEY_V, true);
            let up = CGEventCreateKeyboardEvent(source, KEY_V, false);
            if down.is_null() || up.is_null() {
                if !source.is_null() {
                    CFRelease(source as *const c_void);
                }
                if !down.is_null() {
                    CFRelease(down as *const c_void);
                }
                if !up.is_null() {
                    CFRelease(up as *const c_void);
                }
                return Err("CGEventCreateKeyboardEvent returned null".into());
            }
            CGEventSetFlags(down, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventSetFlags(up, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(KCG_HID_EVENT_TAP, down);
            CGEventPost(KCG_HID_EVENT_TAP, up);

            CFRelease(down as *const c_void);
            CFRelease(up as *const c_void);
            if !source.is_null() {
                CFRelease(source as *const c_void);
            }
        }
        Ok(())
    }

    pub fn post_return_key() -> Result<(), String> {
        unsafe {
            let source = CGEventSourceCreate(KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            let down = CGEventCreateKeyboardEvent(source, KEY_RETURN, true);
            let up = CGEventCreateKeyboardEvent(source, KEY_RETURN, false);
            if down.is_null() || up.is_null() {
                if !source.is_null() {
                    CFRelease(source as *const c_void);
                }
                if !down.is_null() {
                    CFRelease(down as *const c_void);
                }
                if !up.is_null() {
                    CFRelease(up as *const c_void);
                }
                return Err("CGEventCreateKeyboardEvent(Return) returned null".into());
            }
            CGEventSetFlags(down, 0);
            CGEventSetFlags(up, 0);
            CGEventPost(KCG_HID_EVENT_TAP, down);
            CGEventPost(KCG_HID_EVENT_TAP, up);
            CFRelease(down as *const c_void);
            CFRelease(up as *const c_void);
            if !source.is_null() {
                CFRelease(source as *const c_void);
            }
        }
        Ok(())
    }

    pub fn post_cmd_z() -> Result<(), String> {
        unsafe {
            let source = CGEventSourceCreate(KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            let down = CGEventCreateKeyboardEvent(source, KEY_Z, true);
            let up = CGEventCreateKeyboardEvent(source, KEY_Z, false);
            if down.is_null() || up.is_null() {
                if !source.is_null() {
                    CFRelease(source as *const c_void);
                }
                if !down.is_null() {
                    CFRelease(down as *const c_void);
                }
                if !up.is_null() {
                    CFRelease(up as *const c_void);
                }
                return Err("CGEventCreateKeyboardEvent(Cmd+Z) returned null".into());
            }
            CGEventSetFlags(down, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventSetFlags(up, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(KCG_HID_EVENT_TAP, down);
            CGEventPost(KCG_HID_EVENT_TAP, up);
            CFRelease(down as *const c_void);
            CFRelease(up as *const c_void);
            if !source.is_null() {
                CFRelease(source as *const c_void);
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MacPasteboardItemSnapshot {
    representations: Vec<(String, Vec<u8>)>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MacPasteboardSnapshot {
    items: Vec<MacPasteboardItemSnapshot>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone)]
struct PendingMacClipboardRestore {
    latest_restore_id: u64,
    original_snapshot: MacPasteboardSnapshot,
}

#[cfg(target_os = "macos")]
static NEXT_MAC_CLIPBOARD_RESTORE_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(target_os = "macos")]
static PENDING_MAC_CLIPBOARD_RESTORE: Lazy<Mutex<Option<PendingMacClipboardRestore>>> =
    Lazy::new(|| Mutex::new(None));

#[cfg(target_os = "macos")]
fn remember_pending_macos_clipboard_restore(
    snapshot: MacPasteboardSnapshot,
) -> (u64, MacPasteboardSnapshot) {
    let restore_id = NEXT_MAC_CLIPBOARD_RESTORE_ID.fetch_add(1, Ordering::SeqCst);
    let original = {
        let mut pending = PENDING_MAC_CLIPBOARD_RESTORE.lock();
        let kept = pending
            .as_ref()
            .map(|batch| batch.original_snapshot.clone())
            .unwrap_or(snapshot);
        *pending = Some(PendingMacClipboardRestore {
            latest_restore_id: restore_id,
            original_snapshot: kept.clone(),
        });
        kept
    };
    (restore_id, original)
}

#[cfg(target_os = "macos")]
fn is_latest_macos_clipboard_restore(restore_id: u64) -> bool {
    matches!(
        PENDING_MAC_CLIPBOARD_RESTORE.lock().as_ref(),
        Some(batch) if batch.latest_restore_id == restore_id
    )
}

#[cfg(target_os = "macos")]
fn clear_pending_macos_clipboard_restore(restore_id: u64) {
    let mut pending = PENDING_MAC_CLIPBOARD_RESTORE.lock();
    if matches!(pending.as_ref(), Some(batch) if batch.latest_restore_id == restore_id) {
        pending.take();
    }
}

#[cfg(target_os = "macos")]
fn macos_should_restore_clipboard(
    current_change_count: Option<isize>,
    expected_change_count: isize,
) -> bool {
    current_change_count == Some(expected_change_count)
}

#[cfg(target_os = "macos")]
fn is_safe_pasteboard_uti(uti: &str) -> bool {
    let trimmed = uti.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with("com.apple.pasteboard.promised-")
        && !trimmed.starts_with("dyn.")
}

#[cfg(target_os = "macos")]
fn schedule_macos_clipboard_restore(
    snapshot: MacPasteboardSnapshot,
    expected_change_count: isize,
) {
    let (restore_id, original_snapshot) = remember_pending_macos_clipboard_restore(snapshot);
    std::thread::spawn(move || {
        std::thread::sleep(MACOS_CLIPBOARD_RESTORE_DELAY);
        if !is_latest_macos_clipboard_restore(restore_id) {
            return;
        }
        let current_count = macos_pasteboard::general_pasteboard_change_count();
        if macos_should_restore_clipboard(current_count, expected_change_count) {
            if let Err(err) = macos_pasteboard::restore_general_pasteboard(&original_snapshot) {
                log::warn!("[insertion] macOS pasteboard restore failed: {err}");
            }
        } else {
            log::info!(
                "[insertion] skip macOS clipboard restore: changeCount changed ({:?} != {})",
                current_count,
                expected_change_count
            );
        }
        clear_pending_macos_clipboard_restore(restore_id);
    });
}

#[cfg(target_os = "macos")]
mod macos_pasteboard {
    use std::ffi::{c_void, CStr};
    use std::os::raw::c_char;

    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    use super::{is_safe_pasteboard_uti, MacPasteboardItemSnapshot, MacPasteboardSnapshot};

    /// Cap total snapshotted bytes at 16 MiB so huge clipboard payloads never stall dictation.
    const MAX_SNAPSHOT_TOTAL_BYTES: usize = 16 * 1024 * 1024;

    pub fn general_pasteboard_change_count() -> Option<isize> {
        autoreleasepool(|_| unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                None
            } else {
                let count: isize = msg_send![pb, changeCount];
                Some(count)
            }
        })
    }

    pub fn snapshot_general_pasteboard() -> Option<MacPasteboardSnapshot> {
        autoreleasepool(|_| unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return None;
            }
            snapshot_from_pasteboard(pb)
        })
    }

    pub fn restore_general_pasteboard(snapshot: &MacPasteboardSnapshot) -> Result<(), String> {
        autoreleasepool(|_| unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Err("generalPasteboard returned null".to_string());
            }
            restore_to_pasteboard(pb, snapshot)
        })
    }

    pub(super) unsafe fn snapshot_from_pasteboard(
        pb: *mut AnyObject,
    ) -> Option<MacPasteboardSnapshot> {
        let items: *mut AnyObject = msg_send![pb, pasteboardItems];
        if items.is_null() {
            return Some(MacPasteboardSnapshot { items: Vec::new() });
        }
        let item_count: usize = msg_send![items, count];
        let mut out_items = Vec::with_capacity(item_count);
        let mut total_bytes = 0usize;

        for idx in 0..item_count {
            let item: *mut AnyObject = msg_send![items, objectAtIndex: idx];
            if item.is_null() {
                continue;
            }
            let types: *mut AnyObject = msg_send![item, types];
            if types.is_null() {
                continue;
            }
            let type_count: usize = msg_send![types, count];
            let mut representations = Vec::new();
            for t_idx in 0..type_count {
                let ns_type: *mut AnyObject = msg_send![types, objectAtIndex: t_idx];
                if ns_type.is_null() {
                    continue;
                }
                let utf8: *const c_char = msg_send![ns_type, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                let Ok(uti) = CStr::from_ptr(utf8).to_str() else {
                    continue;
                };
                if !is_safe_pasteboard_uti(uti) {
                    continue;
                }
                let data: *mut AnyObject = msg_send![item, dataForType: ns_type];
                if data.is_null() {
                    continue;
                }
                let len: usize = msg_send![data, length];
                if total_bytes.saturating_add(len) > MAX_SNAPSHOT_TOTAL_BYTES {
                    log::warn!(
                        "[insertion] macOS pasteboard snapshot exceeded {} bytes; aborting snapshot",
                        MAX_SNAPSHOT_TOTAL_BYTES
                    );
                    return None;
                }
                let bytes_vec = if len == 0 {
                    Vec::new()
                } else {
                    let ptr: *const c_void = msg_send![data, bytes];
                    if ptr.is_null() {
                        continue;
                    }
                    std::slice::from_raw_parts(ptr as *const u8, len).to_vec()
                };
                total_bytes += len;
                representations.push((uti.to_string(), bytes_vec));
            }
            if !representations.is_empty() {
                out_items.push(MacPasteboardItemSnapshot { representations });
            }
        }
        Some(MacPasteboardSnapshot { items: out_items })
    }

    pub(super) unsafe fn restore_to_pasteboard(
        pb: *mut AnyObject,
        snapshot: &MacPasteboardSnapshot,
    ) -> Result<(), String> {
        let _: isize = msg_send![pb, clearContents];
        if snapshot.items.is_empty() {
            return Ok(());
        }
        let array: *mut AnyObject =
            msg_send![class!(NSMutableArray), arrayWithCapacity: snapshot.items.len()];
        if array.is_null() {
            return Err("NSMutableArray allocation failed".to_string());
        }
        for item_snap in &snapshot.items {
            let pb_item: *mut AnyObject = msg_send![class!(NSPasteboardItem), new];
            if pb_item.is_null() {
                return Err("NSPasteboardItem allocation failed".to_string());
            }
            for (uti, bytes) in &item_snap.representations {
                let ns_data: *mut AnyObject = msg_send![
                    class!(NSData),
                    dataWithBytes: bytes.as_ptr() as *const c_void,
                    length: bytes.len()
                ];
                if !ns_data.is_null() {
                    let type_str = NSString::from_str(uti);
                    let _: bool = msg_send![pb_item, setData: ns_data, forType: &*type_str];
                }
            }
            let _: () = msg_send![array, addObject: pb_item];
            let _: () = msg_send![pb_item, release];
        }
        let ok: bool = msg_send![pb, writeObjects: array];
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard writeObjects returned false".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "windows")]
    use std::sync::{Arc, Mutex};
    #[cfg(target_os = "windows")]
    use std::thread;
    #[cfg(target_os = "windows")]
    use std::time::Duration;

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn restore_only_when_clipboard_still_holds_inserted_text() {
        assert!(should_restore_clipboard(
            Some("dictated text"),
            "dictated text"
        ));
        assert!(!should_restore_clipboard(
            Some("user changed clipboard"),
            "dictated text"
        ));
        assert!(!should_restore_clipboard(None, "dictated text"));
    }

    /// issue #360: 用户配置的快捷键必须真的映射到对应按键，否则 Settings UI
    /// 改了也没用。这里只检查 modifier 数量 + 主键，不依赖 enigo 内部 PartialEq。
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn paste_keys_match_configured_shortcut() {
        use enigo::Key;

        let (mods, primary) = paste_keys(PasteShortcut::CtrlV);
        assert_eq!(mods.len(), 1);
        assert!(matches!(mods[0], Key::Control));
        assert!(matches!(primary, Key::Unicode('v')));

        let (mods, primary) = paste_keys(PasteShortcut::CtrlShiftV);
        assert_eq!(mods.len(), 2);
        assert!(matches!(mods[0], Key::Control));
        assert!(matches!(mods[1], Key::Shift));
        assert!(matches!(primary, Key::Unicode('v')));

        let (mods, primary) = paste_keys(PasteShortcut::ShiftInsert);
        assert_eq!(mods.len(), 1);
        assert!(matches!(mods[0], Key::Shift));
        assert!(matches!(primary, Key::Insert));
    }

    #[test]
    fn empty_insertions_never_touch_clipboard_or_paste_path() {
        let inserter = TextInserter::new();

        assert_eq!(
            inserter.insert("", true, PasteShortcut::CtrlV),
            InsertStatus::CopiedFallback
        );
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(
                inserter.insert_via_clipboard_fallback("", true, PasteShortcut::CtrlV),
                InsertStatus::CopiedFallback
            );
        }
        assert_eq!(inserter.copy_fallback(""), InsertStatus::CopiedFallback);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn pending_clipboard_restore_keeps_first_original_until_latest_restore() {
        *PENDING_CLIPBOARD_RESTORE.lock() = None;

        let (first_id, first_original) =
            remember_pending_clipboard_restore(Some("user clipboard".to_string()));
        let (second_id, second_original) =
            remember_pending_clipboard_restore(Some("first dictated text".to_string()));

        assert_ne!(first_id, second_id);
        assert_eq!(first_original.as_deref(), Some("user clipboard"));
        assert_eq!(second_original.as_deref(), Some("user clipboard"));
        assert!(!is_latest_clipboard_restore(first_id));
        assert!(is_latest_clipboard_restore(second_id));

        clear_pending_clipboard_restore(first_id);
        assert!(is_latest_clipboard_restore(second_id));
        clear_pending_clipboard_restore(second_id);
        assert!(!is_latest_clipboard_restore(second_id));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn clipboard_restore_skips_when_clipboard_no_longer_matches_inserted_text() {
        assert!(should_restore_clipboard(
            Some("dictated text"),
            "dictated text"
        ));
        assert!(!should_restore_clipboard(
            Some("user edited clipboard"),
            "dictated text"
        ));
        assert!(!should_restore_clipboard(None, "dictated text"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_direct_write_or_paste_failure_keeps_copied_fallback_available() {
        assert_eq!(
            macos_insert_status_after_paste(Ok(())),
            InsertStatus::Inserted
        );
        assert_eq!(
            macos_insert_status_after_paste(Err("AX direct write unavailable".to_string())),
            InsertStatus::CopiedFallback
        );
        assert!(is_safe_native_cocoa_bundle(Some("com.apple.TextEdit")));
        assert!(is_safe_native_cocoa_bundle(Some("com.apple.Notes")));
        assert!(!is_safe_native_cocoa_bundle(Some("com.todesktop.230313mzl4w4u92")));
        assert!(!is_safe_native_cocoa_bundle(Some("com.google.Chrome")));
        assert!(!is_safe_native_cocoa_bundle(Some("com.apple.Safari")));
        assert!(!is_safe_native_cocoa_bundle(Some("com.apple.Terminal")));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_pending_restore_preserves_initial_snapshot_across_back_to_back_dictations() {
        *PENDING_MAC_CLIPBOARD_RESTORE.lock() = None;
        let initial = MacPasteboardSnapshot {
            items: vec![MacPasteboardItemSnapshot {
                representations: vec![("public.png".to_string(), vec![1, 2, 3, 4])],
            }],
        };
        let overwritten = MacPasteboardSnapshot {
            items: vec![MacPasteboardItemSnapshot {
                representations: vec![(
                    "public.utf8-plain-text".to_string(),
                    b"first dictated".to_vec(),
                )],
            }],
        };

        let (first_id, kept_first) = remember_pending_macos_clipboard_restore(initial.clone());
        let (second_id, kept_second) = remember_pending_macos_clipboard_restore(overwritten);

        assert_ne!(first_id, second_id);
        assert_eq!(kept_first, initial);
        assert_eq!(kept_second, initial);
        assert!(!is_latest_macos_clipboard_restore(first_id));
        assert!(is_latest_macos_clipboard_restore(second_id));
        assert!(macos_should_restore_clipboard(Some(42), 42));
        assert!(!macos_should_restore_clipboard(Some(43), 42));

        clear_pending_macos_clipboard_restore(second_id);
        assert!(!is_latest_macos_clipboard_restore(second_id));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_private_pasteboard_roundtrips_multi_type_png_and_utf8_losslessly() {
        use objc2::rc::autoreleasepool;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;

        autoreleasepool(|_| unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            assert!(!pb.is_null());

            // 1. Seed isolated pasteboard with BOTH PNG bytes and UTF-8 text on one item.
            let _: isize = msg_send![pb, clearContents];
            let seed_item: *mut AnyObject = msg_send![class!(NSPasteboardItem), new];
            let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            let text_bytes: &[u8] = "用户的原始富剪贴板".as_bytes();
            let png_data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: png_bytes.as_ptr() as *const std::ffi::c_void,
                length: png_bytes.len()
            ];
            let text_data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: text_bytes.as_ptr() as *const std::ffi::c_void,
                length: text_bytes.len()
            ];
            let png_type = NSString::from_str("public.png");
            let text_type = NSString::from_str("public.utf8-plain-text");
            let _: bool = msg_send![seed_item, setData: png_data, forType: &*png_type];
            let _: bool = msg_send![seed_item, setData: text_data, forType: &*text_type];
            let seed_array: *mut AnyObject =
                msg_send![class!(NSArray), arrayWithObject: seed_item];
            let _: () = msg_send![seed_item, release];
            let wrote_seed: bool = msg_send![pb, writeObjects: seed_array];
            assert!(wrote_seed);

            // 2. Snapshot before overwriting with dictated plain text.
            let snap = macos_pasteboard::snapshot_from_pasteboard(pb).expect("snapshot ok");
            assert_eq!(snap.items.len(), 1);

            // 3. Overwrite pasteboard with dictated string, verify PNG is gone.
            let _: isize = msg_send![pb, clearContents];
            let dictated = NSString::from_str("听写临时覆盖文本");
            let _: bool = msg_send![pb, setString: &*dictated, forType: &*text_type];
            let png_after_overwrite: *mut AnyObject = msg_send![pb, dataForType: &*png_type];
            assert!(png_after_overwrite.is_null());

            // 4. Restore snapshot and verify BOTH PNG and original UTF-8 text are back!
            macos_pasteboard::restore_to_pasteboard(pb, &snap).expect("restore ok");
            let restored_png: *mut AnyObject = msg_send![pb, dataForType: &*png_type];
            assert!(!restored_png.is_null());
            let restored_png_len: usize = msg_send![restored_png, length];
            let restored_png_ptr: *const std::ffi::c_void = msg_send![restored_png, bytes];
            assert_eq!(
                std::slice::from_raw_parts(restored_png_ptr as *const u8, restored_png_len),
                png_bytes
            );

            let restored_text: *mut AnyObject = msg_send![pb, dataForType: &*text_type];
            assert!(!restored_text.is_null());
            let restored_text_len: usize = msg_send![restored_text, length];
            let restored_text_ptr: *const std::ffi::c_void = msg_send![restored_text, bytes];
            assert_eq!(
                std::slice::from_raw_parts(restored_text_ptr as *const u8, restored_text_len),
                text_bytes
            );

            let _: () = msg_send![pb, releaseGlobally];
        });
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn delayed_terminal_paste_must_see_dictated_text_before_clipboard_restore() {
        let inserted_text = "dictated text".to_string();
        let previous_text = "older clipboard".to_string();
        let clipboard = Arc::new(Mutex::new(inserted_text.clone()));
        let pasted = Arc::new(Mutex::new(None::<String>));

        let clipboard_for_paste = Arc::clone(&clipboard);
        let pasted_for_paste = Arc::clone(&pasted);
        let reader = thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            let seen = clipboard_for_paste.lock().unwrap().clone();
            *pasted_for_paste.lock().unwrap() = Some(seen);
        });

        thread::sleep(CLIPBOARD_RESTORE_DELAY);
        let current_text = Some(clipboard.lock().unwrap().clone());
        if should_restore_clipboard(current_text.as_deref(), &inserted_text) {
            *clipboard.lock().unwrap() = previous_text;
        }

        reader.join().unwrap();

        assert_eq!(
            pasted.lock().unwrap().as_deref(),
            Some(inserted_text.as_str())
        );
    }
}
