//! Live clipboard context anchor during active dictation (`Listening` phase).
//!
//! Privacy & safety invariants:
//! 1. Pre-existing clipboard contents before `begin_session` are NEVER read into
//!    prompts — only a lightweight change-count + text fingerprint baseline is recorded.
//! 2. Only text newly copied by the user *during* the active recording (`Cmd+C` / `Ctrl+C`)
//!    is eligible, while Stype's own insertion writes and clipboard restores are ignored.
//! 3. Common secrets (PEM private keys, Bearer tokens, API keys `sk-*` / `ghp_*` /
//!    `github_pat_*` / `AKIA*` / `AIza*` / JWTs) are redacted locally in memory before
//!    storing or attaching to any LLM prompt.
//! 4. Leaf module rule: depends ONLY on std / `uuid::Uuid` / platform clipboard.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

use uuid::Uuid;

/// Maximum characters attached from a newly copied reference snippet.
pub const MAX_LIVE_CLIPBOARD_CHARS: usize = 1800;

/// Minimum non-whitespace character count to treat a copy as meaningful reference context.
const MIN_LIVE_CLIPBOARD_CHARS: usize = 2;

/// Maximum number of recent self-written clipboard fingerprints retained to avoid
/// mistaking rapid back-to-back dictation pasteboard writes for a user `Cmd+C`.
const MAX_RECENT_SELF_FINGERPRINTS: usize = 8;

