//! 语音助手专用全局快捷键监听器。
//!
//! 与 QA 热键平行：助手有自己的 toggle 边沿，避免和 QA / 翻译 / 听写路由混在一起。

use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use parking_lot::Mutex;

use crate::global_hotkey_runtime::{GlobalHotkeyRuntime, RegisteredHotkey};
#[cfg(target_os = "macos")]
use crate::mac_side_combo_hotkey::{MacSideComboEvent, MacSideComboMonitor};
use crate::shortcut_binding::{parse_global_hotkey, ShortcutBindingError};
use crate::types::ShortcutBinding;

#[derive(Debug, Clone, Copy)]
pub enum AssistantHotkeyEvent {
    Pressed,
    Released,
}

#[derive(Debug, thiserror::Error)]
pub enum AssistantHotkeyError {
    #[error("不支持的修饰键: {0}")]
    UnsupportedModifier(String),
    #[error("不支持的主键: {0}")]
    UnsupportedKey(String),
    #[error("注册全局快捷键失败: {0}")]
    RegisterFailed(String),
    #[error("初始化全局快捷键管理器失败: {0}")]
    ManagerInitFailed(String),
}

pub struct AssistantHotkeyMonitor {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<Option<MonitorState>>,
    tx: Sender<AssistantHotkeyEvent>,
}

enum MonitorState {
    Global {
        binding: ShortcutBinding,
        _registered: RegisteredHotkey,
    },
    #[cfg(target_os = "macos")]
    MacSide {
        binding: ShortcutBinding,
        _monitor: MacSideComboMonitor,
    },
}

impl MonitorState {
    fn binding(&self) -> &ShortcutBinding {
        match self {
            Self::Global { binding, .. } => binding,
            #[cfg(target_os = "macos")]
            Self::MacSide { binding, .. } => binding,
        }
    }
}

fn same_effective_binding(a: &ShortcutBinding, b: &ShortcutBinding) -> bool {
    let side_a = crate::shortcut_binding::has_side_specific_modifier(a);
    let side_b = crate::shortcut_binding::has_side_specific_modifier(b);
    if side_a != side_b {
        return false;
    }
    if !side_a {
        if let (Ok(hk_a), Ok(hk_b)) = (parse_global_hotkey(a), parse_global_hotkey(b)) {
            return hk_a.id() == hk_b.id();
        }
    }
    a == b
}

unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

impl AssistantHotkeyMonitor {
    pub fn start(
        binding: ShortcutBinding,
        tx: Sender<AssistantHotkeyEvent>,
    ) -> Result<Self, AssistantHotkeyError> {
        let state = start_monitor_state(binding, tx.clone())?;
        Ok(Self {
            inner: Arc::new(Inner {
                state: Mutex::new(Some(state)),
                tx,
            }),
        })
    }

    pub fn matches_binding(&self, binding: &ShortcutBinding) -> bool {
        self.inner
            .state
            .lock()
            .as_ref()
            .is_some_and(|st| same_effective_binding(st.binding(), binding))
    }

    pub fn update_binding(&self, binding: ShortcutBinding) -> Result<(), AssistantHotkeyError> {
        let mut current = self.inner.state.lock();
        if current
            .as_ref()
            .is_some_and(|st| same_effective_binding(st.binding(), &binding))
        {
            return Ok(());
        }
        let prev_binding = current.as_ref().map(|st| st.binding().clone());
        drop(current.take());
        match start_monitor_state(binding, self.inner.tx.clone()) {
            Ok(next) => {
                *current = Some(next);
                Ok(())
            }
            Err(e) => {
                if let Some(prev) = prev_binding {
                    *current = start_monitor_state(prev, self.inner.tx.clone()).ok();
                }
                Err(e)
            }
        }
    }
}

impl Drop for AssistantHotkeyMonitor {
    fn drop(&mut self) {
        self.inner.state.lock().take();
    }
}

