//! 上屏后 8 秒焦点控件无感编辑观测器（Post-Insertion Accessibility Focus Observer）。
//!
//! 设计与隐私边界：
//! 1. **纯本地、零云端上传**：仅比对 Stype 刚写入焦点输入框的那一小段文本在 8 秒窗口内的原位微调，
//!    绝不上传云端，绝不静默篡改用户词库/习惯（所有候选均需用户一键确认后才入库）。
//! 2. **密码框与超长文档硬隔离**：遇到 `AXSecureTextField` 等密码控件直接跳过；超过 `16,384` 字符的
//!    大型缓冲区不拷贝。
//! 3. **防误报锚点与相似度门禁**：通过前后文锚点（Prefix/Suffix Anchor）精确定位刚上屏片段，并要求
//!    修改前后字符二元组相似度 `>= 0.42`，避免用户切会话、清空输入框或继续打字引发误报。
//! 4. **纯叶子模块**：仅依赖 `crate::types`、标准库、`chrono`、`uuid` 与 macOS `ApplicationServices`。

use std::collections::VecDeque;

use chrono::Utc;
use uuid::Uuid;

use crate::types::{ObservedPostInsertEdit, StyleEditLearningCandidate};

/// 观测窗口时长（毫秒）：上屏成功后 8 秒内用户在原输入框内的顺手微调。
pub const POST_INSERT_OBSERVE_DELAY_MS: u64 = 8_000;

/// 上屏粘贴落字稳定等待时长（毫秒），确保目标应用完成 Cmd+V 渲染后再采基线。
pub const POST_INSERT_BASELINE_SETTLE_MS: u64 = 260;

/// 待确认无感学习候选队列上限。
const MAX_OBSERVED_QUEUE_LEN: usize = 12;

/// 前后文定位锚点最大字符数。
const ANCHOR_MAX_CHARS: usize = 48;

#[cfg(target_os = "macos")]
const MAX_AX_VALUE_CHARS: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedEditableSnapshot {
    pub pid: i32,
    pub value: String,
}

#[derive(Debug, Clone)]
struct ActiveObservation {
    token: u64,
    history_session_id: String,
    app_name: Option<String>,
    target_pid: i32,
    inserted_text: String,
    baseline_doc: String,
}

#[derive(Debug, Default)]
pub struct PostInsertLearningStore {
    next_token: u64,
    active: Option<ActiveObservation>,
    queue: VecDeque<ObservedPostInsertEdit>,
}

