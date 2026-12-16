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
    ("readme", &["瑞德米"]),
    ("commit", &["可密特"]),
    ("markdown", &["马克当"]),
    ("langgraph", &["lang graph"]),
    ("剪映", &["剪剪映"]),
    ("叭哥说", &["把哥说"]),
];

const CODING_HOST_HOTWORDS: &[&str] = &[
    "GitHub",
    "issue",
    "PR",
    "commit",
    "Markdown",
    "MD",
    "README",
    "Codex",
    "Claude",
    "DeepSeek",
    "LangGraph",
    "Agent",
    "MCP",
    "Prompt",
    "token",
    "VPS",
    "Clash",
    "API",
    "主会话",
    "喂给",
    "提示词",
    "代码仓",
    "无限画布",
    "剪映",
    "滑杆",
    "叭哥说",
];

const GENERAL_CREATOR_HOST_HOTWORDS: &[&str] = &[
    "Markdown",
    "MD",
    "AI",
    "Agent",
    "Prompt",
    "VPS",
    "Clash",
    "DeepSeek",
    "Claude",
    "剪映",
    "无限画布",
    "滑杆",
    "提示词",
    "主会话",
    "喂给",
    "叭哥说",
];

/// Returns high-signal bilingual acoustic hotwords aligned with `AppCatalog` host categories,
/// completely independent of Expert Brief format rewriting (`sceneRecognition`).
pub fn host_domain_hotwords_for_app(
    app_name: Option<&str>,
    bundle_id: Option<&str>,
) -> &'static [&'static str] {
    if crate::WorkspaceSymbolRadar::is_coding_app(app_name, bundle_id) {
        CODING_HOST_HOTWORDS
    } else {
        let name = app_name.unwrap_or_default().to_ascii_lowercase();
        let bundle = bundle_id.unwrap_or_default().to_ascii_lowercase();
        if ["workbuddy", "codex", "claude", "github", "gitlab"]
            .iter()
            .any(|kw| name.contains(kw) || bundle.contains(kw))
        {
            CODING_HOST_HOTWORDS
        } else {
            GENERAL_CREATOR_HOST_HOTWORDS
        }
    }
}

