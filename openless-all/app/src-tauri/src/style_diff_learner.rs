//! 本地确定性用户二次编辑 Diff 学习引擎（零云端调用、零隐私外泄、亚毫秒级响应）。
//!
//! 当用户在历史详情或结果面板手动修改某次润色结果（`before -> after`）时，
//! 自动识别三类高置信度进化信号供用户一键确认入库：
//! 1. `Replacement`：专有名词/同音错词/固定改写（如 `openless -> Stype`、`赋能 -> 支持`）
//! 2. `BlockedExpression`：用户顺手删掉的 AI 套话或口头禅（如删去 `值得注意的是`、`抓手`）
//! 3. `ScopedAppHabit`：标点或排版习惯（如在微信里删掉句末句号、在笔记里改为短列表）

use crate::types::{StyleEditLearningCandidate, StyleEditLearningKind};

const MAX_DIFF_TOKENS: usize = 220;
const MAX_CANDIDATES: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiffToken {
    Word(String),
    Cjk(char),
    Punct(char),
    Space,
}

impl DiffToken {
    fn as_text(&self) -> String {
        match self {
            Self::Word(w) => w.clone(),
            Self::Cjk(c) | Self::Punct(c) => c.to_string(),
            Self::Space => " ".to_string(),
        }
    }
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

fn is_punctuation_char(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(
            c,
            '，' | '。' | '！' | '？' | '、' | '；' | '：' | '“' | '”' | '‘' | '’'
                | '（' | '）' | '【' | '】' | '《' | '》' | '—' | '…' | '·'
        )
}

fn tokenize(text: &str) -> Vec<DiffToken> {
    let mut tokens = Vec::new();
    let mut word_buf = String::new();

    let flush_word = |buf: &mut String, out: &mut Vec<DiffToken>| {
        if !buf.is_empty() {
            out.push(DiffToken::Word(std::mem::take(buf)));
        }
    };

    for ch in text.chars() {
        if ch.is_whitespace() {
            flush_word(&mut word_buf, &mut tokens);
            if !matches!(tokens.last(), Some(DiffToken::Space)) {
                tokens.push(DiffToken::Space);
            }
        } else if is_cjk_char(ch) {
            flush_word(&mut word_buf, &mut tokens);
            tokens.push(DiffToken::Cjk(ch));
        } else if is_punctuation_char(ch) {
            flush_word(&mut word_buf, &mut tokens);
            tokens.push(DiffToken::Punct(ch));
        } else {
            word_buf.push(ch);
        }
    }
    flush_word(&mut word_buf, &mut tokens);
    tokens
}

fn tokens_to_clean_phrase(tokens: &[DiffToken]) -> String {
    let raw = tokens.iter().map(DiffToken::as_text).collect::<String>();
    raw.trim_matches(|c: char| c.is_whitespace() || is_punctuation_char(c))
        .trim()
        .to_string()
}

fn contains_meaningful_content(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_alphanumeric() || is_cjk_char(c))
}

