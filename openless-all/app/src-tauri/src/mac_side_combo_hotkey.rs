//! macOS side-specific combo hotkeys.
//!
//! `global-hotkey` can register "Option+1", but it cannot require the left
//! Option key specifically. This monitor is only used for bindings that contain
//! side-specific modifier tags such as `leftOption`.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::hotkey::platform::{CfMachPortRef, CfRunLoopRef, CfRunLoopSourceRef, CgEventRef};
use crate::shortcut_binding::side_specific_modifier_key;
use crate::types::ShortcutBinding;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacSideComboEvent {
    Pressed,
    Released,
}

#[derive(Debug, thiserror::Error)]
pub enum MacSideComboError {
    #[error("不支持的修饰键: {0}")]
    UnsupportedModifier(String),
    #[error("不支持的主键: {0}")]
    UnsupportedKey(String),
    #[error("注册左/右侧组合快捷键失败: {0}")]
    RegisterFailed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RequiredModifier {
    keycode: i64,
    flag_mask: CgEventFlags,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SideCombo {
    primary_keycodes: Vec<i64>,
    side_modifiers: Vec<RequiredModifier>,
    generic_flags: CgEventFlags,
}

pub struct MacSideComboMonitor {
    handles: Arc<ShutdownHandles>,
}

impl MacSideComboMonitor {
    pub fn start(
        binding: ShortcutBinding,
        tx: Sender<MacSideComboEvent>,
    ) -> Result<Self, MacSideComboError> {
        let combo = build_combo(&binding)?;
        let (status_tx, status_rx) =
            mpsc::channel::<Result<Arc<ShutdownHandles>, MacSideComboError>>();
        std::thread::Builder::new()
            .name("openless-mac-side-combo-hotkey".into())
            .spawn(move || run_listen_loop(combo, tx, status_tx))
            .map_err(|e| MacSideComboError::RegisterFailed(format!("线程启动失败: {e}")))?;

        let handles = status_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| MacSideComboError::RegisterFailed("启动超时".into()))??;
        Ok(Self { handles })
    }
}

impl Drop for MacSideComboMonitor {
    fn drop(&mut self) {
        let tap = self.handles.tap.lock().ok().and_then(|mut tap| tap.take());
        if let Some(tap) = tap {
            unsafe { CGEventTapEnable(tap, false) };
        }
        let runloop = self
            .handles
            .runloop
            .lock()
            .ok()
            .and_then(|mut runloop| runloop.take());
        if let Some(runloop) = runloop {
            unsafe { CFRunLoopStop(runloop) };
        }
    }
}

fn build_combo(binding: &ShortcutBinding) -> Result<SideCombo, MacSideComboError> {
    let primary_keycodes = primary_keycodes(&binding.primary)
        .ok_or_else(|| MacSideComboError::UnsupportedKey(binding.primary.clone()))?;
    let mut side_modifiers = Vec::new();
    let mut generic_flags = 0;

    for raw in &binding.modifiers {
        if let Some(key) = side_specific_modifier_key(raw) {
            side_modifiers.push(side_modifier(key)?);
            continue;
        }
        match raw.trim().to_ascii_lowercase().as_str() {
            "cmd" | "command" | "super" | "meta" | "win" => generic_flags |= FLAG_MASK_COMMAND,
            "ctrl" | "control" => generic_flags |= FLAG_MASK_CONTROL,
            "alt" | "option" | "opt" => generic_flags |= FLAG_MASK_ALTERNATE,
            "shift" => generic_flags |= FLAG_MASK_SHIFT,
            other => return Err(MacSideComboError::UnsupportedModifier(other.into())),
        }
    }

    if side_modifiers.is_empty() && generic_flags == 0 {
        return Err(MacSideComboError::UnsupportedModifier("(空)".into()));
    }
    side_modifiers.sort_by_key(|modifier| modifier.keycode);
    side_modifiers.dedup_by_key(|modifier| modifier.keycode);

    Ok(SideCombo {
        primary_keycodes,
        side_modifiers,
        generic_flags,
    })
}

fn side_modifier(key: &str) -> Result<RequiredModifier, MacSideComboError> {
    let modifier = match key {
        "leftOption" => RequiredModifier {
            keycode: 58,
            flag_mask: FLAG_MASK_ALTERNATE,
        },
        "rightOption" => RequiredModifier {
            keycode: 61,
            flag_mask: FLAG_MASK_ALTERNATE,
        },
        "leftControl" => RequiredModifier {
            keycode: 59,
            flag_mask: FLAG_MASK_CONTROL,
        },
        "rightControl" => RequiredModifier {
            keycode: 62,
            flag_mask: FLAG_MASK_CONTROL,
        },
        "leftShift" => RequiredModifier {
            keycode: 56,
            flag_mask: FLAG_MASK_SHIFT,
        },
        "rightShift" => RequiredModifier {
            keycode: 60,
            flag_mask: FLAG_MASK_SHIFT,
        },
        "leftCommand" => RequiredModifier {
            keycode: 55,
            flag_mask: FLAG_MASK_COMMAND,
        },
        "rightCommand" => RequiredModifier {
            keycode: 54,
            flag_mask: FLAG_MASK_COMMAND,
        },
        other => return Err(MacSideComboError::UnsupportedModifier(other.into())),
    };
    Ok(modifier)
}

fn primary_keycodes(raw: &str) -> Option<Vec<i64>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() == 1 {
        return char_keycodes(trimmed.chars().next()?);
    }
    match trimmed.to_ascii_uppercase().as_str() {
        "RETURN" | "ENTER" => Some(vec![36, 76]),
        "TAB" => Some(vec![48]),
        "SPACE" => Some(vec![49]),
        "BACKSPACE" => Some(vec![51]),
        "ESC" | "ESCAPE" => Some(vec![53]),
        "F1" => Some(vec![122]),
        "F2" => Some(vec![120]),
        "F3" => Some(vec![99]),
        "F4" => Some(vec![118]),
        "F5" => Some(vec![96]),
        "F6" => Some(vec![97]),
        "F7" => Some(vec![98]),
        "F8" => Some(vec![100]),
        "F9" => Some(vec![101]),
        "F10" => Some(vec![109]),
        "F11" => Some(vec![103]),
        "F12" => Some(vec![111]),
        _ => None,
    }
}

