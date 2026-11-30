use crate::types::{DictionaryEntry, TermPriority};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalTermMatch {
    pub from: String,
    pub to: String,
    pub phrase: String,
    pub app_matchers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalTermResolution {
    pub text: String,
    pub matches: Vec<PersonalTermMatch>,
}

#[derive(Clone)]
struct Candidate {
    from: String,
    to: String,
    phrase: String,
    priority: TermPriority,
    app_matchers: Vec<String>,
    source_len: usize,
    order: usize,
}

pub fn resolve_personal_terms(
    input: &str,
    entries: &[DictionaryEntry],
    app_name: Option<&str>,
    app_bundle_id: Option<&str>,
) -> PersonalTermResolution {
    let conflicting_sources = conflicting_sources(entries, app_name, app_bundle_id);
    let mut candidates = Vec::new();
    for (order, entry) in entries.iter().enumerate() {
        if !entry.enabled || entry.phrase.trim().is_empty() {
            continue;
        }
        if !matches_app(&entry.app_matchers, app_name, app_bundle_id) {
            continue;
        }
        for source in entry
            .wrong_transcripts
            .iter()
            .chain(entry.pronunciation_aliases.iter())
        {
            if source.trim().is_empty() || source == &entry.phrase {
                continue;
            }
            if conflicting_sources.contains(&normalize_source(source)) {
                continue;
            }
            candidates.push(Candidate {
                from: source.clone(),
                to: entry.phrase.clone(),
                phrase: entry.phrase.clone(),
                priority: effective_priority(entry),
                app_matchers: entry.app_matchers.clone(),
                source_len: source.chars().count(),
                order,
            });
        }
    }

    candidates.sort_by(|a, b| {
        priority_rank(&b.priority)
            .cmp(&priority_rank(&a.priority))
            .then_with(|| b.source_len.cmp(&a.source_len))
            .then_with(|| a.order.cmp(&b.order))
    });

    let mut text = input.to_string();
    let mut matches = Vec::new();
    for candidate in candidates {
        let (next_text, count) = replace_candidate_source(&text, &candidate.from, &candidate.to);
        if count == 0 {
            continue;
        }
        for _ in 0..count {
            matches.push(PersonalTermMatch {
                from: candidate.from.clone(),
                to: candidate.to.clone(),
                phrase: candidate.phrase.clone(),
                app_matchers: candidate.app_matchers.clone(),
            });
        }
        text = next_text;
    }

    PersonalTermResolution { text, matches }
}

pub fn has_personal_term_correction_candidates(
    entries: &[DictionaryEntry],
    app_name: Option<&str>,
    app_bundle_id: Option<&str>,
) -> bool {
    let conflicting_sources = conflicting_sources(entries, app_name, app_bundle_id);
    entries.iter().any(|entry| {
        if !entry.enabled || entry.phrase.trim().is_empty() {
            return false;
        }
        if !matches_app(&entry.app_matchers, app_name, app_bundle_id) {
            return false;
        }
        entry
            .wrong_transcripts
            .iter()
            .chain(entry.pronunciation_aliases.iter())
            .any(|source| {
                let normalized = normalize_source(source);
                !normalized.is_empty()
                    && normalized != normalize_source(&entry.phrase)
                    && !conflicting_sources.contains(&normalized)
            })
    })
}

fn priority_rank(priority: &TermPriority) -> u8 {
    match priority {
        TermPriority::Normal => 0,
        TermPriority::High => 1,
    }
}

fn effective_priority(entry: &DictionaryEntry) -> TermPriority {
    if entry.priority == TermPriority::High && entry.app_matchers.is_empty() {
        return TermPriority::Normal;
    }
    entry.priority.clone()
}

fn conflicting_sources(
    entries: &[DictionaryEntry],
    app_name: Option<&str>,
    app_bundle_id: Option<&str>,
) -> HashSet<String> {
    let mut by_source: HashMap<String, HashSet<String>> = HashMap::new();
    for entry in entries {
        if !entry.enabled || entry.phrase.trim().is_empty() {
            continue;
        }
        if !matches_app(&entry.app_matchers, app_name, app_bundle_id) {
            continue;
        }
        for source in entry
            .wrong_transcripts
            .iter()
            .chain(entry.pronunciation_aliases.iter())
        {
            let normalized = normalize_source(source);
            if normalized.is_empty() || normalized == normalize_source(&entry.phrase) {
                continue;
            }
            by_source
                .entry(normalized)
                .or_default()
                .insert(normalize_source(&entry.phrase));
        }
    }
    by_source
        .into_iter()
        .filter_map(|(source, phrases)| (phrases.len() > 1).then_some(source))
        .collect()
}

fn normalize_source(value: &str) -> String {
    value.trim().to_lowercase()
}

fn replace_candidate_source(input: &str, source: &str, replacement: &str) -> (String, usize) {
    if source.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return replace_ascii_case_insensitive(input, source, replacement);
    }
    let count = input.matches(source).count();
    (input.replace(source, replacement), count)
}