#[derive(Debug, Clone, Default)]
pub struct LiveClipboardBaseline {
    pub last_seen_change_count: Option<isize>,
    pub baseline_fingerprint: Option<u64>,
    pub baseline_image_dimensions: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveClipboardPollUpdate {
    Text,
    Image,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveClipboardCapture {
    pub sanitized_text: Option<String>,
    pub image_dimensions: Option<(usize, usize)>,
}

#[derive(Debug, Default)]
pub struct LiveClipboardTracker {
    active_session_id: Option<Uuid>,
    baseline: LiveClipboardBaseline,
    captured_sanitized: Option<String>,
    captured_image_dims: Option<(usize, usize)>,
    recent_self_fingerprints: VecDeque<u64>,
}

impl LiveClipboardTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record baseline at the start of a dictation session without retaining plaintext.
    pub fn begin_session(&mut self, session_id: Uuid) {
        let change_count = current_pasteboard_change_count();
        let baseline_fingerprint = read_clipboard_plain_text()
            .as_deref()
            .and_then(normalized_text_fingerprint);
        let baseline_image_dimensions = if baseline_fingerprint.is_none() {
            read_clipboard_image_dimensions()
        } else {
            None
        };
        self.active_session_id = Some(session_id);
        self.baseline = LiveClipboardBaseline {
            last_seen_change_count: change_count,
            baseline_fingerprint,
            baseline_image_dimensions,
        };
        self.captured_sanitized = None;
        self.captured_image_dims = None;
    }

    /// Record text that Stype itself is writing to the clipboard (`inserter.insert` / `copy_fallback`)
    /// so an overlapping rapid-dictation session never mistakes it for a user `Cmd+C`.
    pub fn note_self_clipboard_write(&mut self, text: &str) {
        let Some(fp) = normalized_text_fingerprint(text) else {
            return;
        };
        if self.recent_self_fingerprints.contains(&fp) {
            return;
        }
        if self.recent_self_fingerprints.len() >= MAX_RECENT_SELF_FINGERPRINTS {
            self.recent_self_fingerprints.pop_front();
        }
        self.recent_self_fingerprints.push_back(fp);
    }

    /// Poll the OS clipboard once while `session_id` is in `Listening`.
    /// Returns `Some(update)` if a new user-copied text or screenshot was captured.
    pub fn poll_once(&mut self, session_id: Uuid) -> Option<LiveClipboardPollUpdate> {
        if self.active_session_id != Some(session_id) {
            return None;
        }

        let mut pasteboard_changed = false;
        if let Some(current_cc) = current_pasteboard_change_count() {
            if self.baseline.last_seen_change_count == Some(current_cc) {
                return None;
            }
            self.baseline.last_seen_change_count = Some(current_cc);
            pasteboard_changed = true;
        }

        if let Some(raw_text) = read_clipboard_plain_text() {
            if let Some(sanitized) = evaluate_candidate_copy(
                &raw_text,
                self.baseline.baseline_fingerprint,
                &self.recent_self_fingerprints,
            ) {
                if self.captured_sanitized.as_deref() != Some(sanitized.as_str()) {
                    self.captured_sanitized = Some(sanitized);
                    return Some(LiveClipboardPollUpdate::Text);
                }
                return None;
            }
        }

        if let Some((w, h)) = read_clipboard_image_dimensions() {
            let is_new_image = pasteboard_changed
                || self.baseline.baseline_image_dimensions != Some((w, h));
            if is_new_image && w > 0 && h > 0 && self.captured_image_dims != Some((w, h)) {
                self.captured_image_dims = Some((w, h));
                return Some(LiveClipboardPollUpdate::Image);
            }
        }

        None
    }

    /// Perform one final lightweight check at recording stop and consume any captured reference.
    pub fn take_capture_for_session(&mut self, session_id: Uuid) -> LiveClipboardCapture {
        if self.active_session_id != Some(session_id) {
            return LiveClipboardCapture::default();
        }
        let _ = self.poll_once(session_id);
        self.active_session_id = None;
        LiveClipboardCapture {
            sanitized_text: self.captured_sanitized.take(),
            image_dimensions: self.captured_image_dims.take(),
        }
    }

    pub fn clear_if_session(&mut self, session_id: Uuid) {
        if self.active_session_id == Some(session_id) {
            self.active_session_id = None;
            self.captured_sanitized = None;
            self.captured_image_dims = None;
        }
    }

    /// Re-sync pasteboard changeCount after Stype's internal selection probe (`Cmd+C` + restore)
    /// completes so the restored clipboard is not mistaken for a manual user copy.
    pub fn sync_change_count_after_internal_probe(&mut self, session_id: Uuid) {
        if self.active_session_id == Some(session_id) {
            self.baseline.last_seen_change_count = current_pasteboard_change_count();
        }
    }
}

/// Evaluate whether `candidate` represents a genuine new user copy during recording,
/// returning a secret-redacted, length-bounded reference string when accepted.
pub fn evaluate_candidate_copy(
    candidate: &str,
    baseline_fingerprint: Option<u64>,
    recent_self_fingerprints: &VecDeque<u64>,
) -> Option<String> {
    let trimmed = candidate.trim();
    if trimmed.chars().count() < MIN_LIVE_CLIPBOARD_CHARS
        || trimmed.starts_with("__openless_qa_sentinel_")
    {
        return None;
    }
    let fp = normalized_text_fingerprint(trimmed)?;
    if baseline_fingerprint == Some(fp) {
        return None;
    }
    if recent_self_fingerprints.contains(&fp) {
        return None;
    }
    let sanitized = sanitize_live_clipboard_reference(trimmed);
    if sanitized.trim().is_empty() {
        return None;
    }
    Some(sanitized)
}

pub fn normalized_text_fingerprint(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    trimmed.hash(&mut hasher);
    Some(hasher.finish())
}

/// Redact sensitive credentials/keys and bound total length for safe prompt attachment.
pub fn sanitize_live_clipboard_reference(input: &str) -> String {
    let without_pem = redact_pem_blocks(input.trim());
    let without_bearer = redact_bearer_tokens(&without_pem);
    let redacted = redact_secret_tokens(&without_bearer);
    let collapsed = collapse_excessive_blank_lines(&redacted);
    truncate_with_marker(&collapsed, MAX_LIVE_CLIPBOARD_CHARS)
}

/// Append the sanitized recording-time clipboard reference at the tail of `style_system_prompt`
/// so Byte-0 static system instructions still hit LLM Prefix KV-Cache.
pub fn append_live_clipboard_reference_to_style_prompt(
    style_system_prompt: &str,
    sanitized_reference: &str,
) -> String {
    let trimmed_ref = sanitized_reference.trim();
    if trimmed_ref.is_empty() {
        return style_system_prompt.to_string();
    }
    let base = style_system_prompt.trim_end();
    format!(
        "{base}\n\n# 录音期新复制参考素材\n用户在本次口述录音期间新复制了以下参考内容（如报错信息、代码标识符、专有名词或上下文片段）。请仅在口述内容指代它（例如“这段报错”、“上面那个函数”、“把刚才复制的…”）或需要校对术语/标识符拼写时结合参考；除非用户明确要求引用，否则不要把整段参考素材原样照抄进输出：\n<copied_reference>\n{trimmed_ref}\n</copied_reference>"
    )
}

fn redact_pem_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(begin_idx) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..begin_idx]);
        let after_begin = &rest[begin_idx..];
        let header_end = after_begin.find('\n').unwrap_or(after_begin.len());
        let header_line = &after_begin[..header_end];
        if header_line.contains("PRIVATE KEY-----") {
            if let Some(end_marker_idx) = after_begin.find("-----END ") {
                let tail = &after_begin[end_marker_idx..];
                if let Some(close_idx) = tail.find("KEY-----") {
                    let skip = end_marker_idx + close_idx + "KEY-----".len();
                    out.push_str("[REDACTED_PRIVATE_KEY]");
                    rest = &after_begin[skip..];
                    continue;
                }
            }
            out.push_str("[REDACTED_PRIVATE_KEY]");
            return out;
        } else {
            let advance = "-----BEGIN ".len();
            out.push_str(&after_begin[..advance]);
            rest = &after_begin[advance..];
        }
    }
    out.push_str(rest);
    out
}