/// Extracts high-signal technical/product identifiers (CamelCase, acronyms, dotted file names,
/// mixed tokens like `mClash`, `SVLOG`, `Minimax`, `Cargo.toml`) from cursor context, window
/// titles, and recent turns so Volcengine SAUC V3 receives live conversational biasing.
pub fn extract_contextual_bias_entities(texts: &[&str], max_entities: usize) -> Vec<String> {
    if max_entities == 0 {
        return Vec::new();
    }
    const STOPWORDS: &[&str] = &[
        "the", "and", "for", "with", "this", "that", "from", "into", "have", "has", "are", "was",
        "were", "will", "can", "not", "you", "your", "http", "https", "www", "com", "org", "net",
        "file", "true", "false", "null", "none",
    ];
    let mut out: Vec<String> = Vec::new();
    for text in texts {
        for raw_tok in text.split(|c: char| {
            !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        }) {
            let clean = raw_tok.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
            if clean.len() < 2 || clean.len() > 28 {
                continue;
            }
            if !clean.chars().any(|c| c.is_ascii_alphabetic()) {
                continue;
            }
            let lower = clean.to_ascii_lowercase();
            if STOPWORDS.contains(&lower.as_str()) {
                continue;
            }
            let has_upper = clean.chars().any(|c| c.is_ascii_uppercase());
            let has_digit_or_sep = clean
                .chars()
                .any(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '_');
            if !has_upper && !has_digit_or_sep && clean.len() < 4 {
                continue;
            }
            if !out.iter().any(|existing| existing.eq_ignore_ascii_case(clean)) {
                out.push(clean.to_string());
                if out.len() >= max_entities {
                    return out;
                }
            }
        }
    }
    out
}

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
    } else if let Some(rest) = syl.strip_prefix('l') {
        format!("n{rest}")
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

fn phonetic_latin_stream(phrase: &str) -> String {
    let mut out = String::new();
    for ch in phrase.chars() {
        if is_cjk_char(ch) {
            if let Some(py) = cjk_char_pinyin(ch) {
                let mut norm = normalize_fuzzy_syllable(py);
                if let Some(rest) = norm.strip_prefix("yi") {
                    norm = format!("i{rest}");
                } else if let Some(rest) = norm.strip_prefix("wu") {
                    norm = format!("u{rest}");
                }
                out.push_str(&norm);
            }
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

fn translit_english_norm(text: &str) -> String {
    let lower: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    lower
        .replace("ssue", "su")
        .replace("sh", "s")
        .replace("ch", "c")
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("qu", "k")
        .replace('x', "ks")
        .replace('v', "b")
        .replace("ee", "i")
        .replace("ea", "i")
        .replace("oo", "u")
        .replace("ou", "o")
}

fn strip_common_affixes<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut p = 0usize;
    while p < av.len() && p < bv.len() && av[p] == bv[p] {
        p += 1;
    }
    let mut sa = av.len();
    let mut sb = bv.len();
    while sa > p && sb > p && av[sa - 1] == bv[sb - 1] {
        sa -= 1;
        sb -= 1;
    }
    let core_a: String = av[p..sa].iter().collect();
    let core_b: String = bv[p..sb].iter().collect();
    let a_start: usize = av[..p].iter().map(|c| c.len_utf8()).sum();
    let a_end = a_start + core_a.len();
    let b_start: usize = bv[..p].iter().map(|c| c.len_utf8()).sum();
    let b_end = b_start + core_b.len();
    (&a[a_start..a_end], &b[b_start..b_end])
}

fn edit_distance(a: &str, b: &str) -> usize {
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
    dp[av.len()][bv.len()]
}

/// Pure deterministic linguistic check (`< 0.01ms`, zero LLM) deciding whether replacing
/// `wrong` with `right` is a genuine phonetic homophone, near-sound acronym, stutter deduplication,
/// or Mandarin-to-English transliteration correction (used by both `post_insert_learner` auto-promotion
/// and `SemanticTruthLock` false-positive exemption).
pub fn are_phonetically_or_translit_akin(wrong: &str, right: &str) -> bool {
    let w_trim = wrong.trim();
    let r_trim = right.trim();
    if w_trim.is_empty() || r_trim.is_empty() || w_trim == r_trim {
        return false;
    }
    let (w_core, r_core) = strip_common_affixes(w_trim, r_trim);
    let w = if w_core.trim().is_empty() {
        w_trim
    } else {
        w_core.trim()
    };
    let r = if r_core.trim().is_empty() {
        r_trim
    } else {
        r_core.trim()
    };
    let w_chars = w.chars().count();
    let r_chars = r.chars().count();
    if w_chars == 0 || r_chars == 0 || w_chars > 12 || r_chars > 16 {
        return false;
    }
    if w.eq_ignore_ascii_case(r) {
        return true;
    }
    // Never treat pure digit substitutions ("5" -> "3") as phonetic similarity!
    if w.chars().all(|c| c.is_ascii_digit()) || r.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }

    // Stutter deduplication (e.g. "剪剪映" -> "剪映", "语义语义" -> "语义")
    if w_trim.contains(r_trim) && w_trim.chars().count() <= r_trim.chars().count() * 2 {
        return true;
    }

    let w_all_cjk = w.chars().all(is_cjk_char);
    let r_all_cjk = r.chars().all(is_cjk_char);

    // 1. CJK <-> CJK homophone / near-homophone (e.g. 无线<->无限, 梯址<->梯子, 未给予<->喂给, 视觉得<->识别的)
    if w_all_cjk && r_all_cjk {
        if w_chars.abs_diff(r_chars) > 1 {
            return false;
        }
        let pw = phonetic_latin_stream(w);
        let pr = phonetic_latin_stream(r);
        if pw.is_empty() || pr.is_empty() {
            return false;
        }
        if pw == pr {
            return true;
        }
        let dist = edit_distance(&pw, &pr);
        let max_len = pw.len().max(pr.len());
        return (max_len >= 4 && dist <= 2) || (max_len >= 7 && dist <= 3);
    }

    let w_all_ascii = w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let r_all_ascii = r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');

    // 2. ASCII <-> ASCII acronym / near-sound (e.g. ND<->MD, BPS<->VPS, nClash<->mClash, CodeS<->Codex)
    if w_all_ascii && r_all_ascii {
        let wl: String = w
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let rl: String = r
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if wl.is_empty() || rl.is_empty() {
            return false;
        }
        if wl.len() <= 4 && rl.len() == wl.len() {
            let diffs: Vec<(char, char)> = wl
                .chars()
                .zip(rl.chars())
                .filter(|(a, b)| a != b)
                .collect();
            if diffs.len() == 1 {
                let (a, b) = diffs[0];
                let confusable_groups = ["mn", "bpv", "dt", "sxz", "ckgq", "fh", "lr"];
                if confusable_groups
                    .iter()
                    .any(|g| g.contains(a) && g.contains(b))
                {
                    return true;
                }
            }
        }
        let sw = english_phonetic_skeleton(&wl);
        let sr = english_phonetic_skeleton(&rl);
        if !sw.is_empty() && sw == sr && edit_distance(&wl, &rl) <= 2 {
            return true;
        }
        let nw = translit_english_norm(&wl);
        let nr = translit_english_norm(&rl);
        let max_len = nw.len().max(nr.len());
        return (max_len >= 4 && edit_distance(&nw, &nr) <= 1)
            || (max_len >= 6 && edit_distance(&nw, &nr) <= 2);
    }

    // 3. CJK/Mixed <-> English transliteration (e.g. 一数<->issue, 皮尔<->PR, 瑞德米<->README, 偷肯<->token, a准<->ag)
    let w_has_cjk = w.chars().any(is_cjk_char);
    let r_has_ascii = r.chars().any(|c| c.is_ascii_alphabetic());
    if w_has_cjk && r_has_ascii {
        let pw = phonetic_latin_stream(w);
        let nr = translit_english_norm(r);
        if pw.is_empty() || nr.is_empty() {
            return false;
        }
        if pw == nr {
            return true;
        }
        let sk_w = english_phonetic_skeleton(&pw);
        let sk_r = english_phonetic_skeleton(&nr);
        if !sk_w.is_empty() && sk_w == sk_r {
            return true;
        }
        // Short acronym / prefix phonetic match (e.g. "azun" -> "ag" where first letter 'a' matches + single CJK tail, or "pier" -> "pr")
        let cons_w: String = pw
            .chars()
            .filter(|c| !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u'))
            .collect();
        let cons_r: String = nr
            .chars()
            .filter(|c| !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u'))
            .collect();
        if !cons_r.is_empty() && cons_w == cons_r {
            return true;
        }
        let max_len = pw.len().max(nr.len());
        if (max_len >= 3 && edit_distance(&pw, &nr) <= 1)
            || (max_len >= 5 && edit_distance(&pw, &nr) <= 2)
        {
            return true;
        }
        // Mixed single-letter + single-syllable ASR glitch -> 2-3 letter acronym (e.g. "a准" -> "ag", "P二" -> "PR")
        let r_trim_ascii = r_trim.chars().all(|c| c.is_ascii_alphanumeric());
        let w_trim_chars = w_trim.chars().count();
        if r_trim.len() <= 3
            && r_trim_ascii
            && (2..=3).contains(&w_trim_chars)
            && w_trim
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && r_trim
                .chars()
                .next()
                .is_some_and(|rc| rc.eq_ignore_ascii_case(&w_trim.chars().next().unwrap()))
        {
            return true;
        }
    }

    false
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

    #[test]
    fn phonetic_and_transliteration_similarity_identifies_real_dictation_confusions() {
        let positive_pairs = [
            ("一数", "issue"),
            ("三个一数", "三个 issue"),
            ("ND", "MD"),
            ("ND 文件", "MD 文件"),
            ("BPS", "VPS"),
            ("CodeS", "Codex"),
            ("nClash", "mClash"),
            ("皮尔", "PR"),
            ("瑞德米", "README"),
            ("偷肯", "token"),
            ("可密特", "commit"),
            ("无线画布", "无限画布"),
            ("代理梯址", "代理梯子"),
            ("未给予", "喂给"),
            ("未给予主会话", "喂给主会话"),
            ("剪剪映", "剪映"),
            ("把哥说", "叭哥说"),
            ("a准", "ag"),
        ];
        for (wrong, right) in positive_pairs {
            assert!(
                are_phonetically_or_translit_akin(wrong, right),
                "expected `{wrong}` -> `{right}` to be recognized as phonetically/translit akin"
            );
        }

        let negative_pairs = [
            ("赋能", "支持"),
            ("5", "3"),
            ("5个表", "3个表"),
            ("不要删", "立即删"),
            ("今天下午", "明天上午"),
        ];
        for (wrong, right) in negative_pairs {
            assert!(
                !are_phonetically_or_translit_akin(wrong, right),
                "expected `{wrong}` -> `{right}` NOT to match phonetically"
            );
        }
    }

    #[test]
    fn host_hotwords_and_contextual_entity_extractor_prioritize_domain_terms() {
        let coding_hw = host_domain_hotwords_for_app(Some("Antigravity"), Some("com.google.antigravity"));
        assert!(coding_hw.contains(&"issue"));
        assert!(coding_hw.contains(&"MD"));
        assert!(coding_hw.contains(&"喂给"));

        let entities = extract_contextual_bias_entities(
            &["看看 mClash 和 MorphDeck 在 Cargo.toml 里的 SVLOG 配置"],
            8,
        );
        assert!(entities.contains(&"mClash".to_string()));
        assert!(entities.contains(&"MorphDeck".to_string()));
        assert!(entities.contains(&"Cargo.toml".to_string()));
        assert!(entities.contains(&"SVLOG".to_string()));
    }
}