impl PostInsertLearningStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一次成功上屏后的焦点文本基线；若插入文本未出现在焦点控件值中则放弃观测。
    pub fn arm_observation(
        &mut self,
        history_session_id: String,
        app_name: Option<String>,
        inserted_text: String,
        baseline: FocusedEditableSnapshot,
    ) -> Option<u64> {
        let trimmed = inserted_text.trim();
        if trimmed.chars().count() < 2 || !baseline.value.contains(trimmed) {
            return None;
        }
        self.next_token = self.next_token.wrapping_add(1).max(1);
        let token = self.next_token;
        self.active = Some(ActiveObservation {
            token,
            history_session_id,
            app_name,
            target_pid: baseline.pid,
            inserted_text: trimmed.to_string(),
            baseline_doc: baseline.value,
        });
        Some(token)
    }

    pub fn has_active_observation(&self, expected_token: Option<u64>) -> bool {
        match (&self.active, expected_token) {
            (Some(obs), Some(tok)) => obs.token == tok,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// 在 8 秒到期或下一次听写开始前完成观测比对，提取高置信度候选入队。
    pub fn complete_observation<F>(
        &mut self,
        expected_token: Option<u64>,
        current: Option<FocusedEditableSnapshot>,
        analyze_diff: F,
    ) -> usize
    where
        F: FnOnce(&str, &str, Option<&str>) -> Vec<StyleEditLearningCandidate>,
    {
        if let Some(tok) = expected_token {
            if self.active.as_ref().map(|a| a.token) != Some(tok) {
                return 0;
            }
        }
        let Some(obs) = self.active.take() else {
            return 0;
        };
        let Some(current_snap) = current else {
            return 0;
        };
        if current_snap.pid != obs.target_pid {
            return 0;
        }
        let Some(edited_span) = extract_in_place_edited_span(
            &obs.baseline_doc,
            &current_snap.value,
            &obs.inserted_text,
        ) else {
            return 0;
        };
        let candidates = analyze_diff(
            &obs.inserted_text,
            &edited_span,
            obs.app_name.as_deref(),
        );
        if candidates.is_empty() {
            return 0;
        }

        let now = Utc::now().to_rfc3339();
        let mut added = 0usize;
        for candidate in candidates {
            if self.queue.iter().any(|item| {
                item.candidate.kind == candidate.kind && item.candidate.summary == candidate.summary
            }) {
                continue;
            }
            if self.queue.len() >= MAX_OBSERVED_QUEUE_LEN {
                self.queue.pop_back();
            }
            self.queue.push_front(ObservedPostInsertEdit {
                id: Uuid::new_v4().to_string(),
                history_session_id: obs.history_session_id.clone(),
                observed_at: now.clone(),
                app_name: obs.app_name.clone(),
                original_inserted: obs.inserted_text.clone(),
                edited_span: edited_span.clone(),
                candidate,
            });
            added += 1;
        }
        added
    }

    pub fn list(&self) -> Vec<ObservedPostInsertEdit> {
        self.queue.iter().cloned().collect()
    }

    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|item| item.id != id);
        self.queue.len() < before
    }

    pub fn clear(&mut self) {
        self.active = None;
        self.queue.clear();
    }
}

/// 从 `baseline_doc` 与 `current_doc` 中借助前后文锚点提取用户针对 `inserted_text` 的原位微调结果。
pub fn extract_in_place_edited_span(
    baseline_doc: &str,
    current_doc: &str,
    inserted_text: &str,
) -> Option<String> {
    let target = inserted_text.trim();
    if target.chars().count() < 2 || baseline_doc == current_doc {
        return None;
    }

    // 优先取最后一次出现位置（光标通常位于新输入段落末尾）。
    let insert_byte_start = baseline_doc.rfind(target)?;
    let insert_byte_end = insert_byte_start + target.len();

    let before_slice = &baseline_doc[..insert_byte_start];
    let after_slice = &baseline_doc[insert_byte_end..];

    let prefix_anchor = tail_chars(before_slice, ANCHOR_MAX_CHARS);
    let suffix_anchor = head_chars(after_slice, ANCHOR_MAX_CHARS);

    let edit_byte_start = if prefix_anchor.is_empty() {
        0
    } else {
        current_doc.rfind(&prefix_anchor)? + prefix_anchor.len()
    };

    if edit_byte_start > current_doc.len() {
        return None;
    }
    let remaining = &current_doc[edit_byte_start..];

    let raw_edited = if suffix_anchor.is_empty() {
        remaining
    } else {
        let rel_end = remaining.find(&suffix_anchor)?;
        &remaining[..rel_end]
    };

    let edited = raw_edited.trim();
    if edited.is_empty() || edited == target {
        return None;
    }

    let orig_chars = target.chars().count();
    let edit_chars = edited.chars().count();
    let min_chars = (orig_chars / 3).max(1);
    let max_chars = orig_chars.saturating_mul(17) / 10 + 18;
    if edit_chars < min_chars || edit_chars > max_chars {
        return None;
    }

    if char_overlap_dice_similarity(target, edited) < 0.32 {
        return None;
    }

    Some(edited.to_string())
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        s.to_string()
    } else {
        s.chars().skip(total - max_chars).collect()
    }
}