fn redact_bearer_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if idx + 7 <= bytes.len() && text.is_char_boundary(idx) && text.is_char_boundary(idx + 7) {
            let prefix = &text[idx..idx + 7];
            if prefix.eq_ignore_ascii_case("bearer ") {
                let prev_ok = idx == 0
                    || !text[..idx]
                        .chars()
                        .next_back()
                        .map(|c| c.is_ascii_alphanumeric())
                        .unwrap_or(false);
                if prev_ok {
                    let mut token_end = idx + 7;
                    while token_end < bytes.len() && is_bearer_token_byte(bytes[token_end]) {
                        token_end += 1;
                    }
                    if token_end - (idx + 7) >= 16 {
                        out.push_str(&text[idx..idx + 7]);
                        out.push_str("[REDACTED_TOKEN]");
                        idx = token_end;
                        continue;
                    }
                }
            }
        }
        let ch = text[idx..].chars().next().unwrap_or('\0');
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

fn is_bearer_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

fn redact_secret_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if is_token_byte(bytes[idx]) {
            let start = idx;
            while idx < bytes.len() && is_token_byte(bytes[idx]) {
                idx += 1;
            }
            let token = &text[start..idx];
            // Strip trailing punctuation like `.` before checking secret pattern
            let trimmed_token = token.trim_end_matches('.');
            let trailing_dots = &token[trimmed_token.len()..];
            if looks_like_secret_token(trimmed_token) {
                out.push_str("[REDACTED_SECRET]");
                out.push_str(trailing_dots);
            } else {
                out.push_str(token);
            }
        } else {
            let ch = text[idx..].chars().next().unwrap_or('\0');
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    out
}

fn looks_like_secret_token(token: &str) -> bool {
    let len = token.len();
    if len < 20 {
        return false;
    }
    if (token.starts_with("sk-") || token.starts_with("rk-")) && len >= 20 {
        return true;
    }
    if (token.starts_with("ghp_")
        || token.starts_with("gho_")
        || token.starts_with("ghs_")
        || token.starts_with("ghu_")
        || token.starts_with("github_pat_"))
        && len >= 24
    {
        return true;
    }
    if token.starts_with("glpat-") && len >= 20 {
        return true;
    }
    if (token.starts_with("xoxb-")
        || token.starts_with("xoxp-")
        || token.starts_with("xoxa-")
        || token.starts_with("xoxr-")
        || token.starts_with("xoxs-"))
        && len >= 20
    {
        return true;
    }
    if token.starts_with("AKIA")
        && len == 20
        && token
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return true;
    }
    if token.starts_with("AIza") && len >= 35 {
        return true;
    }
    if token.starts_with("eyJ") {
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() == 3
            && parts[0].len() >= 10
            && parts[1].starts_with("eyJ")
            && parts[1].len() >= 10
            && parts[2].len() >= 10
        {
            return true;
        }
    }
    false
}