fn char_keycodes(ch: char) -> Option<Vec<i64>> {
    if let Some(keypad) = keypad_digit_keycode(ch) {
        let top_row = char_keycode(ch)?;
        return Some(vec![top_row, keypad]);
    }
    char_keycode(ch).map(|keycode| vec![keycode])
}

fn keypad_digit_keycode(ch: char) -> Option<i64> {
    match ch {
        '0' => Some(82),
        '1' => Some(83),
        '2' => Some(84),
        '3' => Some(85),
        '4' => Some(86),
        '5' => Some(87),
        '6' => Some(88),
        '7' => Some(89),
        '8' => Some(91),
        '9' => Some(92),
        _ => None,
    }
}

fn char_keycode(ch: char) -> Option<i64> {
    let code = match ch.to_ascii_uppercase() {
        'A' => 0,
        'S' => 1,
        'D' => 2,
        'F' => 3,
        'H' => 4,
        'G' => 5,
        'Z' => 6,
        'X' => 7,
        'C' => 8,
        'V' => 9,
        'B' => 11,
        'Q' => 12,
        'W' => 13,
        'E' => 14,
        'R' => 15,
        'Y' => 16,
        'T' => 17,
        '1' | '!' => 18,
        '2' | '@' => 19,
        '3' | '#' => 20,
        '4' | '$' => 21,
        '6' | '^' => 22,
        '5' | '%' => 23,
        '=' | '+' => 24,
        '9' | '(' => 25,
        '7' | '&' => 26,
        '-' | '_' => 27,
        '8' | '*' => 28,
        '0' | ')' => 29,
        ']' | '}' => 30,
        'O' => 31,
        'U' => 32,
        '[' | '{' => 33,
        'I' => 34,
        'P' => 35,
        'L' => 37,
        'J' => 38,
        '\'' | '"' => 39,
        'K' => 40,
        ';' | ':' => 41,
        '\\' | '|' => 42,
        ',' | '<' => 43,
        '/' | '?' => 44,
        'N' => 45,
        'M' => 46,
        '.' | '>' => 47,
        '`' | '~' => 50,
        _ => return None,
    };
    Some(code)
}

type StartupTx = mpsc::Sender<Result<Arc<ShutdownHandles>, MacSideComboError>>;

struct ShutdownHandles {
    tap: Mutex<Option<CfMachPortRef>>,
    runloop: Mutex<Option<CfRunLoopRef>>,
}

unsafe impl Send for ShutdownHandles {}
unsafe impl Sync for ShutdownHandles {}