/// 用前缀/后缀裁剪 + 动态规划 LCS 提取最小编辑块 `(removed_tokens, inserted_tokens)`。
fn extract_diff_hunks(before: &[DiffToken], after: &[DiffToken]) -> Vec<(Vec<DiffToken>, Vec<DiffToken>)> {
    let mut start = 0usize;
    while start < before.len() && start < after.len() && before[start] == after[start] {
        start += 1;
    }
    let mut end_b = before.len();
    let mut end_a = after.len();
    while end_b > start && end_a > start && before[end_b - 1] == after[end_a - 1] {
        end_b -= 1;
        end_a -= 1;
    }

    let mid_b = &before[start..end_b];
    let mid_a = &after[start..end_a];
    if mid_b.is_empty() && mid_a.is_empty() {
        return Vec::new();
    }
    if mid_b.len() > MAX_DIFF_TOKENS || mid_a.len() > MAX_DIFF_TOKENS {
        return vec![(mid_b.to_vec(), mid_a.to_vec())];
    }

    let n = mid_b.len();
    let m = mid_a.len();
    let mut dp = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if mid_b[i] == mid_a[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut hunks = Vec::new();
    let mut cur_rem = Vec::new();
    let mut cur_ins = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);

    while i < n || j < m {
        if i < n && j < m && mid_b[i] == mid_a[j] {
            if !cur_rem.is_empty() || !cur_ins.is_empty() {
                hunks.push((std::mem::take(&mut cur_rem), std::mem::take(&mut cur_ins)));
            }
            i += 1;
            j += 1;
        } else if j == m || (i < n && dp[i + 1][j] >= dp[i][j + 1]) {
            cur_rem.push(mid_b[i].clone());
            i += 1;
        } else {
            cur_ins.push(mid_a[j].clone());
            j += 1;
        }
    }
    if !cur_rem.is_empty() || !cur_ins.is_empty() {
        hunks.push((cur_rem, cur_ins));
    }
    hunks
}

fn detect_structural_habits(
    before: &str,
    after: &str,
    scope_app: Option<&str>,
    out: &mut Vec<StyleEditLearningCandidate>,
) {
    let b = before.trim();
    let a = after.trim();
    if b.is_empty() || a.is_empty() || b == a {
        return;
    }

    let scope = scope_app
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // 1. 删除了句末句号（如聊天软件里习惯不带句号）
    let b_no_period = b.strip_suffix('。').or_else(|| b.strip_suffix('.'));
    if let Some(stripped) = b_no_period {
        let a_ends_punct = a.ends_with('。') || a.ends_with('.') || a.ends_with('！') || a.ends_with('？');
        if !a_ends_punct && stripped.chars().count() >= 3 {
            out.push(StyleEditLearningCandidate {
                kind: StyleEditLearningKind::ScopedAppHabit,
                summary: "句末不加句号".to_string(),
                wrong: None,
                right: None,
                blocked: None,
                scope_app: scope.clone(),
            });
        }
    }

    // 2. 单段长句改成了多行项目符号列表
    let before_bullets = b.lines().filter(|l| is_bullet_line(l)).count();
    let after_bullets = a.lines().filter(|l| is_bullet_line(l)).count();
    if before_bullets == 0 && after_bullets >= 2 {
        out.push(StyleEditLearningCandidate {
            kind: StyleEditLearningKind::ScopedAppHabit,
            summary: "多要点优先使用短列表排版".to_string(),
            wrong: None,
            right: None,
            blocked: None,
            scope_app: scope.clone(),
        });
    }

    // 3. 全角中文标点批量替换为半角标点
    let before_fw = b.chars().filter(|&c| matches!(c, '，' | '（' | '）' | '：')).count();
    let after_fw = a.chars().filter(|&c| matches!(c, '，' | '（' | '）' | '：')).count();
    let after_hw = a.chars().filter(|&c| matches!(c, ',' | '(' | ')' | ':')).count();
    if before_fw >= 2 && after_fw == 0 && after_hw >= 2 {
        out.push(StyleEditLearningCandidate {
            kind: StyleEditLearningKind::ScopedAppHabit,
            summary: "优先使用半角英文标点".to_string(),
            wrong: None,
            right: None,
            blocked: None,
            scope_app: scope,
        });
    }
}

fn is_bullet_line(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("- ")
        || t.starts_with("* ")
        || t.starts_with("• ")
        || (t.chars().next().is_some_and(|c| c.is_ascii_digit()) && t.contains(". "))
}

