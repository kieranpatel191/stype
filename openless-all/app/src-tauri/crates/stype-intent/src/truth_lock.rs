//! Semantic Truth Lock™ & X-Ray Token Diff Engine.
//!
//! Deterministically verifies that LLM polishing never silently mutates or drops:
//! 1. Numeric values (Arabic digits, decimals, percentages, spoken Chinese numbers)
//! 2. Negation polarity ("不要", "禁止", "绝不", "never", "without", etc.)
//! 3. Locked personal lexicon entities
//! And produces a compact token-level diff stream (`Equal` / `Delete` / `Insert`).

use std::sync::OnceLock;

use regex::Regex;
use stype_domain::{
    DiffOp, DiffSegment, TruthAnchor, TruthAnchorKind, TruthLockAuditResult, TruthLockSummaryStatus,
};

const STRONG_NEGATIONS: &[&str] = &[
    "不要",
    "禁止",
    "绝不",
    "不能",
    "不可",
    "切勿",
    "严禁",
    "别",
    "never",
    "without",
    "don't",
    "do not",
    "must not",
];

const ANY_NEGATION_MARKERS: &[&str] = &[
    "不", "未", "勿", "无", "非", "没", "别", "禁", "免", "否", "never", "not", "no", "without",
    "don't", "cannot", "can't",
];

pub fn audit_truth_lock_and_diff(
    raw_input: &str,
    final_output: &str,
    locked_terms: &[String],
    is_translation: bool,
) -> TruthLockAuditResult {
    let diff_segments = compute_compact_diff(raw_input, final_output);

    if raw_input.trim() == final_output.trim() {
        return TruthLockAuditResult {
            status: TruthLockSummaryStatus::Verified,
            locked_anchors: Vec::new(),
            missing_numbers: Vec::new(),
            missing_locked_terms: Vec::new(),
            negation_dropped: false,
            diff_segments,
        };
    }

    let mut locked_anchors = Vec::new();
    let mut missing_numbers = Vec::new();
    let final_norm_numbers = extract_normalized_numbers(final_output);

    for (raw_tok, norm_val) in extract_raw_and_normalized_numbers(raw_input) {
        locked_anchors.push(TruthAnchor {
            kind: TruthAnchorKind::Numeric,
            raw_token: raw_tok.clone(),
            normalized_value: norm_val.clone(),
        });
        if !final_norm_numbers.contains(&norm_val)
            && !final_output.contains(&raw_tok)
            && !is_token_replaced_by_phonetic_translit(&raw_tok, &diff_segments)
        {
            missing_numbers.push(raw_tok);
        }
    }

    let mut missing_locked_terms = Vec::new();
    if !is_translation {
        let final_lower = final_output.to_lowercase();
        for term in locked_terms {
            let trimmed = term.trim();
            if trimmed.is_empty() {
                continue;
            }
            locked_anchors.push(TruthAnchor {
                kind: TruthAnchorKind::LockedTerm,
                raw_token: trimmed.to_string(),
                normalized_value: trimmed.to_lowercase(),
            });
            if !final_lower.contains(&trimmed.to_lowercase()) {
                missing_locked_terms.push(trimmed.to_string());
            }
        }
    }

    let mut negation_dropped = false;
    if !is_translation {
        let raw_lower = raw_input.to_lowercase();
        let final_lower = final_output.to_lowercase();
        let mut had_strong_neg = false;
        for neg in STRONG_NEGATIONS {
            if raw_lower.contains(neg) {
                had_strong_neg = true;
                locked_anchors.push(TruthAnchor {
                    kind: TruthAnchorKind::Negation,
                    raw_token: (*neg).to_string(),
                    normalized_value: (*neg).to_string(),
                });
                break;
            }
        }
        if had_strong_neg
            && !ANY_NEGATION_MARKERS
                .iter()
                .any(|marker| final_lower.contains(marker))
            && !has_phonetic_negation_replacement(&diff_segments)
        {
            negation_dropped = true;
        }
    }

    let status = if missing_numbers.is_empty() && missing_locked_terms.is_empty() && !negation_dropped
    {
        TruthLockSummaryStatus::Verified
    } else {
        TruthLockSummaryStatus::Warning
    };

    TruthLockAuditResult {
        status,
        locked_anchors,
        missing_numbers,
        missing_locked_terms,
        negation_dropped,
        diff_segments,
    }
}