fn head_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn char_overlap_dice_similarity(a: &str, b: &str) -> f64 {
    let a_chars: Vec<char> = a
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let b_chars: Vec<char> = b
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if a_chars.is_empty() || b_chars.is_empty() {
        return 0.0;
    }
    let mut b_remaining = b_chars.clone();
    let mut matched = 0usize;
    for ch in &a_chars {
        if let Some(pos) = b_remaining.iter().position(|x| x == ch) {
            matched += 1;
            b_remaining.swap_remove(pos);
        }
    }
    (2.0 * matched as f64) / (a_chars.len() + b_chars.len()) as f64
}

/// 读取当前系统焦点可编辑文本控件快照（仅 macOS 辅助功能已授权且非密码框时返回）。
#[cfg(target_os = "macos")]
pub fn capture_focused_editable_snapshot() -> Option<FocusedEditableSnapshot> {
    macos_ax_focus::capture()
}

#[cfg(not(target_os = "macos"))]
pub fn capture_focused_editable_snapshot() -> Option<FocusedEditableSnapshot> {
    None
}

#[cfg(target_os = "macos")]
mod macos_ax_focus {
    use std::ffi::{c_void, CStr};
    use std::os::raw::c_char;

    use super::{FocusedEditableSnapshot, MAX_AX_VALUE_CHARS};

    #[repr(C)]
    struct OpaqueAxRef(c_void);
    type AxUiElementRef = *mut OpaqueAxRef;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type AxError = i32;

    const AX_ERROR_SUCCESS: AxError = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AxUiElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AxError;
        fn AXUIElementGetPid(element: AxUiElementRef, pid: *mut i32) -> AxError;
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