fn collapse_excessive_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0usize;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                if !out.is_empty() {
                    out.push('\n');
                }
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line.trim_end());
        }
    }
    out
}

fn truncate_with_marker(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars).collect();
    format!("{}…[已截断]", cut.trim_end())
}

#[cfg(target_os = "macos")]
fn current_pasteboard_change_count() -> Option<isize> {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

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

#[cfg(not(target_os = "macos"))]
fn current_pasteboard_change_count() -> Option<isize> {
    None
}

fn read_clipboard_plain_text() -> Option<String> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_text().ok())
}

fn read_clipboard_image_dimensions() -> Option<(usize, usize)> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_image().ok())
        .map(|img| (img.width, img.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_preexisting_baseline_and_self_written_clipboard_entries() {
        let baseline_fp = normalized_text_fingerprint("pre-existing clipboard secret");
        let mut self_fps = VecDeque::new();
        self_fps.push_back(normalized_text_fingerprint("previous sentence output").unwrap());

        assert_eq!(
            evaluate_candidate_copy("pre-existing clipboard secret", baseline_fp, &self_fps),
            None
        );
        assert_eq!(
            evaluate_candidate_copy("  pre-existing clipboard secret  ", baseline_fp, &self_fps),
            None
        );
        assert_eq!(
            evaluate_candidate_copy("previous sentence output", baseline_fp, &self_fps),
            None
        );
        assert_eq!(
            evaluate_candidate_copy(
                "TypeError: Cannot read properties of undefined (reading 'map')",
                baseline_fp,
                &self_fps
            ),
            Some("TypeError: Cannot read properties of undefined (reading 'map')".to_string())
        );
    }

    #[test]
    fn redacts_api_keys_tokens_and_private_keys_without_corrupting_code_context() {
        let sample = concat!(
            "curl -H \"Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJlX3Rva2Vu\" \\\n",
            "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop \\\n",
            "GITHUB_TOKEN=ghp_1234567890abcdefghijklmnopqrstuv \\\n",
            "AWS_KEY=AKIAIOSFODNN7EXAMPLE \\\n",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtest\n-----END RSA PRIVATE KEY-----\n",
            "fn handle_request(user_id: &str) -> Result<(), AppError>"
        );
        let sanitized = sanitize_live_clipboard_reference(sample);
        assert!(!sanitized.contains("sk-proj-1234567890"));
        assert!(!sanitized.contains("ghp_1234567890"));
        assert!(!sanitized.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!sanitized.contains("MIIEpAIBAAKCAQEAtest"));
        assert!(sanitized.contains("Bearer [REDACTED_TOKEN]"));
        assert!(sanitized.contains("OPENAI_API_KEY=[REDACTED_SECRET]"));
        assert!(sanitized.contains("[REDACTED_PRIVATE_KEY]"));
        assert!(sanitized.contains("fn handle_request(user_id: &str) -> Result<(), AppError>"));
    }

    #[test]
    fn truncates_overlong_reference_on_char_boundary() {
        let long_cn = "报错堆栈行：数据库连接超时重试失败\n".repeat(200);
        let sanitized = sanitize_live_clipboard_reference(&long_cn);
        assert!(sanitized.ends_with("…[已截断]"));
        assert!(sanitized.chars().count() <= MAX_LIVE_CLIPBOARD_CHARS + 10);
    }

    #[test]
    fn appends_copied_reference_at_tail_preserving_byte_zero_prefix() {
        let base_prompt = "你是一个专业的语音输入润色引擎。\n只输出润色后的正文。";
        let combined = append_live_clipboard_reference_to_style_prompt(
            base_prompt,
            "error[E0382]: borrow of moved value: `session`",
        );
        assert!(combined.starts_with(base_prompt));
        assert!(combined.contains("<copied_reference>\nerror[E0382]: borrow of moved value: `session`\n</copied_reference>"));
    }

    #[test]
    fn rejects_internal_selection_probe_sentinel() {
        let self_fps = VecDeque::new();
        assert_eq!(
            evaluate_candidate_copy("__openless_qa_sentinel_0123456789abcdef__", None, &self_fps),
            None
        );
    }
}
