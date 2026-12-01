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
    ("claude", &["cloud", "kloud", "克劳德", "可劳德"]),
    ("cursor", &["科瑟", "卡瑟"]),
    ("supabase", &["supabaze", "superbase", "苏帕贝斯"]),
    ("postgres", &["postgress", "postgre"]),
    ("kubernetes", &["kubernets", "库伯内特斯"]),
    ("tauri", &["torry", "tory", "塔瑞"]),
    ("qwen", &["千问", "通义千问"]),
    ("stype", &["s-type", "styletype"]),
    ("antigravity", &["anti-gravity", "anti gravity"]),
    ("typescript", &["type script"]),
    ("fastapi", &["fast api"]),
];

/// Applies Aho-Corasick multi-alias matching plus safe English phonetic skeleton matching
/// for registered canonical phrases (`>= 5` ASCII chars or registered built-in tech homophones).
pub fn apply_phonetic_lexicon_pass(
    input: &str,
    canonical_phrases: &[String],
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

    // Pass 3: Multi-character Chinese homophone group matching (2..=4 CJK chars)
    let cjk_targets: Vec<(&str, String)> = canonical_phrases
        .iter()
        .map(|s| s.trim())
        .filter(|s| {
            let count = s.chars().count();
            (2..=4).contains(&count) && s.chars().all(is_cjk_char)
        })
        .filter_map(|s| cjk_phrase_pinyin_key(s).map(|key| (s, key)))
        .collect();

    if !cjk_targets.is_empty() {
        current = replace_cjk_homophone_runs(&current, &cjk_targets, &mut hits);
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
    ('\u{4E00}'..='\u{9FFF}').contains(&ch)
}

fn cjk_char_pinyin(ch: char) -> Option<&'static str> {
    Some(match ch {
        '张' | '章' | '彰' | '璋' => "zhang",
        '王' | '亡' => "wang",
        '黄' | '皇' | '凰' => "huang",
        '李' | '理' | '里' | '礼' => "li",
        '林' | '琳' | '霖' | '临' => "lin",
        '陈' | '晨' | '尘' | '臣' => "chen",
        '程' | '成' | '诚' | '城' => "cheng",
        '刘' | '留' | '流' | '柳' => "liu",
        '杨' | '洋' | '阳' | '扬' => "yang",
        '赵' | '照' | '兆' => "zhao",
        '周' | '洲' | '舟' => "zhou",
        '吴' | '无' | '吾' | '梧' => "wu",
        '徐' => "xu",
        '许' | '栩' | '旭' => "xu",
        '小' | '晓' | '筱' => "xiao",
        '雨' | '宇' | '语' | '羽' | '禹' => "yu",
        '惟' | '维' | '伟' | '苇' | '玮' => "wei",
        '清' | '青' | '轻' | '倾' => "qing",
        '晴' | '情' => "qing",
        '峰' | '锋' | '风' | '枫' | '丰' | '冯' => "feng",
        '铭' | '明' | '鸣' | '茗' => "ming",
        '浩' | '昊' | '皓' | '号' => "hao",
        '欣' | '馨' | '新' | '心' | '鑫' => "xin",
        '怡' | '仪' | '宜' | '疑' | '移' => "yi",
        '博' | '勃' | '柏' => "bo",
        '思' | '斯' | '司' | '丝' => "si",
        '源' | '元' | '园' | '员' | '圆' | '袁' => "yuan",
        '智' | '志' | '致' | '制' | '质' => "zhi",
        '慧' | '会' | '汇' | '绘' => "hui",
        _ => return None,
    })
}

fn cjk_phrase_pinyin_key(phrase: &str) -> Option<String> {
    let mut parts = Vec::new();
    for ch in phrase.chars() {
        parts.push(cjk_char_pinyin(ch)?);
    }
    Some(parts.join("-"))
}

fn replace_cjk_homophone_runs(
    text: &str,
    targets: &[(&str, String)],
    hits: &mut Vec<PhoneticLexiconHit>,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < chars.len() {
        let mut matched = false;
        for win_len in (2..=4).rev() {
            if i + win_len > chars.len() {
                continue;
            }
            let slice = &chars[i..i + win_len];
            if !slice.iter().all(|c| is_cjk_char(*c)) {
                continue;
            }
            let candidate_str: String = slice.iter().collect();
            let Some(key) = cjk_phrase_pinyin_key(&candidate_str) else {
                continue;
            };
            if let Some((canonical, _)) = targets
                .iter()
                .find(|(canon, target_key)| canon.chars().count() == win_len && *canon != candidate_str && *target_key == key)
            {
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
}