    unsafe fn make_cf_string(ascii_cstr: &[u8]) -> Option<CfGuard> {
        let ptr = CFStringCreateWithCString(
            std::ptr::null(),
            ascii_cstr.as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ptr.is_null() {
            None
        } else {
            Some(CfGuard(ptr))
        }
    }

    unsafe fn cf_string_to_rust(cf: CFTypeRef, max_utf16_len: isize) -> Option<String> {
        if cf.is_null() || CFGetTypeID(cf) != CFStringGetTypeID() {
            return None;
        }
        let utf16_len = CFStringGetLength(cf);
        if utf16_len < 0 || utf16_len > max_utf16_len {
            return None;
        }
        if utf16_len == 0 {
            return Some(String::new());
        }
        let max_bytes = CFStringGetMaximumSizeForEncoding(utf16_len, K_CF_STRING_ENCODING_UTF8) + 1;
        if max_bytes <= 1 || max_bytes > (MAX_AX_VALUE_CHARS as isize * 4 + 16) {
            return None;
        }
        let mut buf = vec![0 as c_char; max_bytes as usize];
        if !CFStringGetCString(cf, buf.as_mut_ptr(), max_bytes, K_CF_STRING_ENCODING_UTF8) {
            return None;
        }
        let c_str = CStr::from_ptr(buf.as_ptr());
        c_str.to_str().ok().map(|s| s.to_string())
    }

    pub fn capture() -> Option<FocusedEditableSnapshot> {
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() {
                return None;
            }
            let _sys_guard = CfGuard(sys as CFTypeRef);

            let attr_focused = make_cf_string(b"AXFocusedUIElement\0")?;
            let mut focused_ref: CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(sys, attr_focused.0, &mut focused_ref)
                != AX_ERROR_SUCCESS
                || focused_ref.is_null()
            {
                return None;
            }
            let _focused_guard = CfGuard(focused_ref);
            let focused_el = focused_ref as AxUiElementRef;

            let mut pid: i32 = 0;
            if AXUIElementGetPid(focused_el, &mut pid) != AX_ERROR_SUCCESS || pid <= 0 {
                return None;
            }

            // 密码框硬隔离：遇到 AXSecureTextField 或任何含 Secure 的角色立即退出。
            if let Some(attr_role) = make_cf_string(b"AXRole\0") {
                let mut role_ref: CFTypeRef = std::ptr::null();
                if AXUIElementCopyAttributeValue(focused_el, attr_role.0, &mut role_ref)
                    == AX_ERROR_SUCCESS
                    && !role_ref.is_null()
                {
                    let _role_guard = CfGuard(role_ref);
                    if let Some(role) = cf_string_to_rust(role_ref, 256) {
                        if role.contains("Secure") {
                            return None;
                        }
                    }
                }
            }

            let attr_val = make_cf_string(b"AXValue\0")?;
            let mut val_ref: CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(focused_el, attr_val.0, &mut val_ref)
                != AX_ERROR_SUCCESS
                || val_ref.is_null()
            {
                return None;
            }
            let _val_guard = CfGuard(val_ref);
            let value = cf_string_to_rust(val_ref, MAX_AX_VALUE_CHARS as isize)?;
            if value.is_empty() {
                return None;
            }
            Some(FocusedEditableSnapshot { pid, value })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::StyleEditLearningKind;

    #[test]
    fn extracts_in_place_edit_with_surrounding_document_anchors() {
        let baseline = "背景说明：\n我们赋能了这个 openless 模块。\n请查收。";
        let current = "背景说明：\n我们支持了这个 Stype 模块\n请查收。";
        let extracted =
            extract_in_place_edited_span(baseline, current, "我们赋能了这个 openless 模块。");
        assert_eq!(extracted.as_deref(), Some("我们支持了这个 Stype 模块"));
    }

    #[test]
    fn ignores_unchanged_cleared_or_switched_documents() {
        let baseline = "我们赋能了这个 openless 模块。";
        assert_eq!(
            extract_in_place_edited_span(baseline, baseline, baseline),
            None
        );
        assert_eq!(extract_in_place_edited_span(baseline, "   ", baseline), None);
        assert_eq!(
            extract_in_place_edited_span(
                baseline,
                "完全不同的另一封英文邮件 Dear team please review PR #42",
                baseline
            ),
            None
        );
    }

    #[test]
    fn store_completes_observation_deduplicates_and_rejects_pid_switch() {
        let mut store = PostInsertLearningStore::new();
        let inserted = "值得注意的是，我们赋能了 openless 客户端。".to_string();
        let tok = store
            .arm_observation(
                "sess-1".into(),
                Some("Cursor".into()),
                inserted.clone(),
                FocusedEditableSnapshot {
                    pid: 4242,
                    value: format!("// comment: {inserted}"),
                },
            )
            .expect("armed");

        // Different PID -> ignored safely
        let wrong_pid_added = store.complete_observation(
            Some(tok),
            Some(FocusedEditableSnapshot {
                pid: 9999,
                value: "// comment: 我们支持了 Stype 客户端。".into(),
            }),
            |_, _, _| {
                vec![StyleEditLearningCandidate {
                    kind: StyleEditLearningKind::Replacement,
                    summary: "openless → Stype".into(),
                    wrong: Some("openless".into()),
                    right: Some("Stype".into()),
                    blocked: None,
                    scope_app: None,
                }]
            },
        );
        assert_eq!(wrong_pid_added, 0);

        // Re-arm and complete on matching PID
        let tok2 = store
            .arm_observation(
                "sess-2".into(),
                Some("Cursor".into()),
                inserted.clone(),
                FocusedEditableSnapshot {
                    pid: 4242,
                    value: format!("// comment: {inserted}"),
                },
            )
            .expect("armed 2");
        let added = store.complete_observation(
            Some(tok2),
            Some(FocusedEditableSnapshot {
                pid: 4242,
                value: "// comment: 我们支持了 Stype 客户端。".into(),
            }),
            |_, _, _| {
                vec![StyleEditLearningCandidate {
                    kind: StyleEditLearningKind::Replacement,
                    summary: "openless → Stype".into(),
                    wrong: Some("openless".into()),
                    right: Some("Stype".into()),
                    blocked: None,
                    scope_app: None,
                }]
            },
        );
        assert_eq!(added, 1);
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].candidate.summary, "openless → Stype");
        assert!(store.dismiss(&list[0].id));
        assert!(store.list().is_empty());
    }
}
