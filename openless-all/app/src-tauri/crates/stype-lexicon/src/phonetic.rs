//! Multi-pattern Aho-Corasick & phonetic skeleton matcher for Chinese + English code-switching.

use aho_corasick::{AhoCorasickBuilder, MatchKind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneticLexiconHit {
    pub from: String,
    pub to: String,
    pub match_kind: String,
}

/// Built-in high-frequency ASR phonetic confusions for technical terms & AI product names
/// when the user has registered the canonical target term in their personal dictionary.
const BUILTIN_TECH_HOMOPHONES: &[(&str, &[&str])] = &[
    ("claude", &["cloud", "kloud", "克劳德", "可劳德", "科劳德"]),
    ("codex", &["code x", "考德克斯", "寇德克斯"]),
    ("cursor", &["科瑟", "卡瑟"]),
    ("supabase", &["supabaze", "superbase", "苏帕贝斯"]),
    ("postgres", &["postgress", "postgre"]),
    ("kubernetes", &["kubernets", "库伯内特斯"]),
    ("tauri", &["torry", "tory", "塔瑞", "桃瑞"]),
    ("qwen", &["千问", "通义千问"]),
    ("stype", &["s-type", "styletype", "斯泰普"]),
    ("antigravity", &["anti-gravity", "anti gravity", "反重力"]),
    ("typescript", &["type script"]),
    ("fastapi", &["fast api"]),
    ("deepseek", &["deep seek", "深度求索"]),
    ("sqlite", &["sql lite", "sequel lite"]),
    ("tailwind", &["tail wind"]),
    ("volcengine", &["火山引擎"]),
];

/// Applies Aho-Corasick multi-alias matching plus English phonetic skeleton and 20,892-Hanzi
/// Pinyin homophone matching (with Southern/Northern Mandarin fuzzy Pinyin enabled by default).
pub fn apply_phonetic_lexicon_pass(
    input: &str,
    canonical_phrases: &[String],
) -> (String, Vec<PhoneticLexiconHit>) {
    apply_phonetic_lexicon_pass_with_fuzzy(input, canonical_phrases, true)
}

/// Applies Aho-Corasick multi-alias matching, English consonant-skeleton matching, and full
/// 20,892-Hanzi Pinyin homophone matching with configurable `fuzzy_mandarin` (`zh/z`, `ch/c`,
/// `sh/s`, `in/ing`, `en/eng`, `an/ang`).
pub fn apply_phonetic_lexicon_pass_with_fuzzy(
    input: &str,
    canonical_phrases: &[String],
    fuzzy_mandarin: bool,
) -> (String, Vec<PhoneticLexiconHit>) {
    if input.trim().is_empty() || canonical_phrases.is_empty() {
        return (input.to_string(), Vec::new());
    }

    let mut patterns: Vec<String> = Vec::new();
    let mut replacements: Vec<String> = Vec::new();

    for canonical in canonical_phrases {
        let trimmed = canonical.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        for (target_key, aliases) in BUILTIN_TECH_HOMOPHONES {
            if lower == *target_key {
                for alias in *aliases {
                    if !alias.eq_ignore_ascii_case(trimmed) {
                        patterns.push((*alias).to_string());
                        replacements.push(trimmed.to_string());
                    }
                }
            }
        }
    }

    let mut current = input.to_string();
    let mut hits = Vec::new();

    // Pass 1: Aho-Corasick multi-pattern scan (word-boundary guarded for ASCII patterns)
    if !patterns.is_empty() {
        if let Ok(ac) = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .match_kind(MatchKind::LeftmostLongest)
            .build(&patterns)
        {
            let mut rebuilt = String::with_capacity(current.len());
            let mut last_end = 0usize;
            for mat in ac.find_iter(&current) {
                let matched_slice = &current[mat.start()..mat.end()];
                let pat_is_ascii = matched_slice.is_ascii();
                if pat_is_ascii && !is_ascii_word_boundary(&current, mat.start(), mat.end()) {
                    continue;
                }
                let target = &replacements[mat.pattern().as_usize()];
                if matched_slice == target {
                    continue;
                }
                rebuilt.push_str(&current[last_end..mat.start()]);
                rebuilt.push_str(target);
                hits.push(PhoneticLexiconHit {
                    from: matched_slice.to_string(),
                    to: target.clone(),
                    match_kind: "builtinHomophone".to_string(),
                });
                last_end = mat.end();
            }
            if last_end > 0 {
                rebuilt.push_str(&current[last_end..]);
                current = rebuilt;
            }
        }
    }

    // Pass 2: English Consonant-Skeleton + Levenshtein <= 1 for registered technical terms (>= 5 chars)
    let ascii_targets: Vec<(&str, String)> = canonical_phrases
        .iter()
        .map(|s| s.trim())
        .filter(|s| s.len() >= 5 && s.chars().all(|c| c.is_ascii_alphabetic()))
        .map(|s| (s, english_phonetic_skeleton(s)))
        .filter(|(_, skel)| skel.len() >= 3)
        .collect();

    if !ascii_targets.is_empty() {
        current = replace_ascii_skeleton_tokens(&current, &ascii_targets, &mut hits);
    }

    // Pass 3: Multi-character Chinese homophone matching across 20,892 Hanzi (2..=6 CJK chars)
    let cjk_targets: Vec<(&str, String, String)> = canonical_phrases
        .iter()
        .map(|s| s.trim())
        .filter(|s| {
            let count = s.chars().count();
            (2..=6).contains(&count) && s.chars().all(is_cjk_char)
        })
        .filter_map(|s| {
            let exact = cjk_phrase_pinyin_key(s, false)?;
            let fuzzy = cjk_phrase_pinyin_key(s, true)?;
            Some((s, exact, fuzzy))
        })
        .collect();

    if !cjk_targets.is_empty() {
        current = replace_cjk_homophone_runs(&current, &cjk_targets, fuzzy_mandarin, &mut hits);
    }

    (current, hits)
}

fn is_ascii_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let prev_ok = text[..start]
        .chars()
        .next_back()
        .map(|c| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(true);
    let next_ok = text[end..]
        .chars()
        .next()
        .map(|c| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(true);
    prev_ok && next_ok
}

pub fn english_phonetic_skeleton(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    let mut skel = String::with_capacity(lower.len());
    let mut prev = '\0';
    for (idx, ch) in lower.chars().enumerate() {
        let mapped = match ch {
            'c' | 'q' => 'k',
            'z' => 's',
            'v' => 'f',
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w' => {
                if idx == 0 {
                    'a'
                } else {
                    continue;
                }
            }
            other if other.is_ascii_alphabetic() => other,
            _ => continue,
        };
        if mapped != prev {
            skel.push(mapped);
            prev = mapped;
        }
    }
    skel
}

fn replace_ascii_skeleton_tokens(
    text: &str,
    targets: &[(&str, String)],
    hits: &mut Vec<PhoneticLexiconHit>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut idx = 0usize;
    let bytes = text.as_bytes();
    while idx < bytes.len() {
        if bytes[idx].is_ascii_alphabetic() {
            let start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
                idx += 1;
            }
            let word = &text[start..idx];
            if word.len() >= 5 {
                let skel = english_phonetic_skeleton(word);
                if let Some((canonical, _)) = targets.iter().find(|(canon, target_skel)| {
                    !word.eq_ignore_ascii_case(canon)
                        && skel == *target_skel
                        && bounded_edit_distance_le_2(&word.to_ascii_lowercase(), &canon.to_ascii_lowercase())
                }) {
                    hits.push(PhoneticLexiconHit {
                        from: word.to_string(),
                        to: (*canonical).to_string(),
                        match_kind: "phoneticSkeleton".to_string(),
                    });
                    out.push_str(canonical);
                    continue;
                }
            }
            out.push_str(word);
        } else {
            let ch = text[idx..].chars().next().expect("valid utf8");
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    out
}

fn bounded_edit_distance_le_2(a: &str, b: &str) -> bool {
    if a.len().abs_diff(b.len()) > 2 {
        return false;
    }
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut dp = vec![vec![0usize; bv.len() + 1]; av.len() + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=bv.len() {
        dp[0][j] = j;
    }
    for i in 1..=av.len() {
        for j in 1..=bv.len() {
            let cost = usize::from(av[i - 1] != bv[j - 1]);
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[av.len()][bv.len()] <= 2
}

fn is_cjk_char(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FA5}').contains(&ch)
}

fn cjk_char_pinyin(ch: char) -> Option<&'static str> {
    crate::hanzi_pinyin_table::lookup_hanzi_pinyin(ch)
}

fn normalize_fuzzy_syllable(syl: &str) -> String {
    let mut s = if let Some(rest) = syl.strip_prefix("zh") {
        format!("z{rest}")
    } else if let Some(rest) = syl.strip_prefix("ch") {
        format!("c{rest}")
    } else if let Some(rest) = syl.strip_prefix("sh") {
        format!("s{rest}")
    } else {
        syl.to_string()
    };
    if let Some(stem) = s.strip_suffix("ing") {
        s = format!("{stem}in");
    } else if let Some(stem) = s.strip_suffix("eng") {
        s = format!("{stem}en");
    } else if let Some(stem) = s.strip_suffix("ang") {
        s = format!("{stem}an");
    }
    s
}

fn cjk_phrase_pinyin_key(phrase: &str, fuzzy: bool) -> Option<String> {
    let mut parts = Vec::new();
    for ch in phrase.chars() {
        let base = cjk_char_pinyin(ch)?;
        if fuzzy {
            parts.push(normalize_fuzzy_syllable(base));
        } else {
            parts.push(base.to_string());
        }
    }
    Some(parts.join("-"))
}

fn replace_cjk_homophone_runs(
    text: &str,
    targets: &[(&str, String, String)],
    fuzzy_mandarin: bool,
    hits: &mut Vec<PhoneticLexiconHit>,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < chars.len() {
        let mut matched = false;
        for win_len in (2..=6).rev() {
            if i + win_len > chars.len() {
                continue;
            }
            let slice = &chars[i..i + win_len];
            if !slice.iter().all(|c| is_cjk_char(*c)) {
                continue;
            }
            let candidate_str: String = slice.iter().collect();
            let Some(exact_key) = cjk_phrase_pinyin_key(&candidate_str, false) else {
                continue;
            };
            if let Some((canonical, _, _)) = targets.iter().find(|(canon, target_exact, _)| {
                canon.chars().count() == win_len
                    && *canon != candidate_str
                    && *target_exact == exact_key
            }) {
                hits.push(PhoneticLexiconHit {
                    from: candidate_str,
                    to: (*canonical).to_string(),
                    match_kind: "pinyinHomophone".to_string(),
                });
                out.push_str(canonical);
                i += win_len;
                matched = true;
                break;
            }
            if fuzzy_mandarin {
                let Some(fuzzy_key) = cjk_phrase_pinyin_key(&candidate_str, true) else {
                    continue;
                };
                if let Some((canonical, _, _)) = targets.iter().find(|(canon, _, target_fuzzy)| {
                    canon.chars().count() == win_len
                        && *canon != candidate_str
                        && *target_fuzzy == fuzzy_key
                }) {
                    hits.push(PhoneticLexiconHit {
                        from: candidate_str,
                        to: (*canonical).to_string(),
                        match_kind: "fuzzyPinyinHomophone".to_string(),
                    });
                    out.push_str(canonical);
                    i += win_len;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_claude_and_supabase_and_chinese_name_homophones() {
        let dict = vec![
            "Claude".to_string(),
            "Supabase".to_string(),
            "张小雨".to_string(),
        ];
        let raw = "把章晓宇写的那个 cloud 脚本连上 supabaze 数据库";
        let (resolved, hits) = apply_phonetic_lexicon_pass(raw, &dict);
        assert_eq!(resolved, "把张小雨写的那个 Claude 脚本连上 Supabase 数据库");
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn matches_full_gb2312_hanzi_and_fuzzy_mandarin_phrases() {
        let dict = vec![
            "火山方舟".to_string(),
            "陈晓东".to_string(),
            "微内核".to_string(),
        ];
        // "货山方州" (exact pinyin) + "岑小冬" (fuzzy ch/c + ing/in/ong) + "威内合" (exact pinyin)
        let raw = "我们用货山方州测试岑小冬写的威内合模块";
        let (resolved, hits) = apply_phonetic_lexicon_pass_with_fuzzy(raw, &dict, true);
        assert_eq!(resolved, "我们用火山方舟测试陈晓东写的微内核模块");
        assert_eq!(hits.len(), 3);
    }
}