fn start_monitor_state(
    binding: ShortcutBinding,
    tx: Sender<AssistantHotkeyEvent>,
) -> Result<MonitorState, AssistantHotkeyError> {
    if crate::shortcut_binding::has_side_specific_modifier(&binding) {
        #[cfg(target_os = "macos")]
        {
            let (native_tx, native_rx) = std::sync::mpsc::channel::<MacSideComboEvent>();
            let monitor = MacSideComboMonitor::start(binding.clone(), native_tx)
                .map_err(|e| AssistantHotkeyError::RegisterFailed(e.to_string()))?;
            std::thread::Builder::new()
                .name("openless-assistant-side-hotkey-forward".into())
                .spawn(move || forward_side_loop(native_rx, tx))
                .map_err(|e| {
                    AssistantHotkeyError::RegisterFailed(format!("spawn forward thread: {e}"))
                })?;
            return Ok(MonitorState::MacSide {
                binding,
                _monitor: monitor,
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Err(AssistantHotkeyError::UnsupportedModifier(
                "side-specific modifier".into(),
            ));
        }
    }

    let runtime = GlobalHotkeyRuntime::shared()
        .map_err(|e| AssistantHotkeyError::ManagerInitFailed(e.to_string()))?;
    let hotkey = parse_binding(&binding)?;
    let (registered, rx) = runtime
        .register(hotkey)
        .map_err(|e| AssistantHotkeyError::RegisterFailed(e.to_string()))?;
    let hotkey_id = registered.hotkey().id();
    std::thread::Builder::new()
        .name("openless-assistant-hotkey-forward".into())
        .spawn(move || forward_loop(hotkey_id, rx, tx))
        .map_err(|e| AssistantHotkeyError::RegisterFailed(format!("spawn forward thread: {e}")))?;
    Ok(MonitorState::Global {
        binding,
        _registered: registered,
    })
}

fn forward_loop(hotkey_id: u32, rx: Receiver<GlobalHotKeyEvent>, tx: Sender<AssistantHotkeyEvent>) {
    while let Ok(event) = rx.recv() {
        if event.id() != hotkey_id {
            continue;
        }
        let edge = match event.state() {
            HotKeyState::Pressed => AssistantHotkeyEvent::Pressed,
            HotKeyState::Released => AssistantHotkeyEvent::Released,
        };
        if let Err(e) = tx.send(edge) {
            log::warn!("[assistant-hotkey] 事件投递失败: {e}");
            break;
        }
    }
    log::info!("[assistant-hotkey] 转发线程退出");
}

#[cfg(target_os = "macos")]
fn forward_side_loop(rx: Receiver<MacSideComboEvent>, tx: Sender<AssistantHotkeyEvent>) {
    while let Ok(event) = rx.recv() {
        let edge = match event {
            MacSideComboEvent::Pressed => AssistantHotkeyEvent::Pressed,
            MacSideComboEvent::Released => AssistantHotkeyEvent::Released,
        };
        if let Err(e) = tx.send(edge) {
            log::warn!("[assistant-hotkey] 侧向事件投递失败: {e}");
            break;
        }
    }
    log::info!("[assistant-hotkey] 侧向转发线程退出");
}

fn parse_binding(
    binding: &ShortcutBinding,
) -> Result<global_hotkey::hotkey::HotKey, AssistantHotkeyError> {
    if crate::shortcut_binding::has_side_specific_modifier(binding) {
        return Err(AssistantHotkeyError::UnsupportedModifier(
            "side-specific modifier".into(),
        ));
    }
    parse_global_hotkey(binding).map_err(|e| match e {
        ShortcutBindingError::UnsupportedModifier(m) => {
            AssistantHotkeyError::UnsupportedModifier(m)
        }
        ShortcutBindingError::UnsupportedKey(k) => AssistantHotkeyError::UnsupportedKey(k),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::Code;

    #[test]
    fn parse_assistant_letter_binding() {
        let binding = ShortcutBinding {
            primary: "a".into(),
            modifiers: vec!["cmd".into(), "shift".into()],
        };
        let parsed = parse_binding(&binding).expect("assistant binding parses");
        assert_eq!(parsed.key, Code::KeyA);
    }

    #[test]
    fn parse_assistant_backquote_binding() {
        let binding = ShortcutBinding {
            primary: "`".into(),
            modifiers: vec!["cmd".into()],
        };
        let parsed = parse_binding(&binding).expect("assistant backquote binding parses");

        assert_eq!(parsed.key, Code::Backquote);
    }

    #[test]
    fn unsupported_modifier_rejected() {
        let binding = ShortcutBinding {
            primary: "a".into(),
            modifiers: vec!["hyper".into()],
        };
        assert!(matches!(
            parse_binding(&binding),
            Err(AssistantHotkeyError::UnsupportedModifier(_))
        ));
    }
}