fn is_token_replaced_by_phonetic_translit(raw_tok: &str, diff_segments: &[DiffSegment]) -> bool {
    // Pure Arabic digits (e.g. "15%", "310", "5") are concrete data anchors and never exempt.
    if raw_tok.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    for pair in diff_segments.windows(2) {
        if let [DiffSegment {
            op: DiffOp::Delete,
            text: del,
        }, DiffSegment {
            op: DiffOp::Insert,
            text: ins,
        }] = pair
        {
            if del.contains(raw_tok) && stype_lexicon::are_phonetically_or_translit_akin(del, ins) {
                return true;
            }
        }
    }
    false
}

fn has_phonetic_negation_replacement(diff_segments: &[DiffSegment]) -> bool {
    for pair in diff_segments.windows(2) {
        if let [DiffSegment {
            op: DiffOp::Delete,
            text: del,
        }, DiffSegment {
            op: DiffOp::Insert,
            text: ins,
        }] = pair
        {
            let del_has_neg = ANY_NEGATION_MARKERS.iter().any(|m| del.contains(m));
            if del_has_neg && stype_lexicon::are_phonetically_or_translit_akin(del, ins) {
                return true;
            }
        }
    }
    false
}

fn extract_raw_and_normalized_numbers(text: &str) -> Vec<(String, String)> {
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    let re = NUM_RE.get_or_init(|| {
        Regex::new(r"\d+(?:\.\d+)?%?|[零一二两三四五六七八九十百千万]{1,8}点半?|[零一二两三四五六七八九十百千万]{2,8}")
            .expect("valid number regex")
    });
    // Idioms / common non-numeric words containing Chinese numerals that must NOT be treated as data numbers:
    const IDIOM_SKIP: &[&str] = &[
        "一定", "一起", "一下", "一些", "一点", "一般", "一直", "一样", "一旦", "一会", "一会儿",
        "一面", "一边", "一共", "一切", "一致", "再三", "万一", "十分", "千万", "百忙",
    ];

    let mut out = Vec::new();
    for m in re.find_iter(text) {
        let tok = m.as_str();
        if IDIOM_SKIP.contains(&tok) {
            continue;
        }
        if let Some(norm) = normalize_number_token(tok) {
            if !out.iter().any(|(_, existing)| existing == &norm) {
                out.push((tok.to_string(), norm));
            }
        }
    }
    out
}

fn extract_normalized_numbers(text: &str) -> Vec<String> {
    extract_raw_and_normalized_numbers(text)
        .into_iter()
        .map(|(_, norm)| norm)
        .collect()
}

fn normalize_number_token(tok: &str) -> Option<String> {
    let trimmed = tok.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().next().map(|b| b.is_ascii_digit()).unwrap_or(false) {
        let stripped_pct = trimmed.trim_end_matches('%');
        if let Ok(val) = stripped_pct.parse::<f64>() {
            if trimmed.ends_with('%') {
                return Some(format!("{val}%"));
            }
            return Some(format!("{val}"));
        }
        return Some(trimmed.to_string());
    }

    if let Some(prefix) = trimmed.strip_suffix("点半") {
        let hour = parse_simple_chinese_int(prefix)?;
        return Some(format!("{hour}:30"));
    }
    if let Some(prefix) = trimmed.strip_suffix('点') {
        let hour = parse_simple_chinese_int(prefix)?;
        return Some(format!("{hour}"));
    }

    let val = parse_simple_chinese_int(trimmed)?;
    Some(format!("{val}"))
}

fn parse_simple_chinese_int(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut total = 0u64;
    let mut current = 0u64;
    let mut saw_any = false;

    for ch in s.chars() {
        match ch {
            '零' => {
                saw_any = true;
            }
            '一' => {
                current = 1;
                saw_any = true;
            }
            '二' | '两' => {
                current = 2;
                saw_any = true;
            }
            '三' => {
                current = 3;
                saw_any = true;
            }
            '四' => {
                current = 4;
                saw_any = true;
            }
            '五' => {
                current = 5;
                saw_any = true;
            }
            '六' => {
                current = 6;
                saw_any = true;
            }
            '七' => {
                current = 7;
                saw_any = true;
            }
            '八' => {
                current = 8;
                saw_any = true;
            }
            '九' => {
                current = 9;
                saw_any = true;
            }
            '十' => {
                total += (if current == 0 { 1 } else { current }) * 10;
                current = 0;
                saw_any = true;
            }
            '百' => {
                total += (if current == 0 { 1 } else { current }) * 100;
                current = 0;
                saw_any = true;
            }
            '千' => {
                total += (if current == 0 { 1 } else { current }) * 1_000;
                current = 0;
                saw_any = true;
            }
            '万' => {
                total = (total + if current == 0 { 1 } else { current }) * 10_000;
                current = 0;
                saw_any = true;
            }
            _ => return None,
        }
    }
    if !saw_any {
        None
    } else {
        Some(total + current)
    }
}

