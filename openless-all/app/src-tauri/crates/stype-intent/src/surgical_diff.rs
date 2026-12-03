//! Token-level Surgical Voice Edit Diff Engine (Mixed CJK + Code/English).
//!
//! Produces human-readable contiguous `Equal` / `Delete` / `Insert` spans for the
//! Morphing Liquid Capsule's Red/Green Surgical Diff Preview before overwriting
//! user-selected text.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurgicalDiffKind {
    Equal,
    Delete,
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurgicalDiffSpan {
    pub kind: SurgicalDiffKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SurgicalDiffPreview {
    pub spans: Vec<SurgicalDiffSpan>,
    pub deleted_chars: usize,
    pub inserted_chars: usize,
    pub unchanged_chars: usize,
}

const MAX_DIFF_TOKENS: usize = 360;

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

/// Splits mixed Chinese/English/code text into fine-grained visual tokens:
/// - Each CJK ideograph is its own token so 1-char edits never mark an entire clause red;
/// - Contiguous ASCII/Latin words/identifiers (`FinalizeOrderGuard`, `350ms`, `v1.5.0`) stay intact;
/// - Contiguous spaces stay together; newlines and punctuation are discrete tokens.
pub fn tokenize_for_surgical_diff(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if is_cjk(ch) || ch == '\n' {
            tokens.push(ch.to_string());
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            let mut word = String::from(ch);
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '_' || next == '.' || next == '-' {
                    word.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(word);
        } else if ch.is_whitespace() {
            let mut ws = String::from(ch);
            while let Some(&next) = chars.peek() {
                if next.is_whitespace() && next != '\n' {
                    ws.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(ws);
        } else {
            tokens.push(ch.to_string());
        }
    }
    tokens
}

fn push_coalesced(spans: &mut Vec<SurgicalDiffSpan>, kind: SurgicalDiffKind, piece: &str) {
    if piece.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.kind == kind {
            last.text.push_str(piece);
            return;
        }
    }
    spans.push(SurgicalDiffSpan {
        kind,
        text: piece.to_string(),
    });
}

/// Computes a coalesced Red/Green inline diff between `original` and `proposed`.
/// Falls back to a prefix/suffix O(N) anchor diff when token count exceeds `MAX_DIFF_TOKENS`
/// so latency stays strictly `< 1ms` even on multi-page selections.
pub fn compute_surgical_diff(original: &str, proposed: &str) -> SurgicalDiffPreview {
    if original == proposed {
        let count = original.chars().count();
        return SurgicalDiffPreview {
            spans: if original.is_empty() {
                Vec::new()
            } else {
                vec![SurgicalDiffSpan {
                    kind: SurgicalDiffKind::Equal,
                    text: original.to_string(),
                }]
            },
            deleted_chars: 0,
            inserted_chars: 0,
            unchanged_chars: count,
        };
    }

    let orig_tokens = tokenize_for_surgical_diff(original);
    let prop_tokens = tokenize_for_surgical_diff(proposed);

    let mut spans = Vec::new();
    if orig_tokens.len() <= MAX_DIFF_TOKENS && prop_tokens.len() <= MAX_DIFF_TOKENS {
        let n = orig_tokens.len();
        let m = prop_tokens.len();
        let mut dp = vec![0u16; (n + 1) * (m + 1)];
        let stride = m + 1;

        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * stride + j] = if orig_tokens[i] == prop_tokens[j] {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }

        let mut i = 0;
        let mut j = 0;
        while i < n && j < m {
            if orig_tokens[i] == prop_tokens[j] {
                push_coalesced(&mut spans, SurgicalDiffKind::Equal, &orig_tokens[i]);
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                push_coalesced(&mut spans, SurgicalDiffKind::Delete, &orig_tokens[i]);
                i += 1;
            } else {
                push_coalesced(&mut spans, SurgicalDiffKind::Insert, &prop_tokens[j]);
                j += 1;
            }
        }
        while i < n {
            push_coalesced(&mut spans, SurgicalDiffKind::Delete, &orig_tokens[i]);
            i += 1;
        }
        while j < m {
            push_coalesced(&mut spans, SurgicalDiffKind::Insert, &prop_tokens[j]);
            j += 1;
        }
    } else {
        // Fast O(N) common prefix + suffix anchor for very long selections
        let mut prefix = 0;
        let max_pref = orig_tokens.len().min(prop_tokens.len());
        while prefix < max_pref && orig_tokens[prefix] == prop_tokens[prefix] {
            prefix += 1;
        }
        let mut orig_end = orig_tokens.len();
        let mut prop_end = prop_tokens.len();
        while orig_end > prefix
            && prop_end > prefix
            && orig_tokens[orig_end - 1] == prop_tokens[prop_end - 1]
        {
            orig_end -= 1;
            prop_end -= 1;
        }
        for tok in &orig_tokens[..prefix] {
            push_coalesced(&mut spans, SurgicalDiffKind::Equal, tok);
        }
        for tok in &orig_tokens[prefix..orig_end] {
            push_coalesced(&mut spans, SurgicalDiffKind::Delete, tok);
        }
        for tok in &prop_tokens[prefix..prop_end] {
            push_coalesced(&mut spans, SurgicalDiffKind::Insert, tok);
        }
        for tok in &orig_tokens[orig_end..] {
            push_coalesced(&mut spans, SurgicalDiffKind::Equal, tok);
        }
    }

    let mut deleted_chars = 0usize;
    let mut inserted_chars = 0usize;
    let mut unchanged_chars = 0usize;
    for span in &spans {
        let len = span.text.chars().count();
        match span.kind {
            SurgicalDiffKind::Equal => unchanged_chars += len,
            SurgicalDiffKind::Delete => deleted_chars += len,
            SurgicalDiffKind::Insert => inserted_chars += len,
        }
    }

    SurgicalDiffPreview {
        spans,
        deleted_chars,
        inserted_chars,
        unchanged_chars,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surgical_diff_highlights_exact_changed_chinese_and_identifier_spans() {
        let orig = "请让小李在下午 4 点前提交 FinalizeGuard 方案。";
        let prop = "请让小张在下午 5 点前提交 FinalizeOrderGuard 方案。";
        let diff = compute_surgical_diff(orig, prop);

        assert!(diff.deleted_chars > 0);
        assert!(diff.inserted_chars > 0);
        assert!(diff.unchanged_chars > 10);

        let reconstructed_prop: String = diff
            .spans
            .iter()
            .filter(|s| s.kind != SurgicalDiffKind::Delete)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_prop, prop);

        let reconstructed_orig: String = diff
            .spans
            .iter()
            .filter(|s| s.kind != SurgicalDiffKind::Insert)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_orig, orig);
    }

    #[test]
    fn surgical_diff_handles_identical_strings_cleanly() {
        let text = "Keep everything intact.";
        let diff = compute_surgical_diff(text, text);
        assert_eq!(diff.deleted_chars, 0);
        assert_eq!(diff.inserted_chars, 0);
        assert_eq!(diff.spans.len(), 1);
        assert_eq!(diff.spans[0].kind, SurgicalDiffKind::Equal);
    }
}