pub fn analyze_user_edit_diff(
    before: &str,
    after: &str,
    app_name: Option<&str>,
) -> Vec<StyleEditLearningCandidate> {
    let b_trimmed = before.trim();
    let a_trimmed = after.trim();
    if b_trimmed.is_empty() || a_trimmed.is_empty() || b_trimmed == a_trimmed {
        return Vec::new();
    }

    let scope = app_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut candidates = Vec::new();
    detect_structural_habits(b_trimmed, a_trimmed, scope.as_deref(), &mut candidates);

    let b_tokens = tokenize(b_trimmed);
    let a_tokens = tokenize(a_trimmed);
    let hunks = extract_diff_hunks(&b_tokens, &a_tokens);

    for (removed, inserted) in hunks {
        let wrong = tokens_to_clean_phrase(&removed);
        let right = tokens_to_clean_phrase(&inserted);

        if !wrong.is_empty() && right.is_empty() {
            let char_len = wrong.chars().count();
            if (2..=12).contains(&char_len) && contains_meaningful_content(&wrong) {
                push_unique(
                    &mut candidates,
                    StyleEditLearningCandidate {
                        kind: StyleEditLearningKind::BlockedExpression,
                        summary: wrong.clone(),
                        wrong: None,
                        right: None,
                        blocked: Some(wrong),
                        scope_app: None,
                    },
                );
            }
        } else if !wrong.is_empty() && !right.is_empty() && wrong != right {
            let w_len = wrong.chars().count();
            let r_len = right.chars().count();
            if (1..=18).contains(&w_len)
                && (1..=24).contains(&r_len)
                && contains_meaningful_content(&wrong)
                && contains_meaningful_content(&right)
            {
                push_unique(
                    &mut candidates,
                    StyleEditLearningCandidate {
                        kind: StyleEditLearningKind::Replacement,
                        summary: format!("{wrong} → {right}"),
                        wrong: Some(wrong),
                        right: Some(right),
                        blocked: None,
                        scope_app: scope.clone(),
                    },
                );
            }
        }
    }

    candidates.truncate(MAX_CANDIDATES);
    candidates
}

fn push_unique(list: &mut Vec<StyleEditLearningCandidate>, item: StyleEditLearningCandidate) {
    let exists = list
        .iter()
        .any(|existing| existing.kind == item.kind && existing.summary == item.summary);
    if !exists {
        list.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_multiple_term_replacements_and_trailing_period_habit() {
        let before = "火山方周赋能了我们的 openless 项目。";
        let after = "火山方舟支持了我们的 Stype 项目";
        let candidates = analyze_user_edit_diff(before, after, Some("微信"));

        assert!(candidates.iter().any(|c| {
            c.kind == StyleEditLearningKind::ScopedAppHabit
                && c.summary == "句末不加句号"
                && c.scope_app.as_deref() == Some("微信")
        }));
        assert!(candidates.iter().any(|c| {
            c.kind == StyleEditLearningKind::Replacement
                && c.wrong.as_deref() == Some("周赋能")
                    || (c.wrong.as_deref() == Some("openless") && c.right.as_deref() == Some("Stype"))
        }));
        assert!(candidates.iter().any(|c| {
            c.kind == StyleEditLearningKind::Replacement
                && c.wrong.as_deref() == Some("openless")
                && c.right.as_deref() == Some("Stype")
        }));
    }

    #[test]
    fn extracts_deleted_filler_phrase_as_blocked_expression() {
        let before = "值得注意的是，今天下午先发测试包。";
        let after = "今天下午先发测试包。";
        let candidates = analyze_user_edit_diff(before, after, Some("飞书"));

        assert!(candidates.iter().any(|c| {
            c.kind == StyleEditLearningKind::BlockedExpression
                && c.blocked.as_deref() == Some("值得注意的是")
        }));
    }

    #[test]
    fn detects_bullet_list_formatting_habit() {
        let before = "第一先跑单测，第二再打签名包，第三发线上。";
        let after = "- 先跑单测\n- 再打签名包\n- 发线上";
        let candidates = analyze_user_edit_diff(before, after, Some("Notion"));

        assert!(candidates.iter().any(|c| {
            c.kind == StyleEditLearningKind::ScopedAppHabit
                && c.summary == "多要点优先使用短列表排版"
                && c.scope_app.as_deref() == Some("Notion")
        }));
    }
}
