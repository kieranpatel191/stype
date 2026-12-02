//! Clean-Room 端侧音频条件上下文编排器（AcLLM End-Side Context Composer）。
//!
//! 吸收前沿端侧 AcLLM（Audio-Conditioned LLM）三大上下文槽位精髓并结合 Stype 隐私边界：
//! 1. **光标前文锚点（`lr_context`）**：通过 macOS 辅助功能零剪贴板读取当前输入框光标紧邻的前文（`<= 64` 字），
//!    严格跳过 `AXSecureTextField` 密码框与超长文档，零隐私泄漏；
//! 2. **最近改字记忆（`user_modify`）**：注入用户近期在原位微调确认过的专名修正（`误识词 -> 正确词`）；
//! 3. **应用词库与活跃代码符号（`rag_words`）**：注入当前应用高频词库与 IDE 实时代码符号雷达。

use std::collections::HashSet;

/// 控制喂给本地 Qwen3-ASR `qwen_set_prompt` 的总字符上限，防止挤占音频解码注意力窗口。
const MAX_ACLLM_PROMPT_CHARS: usize = 320;
const MAX_CURSOR_PREFIX_CHARS: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcLlmContextBundle {
    pub prompt: Option<String>,
    pub cursor_prefix_chars: usize,
    pub user_modify_count: usize,
    pub hotword_count: usize,
}

/// 组装端侧离线识别上下文 Prompt（零原始隐私日志输出）。
pub fn compose_acllm_prompt(
    cursor_prefix: Option<&str>,
    user_modifications: &[(String, String)],
    hotwords: &[String],
) -> AcLlmContextBundle {
    let mut parts: Vec<String> = Vec::new();
    let mut used_chars = 0usize;
    let mut seen_terms = HashSet::new();

    // 1. 最近用户改字与高频纠错对（最高优先级：直接纠正个人口音/专名误识）
    let mut modify_items = Vec::new();
    for (wrong, right) in user_modifications {
        let w = wrong.trim();
        let r = right.trim();
        if w.is_empty() || r.is_empty() || w == r {
            continue;
        }
        let key = r.to_lowercase();
        if !seen_terms.insert(key) {
            continue;
        }
        let token = format!("{r}");
        if used_chars + token.chars().count() + 2 > 110 {
            break;
        }
        used_chars += token.chars().count() + 2;
        modify_items.push(token);
        if modify_items.len() >= 10 {
            break;
        }
    }
    let user_modify_count = modify_items.len();

    // 2. 应用词库 + IDE 代码符号热词（RAG Hotwords）
    let mut hotword_items = Vec::new();
    for phrase in hotwords {
        let clean = phrase.trim();
        if clean.is_empty() || clean.chars().count() > 32 {
            continue;
        }
        let key = clean.to_lowercase();
        if !seen_terms.insert(key) {
            continue;
        }
        let len = clean.chars().count();
        if used_chars + len + 2 > 220 {
            break;
        }
        used_chars += len + 2;
        hotword_items.push(clean.to_string());
        if hotword_items.len() >= 24 {
            break;
        }
    }
    let hotword_count = hotword_items.len();

    let mut merged_vocab = modify_items;
    merged_vocab.extend(hotword_items);
    if !merged_vocab.is_empty() {
        parts.push(merged_vocab.join("，"));
    }

    // 3. 光标紧邻前文（辅助代词、领域语境与连续标点衔接）
    let mut cursor_prefix_chars = 0usize;
    if let Some(raw_ctx) = cursor_prefix {
        let normalized: String = raw_ctx
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let trimmed = normalized.trim();
        if !trimmed.is_empty() {
            let total_c = trimmed.chars().count();
            let budget_left = MAX_ACLLM_PROMPT_CHARS.saturating_sub(used_chars + 4);
            let keep_c = MAX_CURSOR_PREFIX_CHARS.min(budget_left);
            if keep_c >= 4 {
                let tail: String = trimmed
                    .chars()
                    .skip(total_c.saturating_sub(keep_c))
                    .collect();
                cursor_prefix_chars = tail.chars().count();
                parts.push(tail);
            }
        }
    }

    let joined = parts.join("。").trim().to_string();
    AcLlmContextBundle {
        prompt: if joined.is_empty() { None } else { Some(joined) },
        cursor_prefix_chars,
        user_modify_count,
        hotword_count,
    }
}

/// 在 macOS 上通过辅助功能零剪贴板读取当前焦点可编辑控件光标前方的紧邻文本。
/// 严格跳过 `AXSecureTextField` 密码框与超长文档。
#[cfg(target_os = "macos")]
pub fn capture_safe_cursor_prefix(max_chars: usize) -> Option<String> {
    macos_ax_cursor::read_focused_cursor_prefix(max_chars)
}

#[cfg(not(target_os = "macos"))]
pub fn capture_safe_cursor_prefix(_max_chars: usize) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
mod macos_ax_cursor {
    use std::ffi::c_void;
    use std::ptr;

    use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
    use core_foundation::string::{CFString, CFStringRef as CfStringTypedRef};

    #[repr(C)]
    struct OpaqueAxRef(c_void);
    type AxUiElementRef = *mut OpaqueAxRef;
    type RawCFStringRef = *const c_void;
    type AXValueRef = *const c_void;
    type AXError = i32;