struct CallbackState {
    held_side_modifiers: HashSet<i64>,
    primary_held: bool,
}

struct CallbackContext {
    combo: SideCombo,
    tx: Sender<MacSideComboEvent>,
    state: Mutex<CallbackState>,
    handles: Arc<ShutdownHandles>,
}

unsafe impl Send for CallbackContext {}
unsafe impl Sync for CallbackContext {}

fn run_listen_loop(combo: SideCombo, tx: Sender<MacSideComboEvent>, status_tx: StartupTx) {
    let mask: CgEventMask = (1u64 << FLAGS_CHANGED) | (1u64 << KEY_DOWN) | (1u64 << KEY_UP);
    let handles = Arc::new(ShutdownHandles {
        tap: Mutex::new(None),
        runloop: Mutex::new(None),
    });
    let context = Box::into_raw(Box::new(CallbackContext {
        combo,
        tx,
        state: Mutex::new(CallbackState {
            held_side_modifiers: HashSet::new(),
            primary_held: false,
        }),
        handles: Arc::clone(&handles),
    }));

    unsafe {
        let tap = CGEventTapCreate(
            SESSION_EVENT_TAP,
            HEAD_INSERT,
            TAP_OPTION_DEFAULT,
            mask,
            tap_callback,
            context as *mut c_void,
        );
        if tap.is_null() {
            let _ = Box::from_raw(context);
            let _ = status_tx.send(Err(MacSideComboError::RegisterFailed(
                "CGEventTapCreate 失败（辅助功能权限未授予）".into(),
            )));
            return;
        }
        *handles.tap.lock().unwrap() = Some(tap);
        let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
        let runloop = CFRunLoopGetCurrent();
        *handles.runloop.lock().unwrap() = Some(runloop);
        CFRunLoopAddSource(runloop, source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        let _ = status_tx.send(Ok(handles));
        CFRunLoopRun();
        let _ = Box::from_raw(context);
    }
}

extern "C" fn tap_callback(
    _proxy: *mut c_void,
    event_type: CgEventType,
    event: CgEventRef,
    user_info: *mut c_void,
) -> CgEventRef {
    if user_info.is_null() {
        return event;
    }
    let ctx = unsafe { &*(user_info as *const CallbackContext) };
    match event_type {
        TAP_DISABLED_BY_TIMEOUT | TAP_DISABLED_BY_USER_INPUT => {
            if let Some(tap) = *ctx.handles.tap.lock().unwrap() {
                unsafe { CGEventTapEnable(tap, true) };
            }
        }
        FLAGS_CHANGED => handle_flags_changed(ctx, event),
        KEY_DOWN => handle_primary_edge(ctx, event, true),
        KEY_UP => handle_primary_edge(ctx, event, false),
        _ => {}
    }
    event
}

fn handle_flags_changed(ctx: &CallbackContext, event: CgEventRef) {
    let keycode = unsafe { CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE) };
    let Some(required) = ctx
        .combo
        .side_modifiers
        .iter()
        .copied()
        .find(|modifier| modifier.keycode == keycode)
    else {
        return;
    };
    let flags = unsafe { CGEventGetFlags(event) };
    let active = (flags & required.flag_mask) != 0;
    let mut state = ctx.state.lock().unwrap();
    if active {
        state.held_side_modifiers.insert(required.keycode);
    } else {
        state.held_side_modifiers.remove(&required.keycode);
    }
    if state.primary_held && !combo_active(&ctx.combo, flags, &state) {
        state.primary_held = false;
        send_or_log(&ctx.tx, MacSideComboEvent::Released);
    }
}

fn handle_primary_edge(ctx: &CallbackContext, event: CgEventRef, pressed: bool) {
    let keycode = unsafe { CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE) };
    if !ctx.combo.primary_keycodes.contains(&keycode) {
        return;
    }
    let flags = unsafe { CGEventGetFlags(event) };
    let mut state = ctx.state.lock().unwrap();
    if pressed {
        if !state.primary_held && combo_active(&ctx.combo, flags, &state) {
            state.primary_held = true;
            send_or_log(&ctx.tx, MacSideComboEvent::Pressed);
        }
    } else if state.primary_held {
        state.primary_held = false;
        send_or_log(&ctx.tx, MacSideComboEvent::Released);
    }
}