fn replace_ascii_case_insensitive(input: &str, source: &str, replacement: &str) -> (String, usize) {
    if source.is_empty() {
        return (input.to_string(), 0);
    }

    let mut output = String::with_capacity(input.len());
    let mut last_end = 0;
    let mut cursor = 0;
    let mut count = 0;

    while cursor < input.len() {
        let slice = &input[cursor..];
        if let Some(match_len) = ascii_case_insensitive_prefix_len(slice, source) {
            output.push_str(&input[last_end..cursor]);
            output.push_str(replacement);
            cursor += match_len;
            last_end = cursor;
            count += 1;
            continue;
        }

        let Some(ch) = slice.chars().next() else {
            break;
        };
        cursor += ch.len_utf8();
    }

    if count == 0 {
        return (input.to_string(), 0);
    }
    output.push_str(&input[last_end..]);
    (output, count)
}

fn ascii_case_insensitive_prefix_len(input: &str, source: &str) -> Option<usize> {
    let mut input_chars = input.char_indices();
    let mut end = 0;

    for expected in source.chars() {
        let (offset, actual) = input_chars.next()?;
        if !chars_match_ascii_case_insensitive(actual, expected) {
            return None;
        }
        end = offset + actual.len_utf8();
    }

    Some(end)
}

fn chars_match_ascii_case_insensitive(actual: char, expected: char) -> bool {
    if actual.is_ascii_alphabetic() && expected.is_ascii_alphabetic() {
        return actual.eq_ignore_ascii_case(&expected);
    }
    actual == expected
}

pub fn validate_personal_term_priority(
    phrase: &str,
    priority: &TermPriority,
) -> Result<(), &'static str> {
    if priority == &TermPriority::High
        && phrase.trim().chars().count() < 2
        && phrase.trim().chars().any(is_cjk)
    {
        return Err("short Chinese terms cannot use high priority");
    }
    Ok(())
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

fn matches_app(matchers: &[String], app_name: Option<&str>, app_bundle_id: Option<&str>) -> bool {
    if matchers.is_empty() {
        return true;
    }
    let app_name = app_name.unwrap_or_default().to_lowercase();
    let app_bundle_id = app_bundle_id.unwrap_or_default().to_lowercase();
    let normalized_matchers: Vec<String> = matchers
        .iter()
        .map(|matcher| matcher.trim().to_lowercase())
        .filter(|matcher| !matcher.is_empty())
        .collect();
    if normalized_matchers.is_empty() {
        return true;
    }
    if normalized_matchers
        .iter()
        .any(|matcher| matches!(matcher.as_str(), "*" | "global" | "全局"))
    {
        return true;
    }
    normalized_matchers
        .iter()
        .any(|matcher| app_name.contains(matcher) || app_bundle_id.contains(matcher))
}