    const K_AX_ERROR_SUCCESS: AXError = 0;
    const K_AX_VALUE_CFRANGE_TYPE: u32 = 4;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CFRange {
        location: isize,
        length: isize,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXUIElementCreateSystemWide() -> AxUiElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AxUiElementRef,
            attribute: RawCFStringRef,
            value: *mut CFTypeRef,
        ) -> AXError;
        fn AXValueGetValue(value: AXValueRef, the_type: u32, value_ptr: *mut c_void) -> bool;
    }

    fn copy_string_attr(element: AxUiElementRef, attr: &str) -> Option<String> {
        let cf_attr = CFString::new(attr);
        let mut raw: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(
                element,
                cf_attr.as_concrete_TypeRef().cast::<c_void>(),
                &mut raw,
            )
        };
        if err != K_AX_ERROR_SUCCESS || raw.is_null() {
            return None;
        }
        let cf_str = unsafe { CFString::wrap_under_create_rule(raw as CfStringTypedRef) };
        Some(cf_str.to_string())
    }

    fn copy_selected_range(element: AxUiElementRef) -> Option<CFRange> {
        let cf_attr = CFString::new("AXSelectedTextRange");
        let mut raw: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(
                element,
                cf_attr.as_concrete_TypeRef().cast::<c_void>(),
                &mut raw,
            )
        };
        if err != K_AX_ERROR_SUCCESS || raw.is_null() {
            return None;
        }
        let mut range = CFRange::default();
        let ok = unsafe {
            AXValueGetValue(
                raw as AXValueRef,
                K_AX_VALUE_CFRANGE_TYPE,
                (&mut range as *mut CFRange).cast::<c_void>(),
            )
        };
        unsafe { CFRelease(raw) };
        if ok && range.location >= 0 {
            Some(range)
        } else {
            None
        }
    }

    pub fn read_focused_cursor_prefix(max_chars: usize) -> Option<String> {
        if max_chars == 0 || unsafe { !AXIsProcessTrusted() } {
            return None;
        }
        let sys_wide = unsafe { AXUIElementCreateSystemWide() };
        if sys_wide.is_null() {
            return None;
        }
        let attr_focused = CFString::new("AXFocusedUIElement");
        let mut focused: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(
                sys_wide,
                attr_focused.as_concrete_TypeRef().cast::<c_void>(),
                &mut focused,
            )
        };
        unsafe { CFRelease(sys_wide.cast::<c_void>()) };
        if err != K_AX_ERROR_SUCCESS || focused.is_null() {
            return None;
        }

        let elem = focused.cast_mut().cast::<OpaqueAxRef>();
        let role = copy_string_attr(elem, "AXRole").unwrap_or_default();
        let subrole = copy_string_attr(elem, "AXSubrole").unwrap_or_default();
        if role == "AXSecureTextField" || subrole == "AXSecureTextField" {
            unsafe { CFRelease(focused) };
            return None;
        }

        let value = copy_string_attr(elem, "AXValue");
        let range = copy_selected_range(elem);
        unsafe { CFRelease(focused) };

        let text = value?;
        if text.is_empty() || text.len() > 16_384 {
            return None;
        }

        // macOS CFRange location is UTF-16 code units; convert safely up to caret!
        let prefix = if let Some(r) = range {
            let target_u16 = r.location as usize;
            let mut u16_acc = 0usize;
            let mut byte_end = text.len();
            for (idx, ch) in text.char_indices() {
                if u16_acc >= target_u16 {
                    byte_end = idx;
                    break;
                }
                u16_acc += ch.len_utf16();
            }
            &text[..byte_end]
        } else {
            text.as_str()
        };

        let trimmed = prefix.trim();
        if trimmed.is_empty() {
            return None;
        }
        let count = trimmed.chars().count();
        let out: String = trimmed.chars().skip(count.saturating_sub(max_chars)).collect();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_budgeted_acllm_prompt_with_dedup_and_cursor_tail() {
        let edits = vec![
            ("扣得".to_string(), "Claude".to_string()),
            ("苏帕贝斯".to_string(), "Supabase".to_string()),
        ];
        let hotwords = vec![
            "Claude".to_string(), // duplicate of edit target -> deduped
            "SessionTraceDag".to_string(),
            "TailVadProbe".to_string(),
        ];
        let cursor = Some("我们在重构端侧离线语音模块，接下来检查一下");
        let bundle = compose_acllm_prompt(cursor, &edits, &hotwords);
        let p = bundle.prompt.expect("prompt generated");
        assert!(p.contains("Claude"));
        assert!(p.contains("Supabase"));
        assert!(p.contains("SessionTraceDag"));
        assert!(p.contains("接下来检查一下"));
        assert_eq!(bundle.user_modify_count, 2);
        assert_eq!(bundle.hotword_count, 2);
        assert!(p.chars().count() <= MAX_ACLLM_PROMPT_CHARS);
    }

    #[test]
    fn returns_none_when_all_acllm_slots_are_empty() {
        let bundle = compose_acllm_prompt(Some("   "), &[], &[]);
        assert!(bundle.prompt.is_none());
        assert_eq!(bundle.cursor_prefix_chars, 0);
    }
}