fn combo_active(combo: &SideCombo, flags: CgEventFlags, state: &CallbackState) -> bool {
    (flags & combo.generic_flags) == combo.generic_flags
        && combo
            .side_modifiers
            .iter()
            .all(|modifier| state.held_side_modifiers.contains(&modifier.keycode))
}

fn send_or_log(tx: &Sender<MacSideComboEvent>, evt: MacSideComboEvent) {
    if let Err(e) = tx.send(evt) {
        log::warn!("[mac-side-combo-hotkey] 事件投递失败: {e}");
    }
}

type CgEventMask = u64;
type CgEventType = u32;
type CgEventTapLocation = u32;
type CgEventTapPlacement = u32;
type CgEventTapOptions = u32;
type CgEventField = u32;
type CgEventFlags = u64;
type CfStringRef = *const c_void;
type CfAllocatorRef = *const c_void;

const SESSION_EVENT_TAP: CgEventTapLocation = 1;
const HEAD_INSERT: CgEventTapPlacement = 0;
const TAP_OPTION_DEFAULT: CgEventTapOptions = 0;
const KEY_DOWN: CgEventType = 10;
const KEY_UP: CgEventType = 11;
const FLAGS_CHANGED: CgEventType = 12;
const TAP_DISABLED_BY_TIMEOUT: CgEventType = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: CgEventType = 0xFFFF_FFFF;
const KEYBOARD_EVENT_KEYCODE: CgEventField = 9;
const FLAG_MASK_SHIFT: CgEventFlags = 0x0002_0000;
const FLAG_MASK_CONTROL: CgEventFlags = 0x0004_0000;
const FLAG_MASK_ALTERNATE: CgEventFlags = 0x0008_0000;
const FLAG_MASK_COMMAND: CgEventFlags = 0x0010_0000;

type CgEventTapCallBack = extern "C" fn(
    proxy: *mut c_void,
    event_type: CgEventType,
    event: CgEventRef,
    user_info: *mut c_void,
) -> CgEventRef;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: CgEventTapLocation,
        place: CgEventTapPlacement,
        options: CgEventTapOptions,
        events_of_interest: CgEventMask,
        callback: CgEventTapCallBack,
        user_info: *mut c_void,
    ) -> CfMachPortRef;
    fn CGEventTapEnable(tap: CfMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CgEventRef, field: CgEventField) -> i64;
    fn CGEventGetFlags(event: CgEventRef) -> CgEventFlags;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(
        allocator: CfAllocatorRef,
        port: CfMachPortRef,
        order: isize,
    ) -> CfRunLoopSourceRef;
    fn CFRunLoopGetCurrent() -> CfRunLoopRef;
    fn CFRunLoopAddSource(rl: CfRunLoopRef, source: CfRunLoopSourceRef, mode: CfStringRef);
    fn CFRunLoopRun();
    fn CFRunLoopStop(rl: CfRunLoopRef);
    static kCFRunLoopCommonModes: CfStringRef;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_option_digit_combo_builds_side_specific_keycodes() {
        let combo = build_combo(&ShortcutBinding {
            primary: "1".into(),
            modifiers: vec!["leftOption".into()],
        })
        .expect("combo builds");

        assert_eq!(combo.primary_keycodes, vec![18, 83]);
        assert_eq!(
            combo.side_modifiers,
            vec![RequiredModifier {
                keycode: 58,
                flag_mask: FLAG_MASK_ALTERNATE,
            }]
        );
    }

    #[test]
    fn enter_combo_accepts_main_and_keypad_enter() {
        let combo = build_combo(&ShortcutBinding {
            primary: "Enter".into(),
            modifiers: vec!["leftOption".into()],
        })
        .expect("combo builds");

        assert_eq!(combo.primary_keycodes, vec![36, 76]);
    }

    #[test]
    fn generic_option_does_not_count_as_side_specific_requirement() {
        let combo = build_combo(&ShortcutBinding {
            primary: "2".into(),
            modifiers: vec!["alt".into()],
        })
        .expect("combo builds");

        assert!(combo.side_modifiers.is_empty());
        assert_eq!(combo.generic_flags, FLAG_MASK_ALTERNATE);
    }

    #[test]
    fn unsupported_primary_is_rejected() {
        let err = build_combo(&ShortcutBinding {
            primary: "MediaPlayPause".into(),
            modifiers: vec!["leftOption".into()],
        })
        .unwrap_err();

        assert!(matches!(err, MacSideComboError::UnsupportedKey(_)));
    }
}