#[cfg(test)]
mod tests {
    use crate::types::{DictionaryEntry, TermPriority};

    use super::{has_personal_term_correction_candidates, resolve_personal_terms};

    fn entry(phrase: &str) -> DictionaryEntry {
        DictionaryEntry {
            id: phrase.to_string(),
            phrase: phrase.to_string(),
            note: None,
            enabled: true,
            hits: 0,
            created_at: String::new(),
            pronunciation_aliases: Vec::new(),
            wrong_transcripts: Vec::new(),
            app_matchers: Vec::new(),
            priority: TermPriority::Normal,
        }
    }

    #[test]
    fn personal_terms_replace_wrong_transcript_with_phrase() {
        let mut codex = entry("Codex");
        codex.wrong_transcripts = vec!["代码克斯".into()];

        let resolved = resolve_personal_terms("打开代码克斯项目", &[codex], None, None);

        assert_eq!(resolved.text, "打开Codex项目");
        assert_eq!(resolved.matches.len(), 1);
        assert_eq!(resolved.matches[0].from, "代码克斯");
        assert_eq!(resolved.matches[0].to, "Codex");
    }

    #[test]
    fn personal_terms_ignore_disabled_entries() {
        let mut codex = entry("Codex");
        codex.enabled = false;
        codex.wrong_transcripts = vec!["代码克斯".into()];

        let resolved = resolve_personal_terms("打开代码克斯项目", &[codex], None, None);

        assert_eq!(resolved.text, "打开代码克斯项目");
        assert!(resolved.matches.is_empty());
    }

    #[test]
    fn correction_candidates_ignore_disabled_entries() {
        let mut codex = entry("Codex");
        codex.enabled = false;
        codex.wrong_transcripts = vec!["代码克斯".into()];

        assert!(!has_personal_term_correction_candidates(
            &[codex],
            None,
            None
        ));
    }

    #[test]
    fn correction_candidates_include_enabled_wrong_transcripts() {
        let mut codex = entry("Codex");
        codex.wrong_transcripts = vec!["代码克斯".into()];

        assert!(has_personal_term_correction_candidates(
            &[codex],
            None,
            None
        ));
    }

    #[test]
    fn personal_terms_ignore_non_matching_apps() {
        let mut codex = entry("Codex");
        codex.wrong_transcripts = vec!["代码克斯".into()];
        codex.app_matchers = vec!["Xcode".into()];

        let resolved = resolve_personal_terms(
            "打开代码克斯项目",
            &[codex],
            Some("Notes"),
            Some("com.apple.Notes"),
        );

        assert_eq!(resolved.text, "打开代码克斯项目");
        assert!(resolved.matches.is_empty());
    }

    #[test]
    fn personal_terms_apply_high_priority_before_normal_priority() {
        let mut normal = entry("Code");
        normal.wrong_transcripts = vec!["代码克斯".into()];

        let mut high = entry("Codex");
        high.wrong_transcripts = vec!["代码".into()];
        high.priority = TermPriority::High;
        high.app_matchers = vec!["Cursor".into()];

        let resolved =
            resolve_personal_terms("打开代码克斯项目", &[normal, high], Some("Cursor"), None);

        assert_eq!(resolved.text, "打开Codex克斯项目");
        assert_eq!(resolved.matches[0].phrase, "Codex");
    }

    #[test]
    fn personal_terms_apply_longer_source_before_shorter_source() {
        let mut short = entry("Code");
        short.wrong_transcripts = vec!["代码".into()];

        let mut long = entry("Codex");
        long.wrong_transcripts = vec!["代码克斯".into()];

        let resolved = resolve_personal_terms("打开代码克斯项目", &[short, long], None, None);

        assert_eq!(resolved.text, "打开Codex项目");
        assert_eq!(resolved.matches[0].from, "代码克斯");
    }