/// Computes a merged token-level LCS diff suitable for inline X-Ray highlighting.
/// Caps token matrix at 320 tokens per side for `< 1ms` deterministic latency.
pub fn compute_compact_diff(before: &str, after: &str) -> Vec<DiffSegment> {
    let a = tokenize_for_diff(before);
    let b = tokenize_for_diff(after);
    if a == b {
        return if after.is_empty() {
            Vec::new()
        } else {
            vec![DiffSegment {
                op: DiffOp::Equal,
                text: after.to_string(),
            }]
        };
    }
    if a.len() > 320 || b.len() > 320 {
        return vec![
            DiffSegment {
                op: DiffOp::Delete,
                text: before.to_string(),
            },
            DiffSegment {
                op: DiffOp::Insert,
                text: after.to_string(),
            },
        ];
    }

    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            if a[i] == b[j] {
                dp[i][j] = dp[i + 1][j + 1] + 1;
            } else {
                dp[i][j] = dp[i + 1][j].max(dp[i][j + 1]);
            }
        }
    }

    let mut raw_ops: Vec<(DiffOp, &str)> = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            raw_ops.push((DiffOp::Equal, &a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            raw_ops.push((DiffOp::Delete, &a[i]));
            i += 1;
        } else {
            raw_ops.push((DiffOp::Insert, &b[j]));
            j += 1;
        }
    }
    while i < n {
        raw_ops.push((DiffOp::Delete, &a[i]));
        i += 1;
    }
    while j < m {
        raw_ops.push((DiffOp::Insert, &b[j]));
        j += 1;
    }

    let mut merged: Vec<DiffSegment> = Vec::new();
    for (op, piece) in raw_ops {
        if let Some(last) = merged.last_mut() {
            if last.op == op {
                last.text.push_str(piece);
                continue;
            }
        }
        merged.push(DiffSegment {
            op,
            text: piece.to_string(),
        });
    }
    merged
}

fn tokenize_for_diff(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '%' {
            ascii_buf.push(ch);
        } else {
            if !ascii_buf.is_empty() {
                tokens.push(std::mem::take(&mut ascii_buf));
            }
            tokens.push(ch.to_string());
        }
    }
    if !ascii_buf.is_empty() {
        tokens.push(ascii_buf);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truth_lock_accepts_chinese_to_arabic_normalization_and_catches_dropped_numbers() {
        let raw = "预算不要超过15%，两罐310，七点前去拿 Claude";
        let good_final = "预算请勿超过 15%，2罐 310 元，7点前去取 Claude。";
        let ok_res =
            audit_truth_lock_and_diff(raw, good_final, &["Claude".to_string()], false);
        assert_eq!(ok_res.status, TruthLockSummaryStatus::Verified);
        assert!(ok_res.missing_numbers.is_empty());
        assert!(!ok_res.negation_dropped);

        let bad_final = "预算可以达到 20%，两罐优惠价，7点前去拿。";
        let bad_res =
            audit_truth_lock_and_diff(raw, bad_final, &["Claude".to_string()], false);
        assert_eq!(bad_res.status, TruthLockSummaryStatus::Warning);
        assert!(bad_res.missing_numbers.contains(&"15%".to_string()));
        assert!(bad_res.missing_numbers.contains(&"310".to_string()));
        assert!(bad_res.missing_locked_terms.contains(&"Claude".to_string()));
        assert!(bad_res.negation_dropped);
    }

    #[test]
    fn truth_lock_exempts_phonetic_transliteration_while_guarding_real_numbers() {
        // "十一数" -> "issue" and "未给予主会话" -> "喂给主会话" are phonetic/transliteration fixes,
        // NOT hallucinated number or negation drops!
        let raw = "同时也看一下 GitHub 上面的十一数，写成 ND 文件，我未给予主会话";
        let rectified = "同时也看一下 GitHub 上面的 issue，写成 MD 文件，我喂给主会话。";
        let res = audit_truth_lock_and_diff(raw, rectified, &[], false);
        assert_eq!(res.status, TruthLockSummaryStatus::Verified);
        assert!(res.missing_numbers.is_empty());
        assert!(!res.negation_dropped);

        // Real dropped Arabic/business numbers MUST still trigger Warning!
        let raw_num = "千万不要删那5个表，保留前3天的备份";
        let dropped_num = "千万不要删那几个表，保留前几天的备份";
        let warn_res = audit_truth_lock_and_diff(raw_num, dropped_num, &[], false);
        assert_eq!(warn_res.status, TruthLockSummaryStatus::Warning);
        assert!(warn_res.missing_numbers.contains(&"5".to_string()));
    }
}