    #[test]
    fn personal_terms_accept_pronunciation_aliases_as_exact_sources() {
        let mut codex = entry("Codex");
        codex.pronunciation_aliases = vec!["code x".into()];

        let resolved = resolve_personal_terms("open code x workspace", &[codex], None, None);

        assert_eq!(resolved.text, "open Codex workspace");
        assert_eq!(resolved.matches[0].from, "code x");
    }

    #[test]
    fn personal_terms_match_ascii_sources_case_insensitively() {
        let mut codex = entry("Codex");
        codex.pronunciation_aliases = vec!["code x".into()];

        let resolved = resolve_personal_terms("open Code X workspace", &[codex], None, None);

        assert_eq!(resolved.text, "open Codex workspace");
        assert_eq!(resolved.matches.len(), 1);
        assert_eq!(resolved.matches[0].from, "code x");
    }

    #[test]
    fn personal_terms_match_mixed_cjk_ascii_sources_case_insensitively() {
        let mut option = entry("右 Option");
        option.wrong_transcripts = vec!["右option".into()];

        let resolved = resolve_personal_terms("按右Option开始听写", &[option], None, None);

        assert_eq!(resolved.text, "按右 Option开始听写");
        assert_eq!(resolved.matches.len(), 1);
        assert_eq!(resolved.matches[0].from, "右option");
    }

    #[test]
    fn personal_terms_skip_conflicting_sources() {
        let mut codex = entry("Codex");
        codex.wrong_transcripts = vec!["代码".into()];

        let mut code = entry("Code");
        code.wrong_transcripts = vec!["代码".into()];

        let resolved = resolve_personal_terms("打开代码项目", &[codex, code], None, None);

        assert_eq!(resolved.text, "打开代码项目");
        assert!(resolved.matches.is_empty());
    }

    #[test]
    fn global_high_priority_behaves_like_normal_priority() {
        let mut short = entry("Ming");
        short.wrong_transcripts = vec!["明".into()];
        short.priority = TermPriority::High;

        let mut long = entry("tomorrow");
        long.wrong_transcripts = vec!["明天".into()];

        let resolved = resolve_personal_terms("明天见", &[short, long], None, None);

        assert_eq!(resolved.text, "tomorrow见");
        assert_eq!(resolved.matches[0].phrase, "tomorrow");
    }

    #[test]
    fn scoped_high_priority_keeps_high_priority() {
        let mut short = entry("Ming");
        short.wrong_transcripts = vec!["明".into()];
        short.priority = TermPriority::High;
        short.app_matchers = vec!["Cursor".into()];

        let mut long = entry("tomorrow");
        long.wrong_transcripts = vec!["明天".into()];

        let resolved = resolve_personal_terms("明天见", &[short, long], Some("Cursor"), None);

        assert_eq!(resolved.text, "Ming天见");
        assert_eq!(resolved.matches[0].phrase, "Ming");
        assert_eq!(resolved.matches[0].app_matchers, vec!["Cursor"]);
    }

    #[test]
    fn explicit_global_matcher_keeps_high_priority_global() {
        let mut short = entry("Ming");
        short.wrong_transcripts = vec!["明".into()];
        short.priority = TermPriority::High;
        short.app_matchers = vec!["*".into()];

        let mut long = entry("tomorrow");
        long.wrong_transcripts = vec!["明天".into()];

        let resolved = resolve_personal_terms("明天见", &[short, long], None, None);

        assert_eq!(resolved.text, "Ming天见");
        assert_eq!(resolved.matches[0].app_matchers, vec!["*"]);
    }

    #[test]
    fn validation_rejects_short_chinese_high_priority_terms() {
        assert!(super::validate_personal_term_priority("我", &TermPriority::High).is_err());
        assert!(super::validate_personal_term_priority("Codex", &TermPriority::High).is_ok());
        assert!(super::validate_personal_term_priority("我们", &TermPriority::High).is_ok());
    }
}
