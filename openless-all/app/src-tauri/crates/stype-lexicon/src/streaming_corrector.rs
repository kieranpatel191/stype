//! Sliding-Window Lookahead Streaming Corrector (`Liquid Ink` True Streaming Engine).
//!
//! Solves the classic streaming-vs-accuracy dilemma:
//! Previously, enabling personal vocabulary or correction rules disabled live token streaming
//! completely because multi-character homophones (e.g. SSE chunk 1 `"克劳"` + chunk 2 `"德"`)
//! straddle chunk boundaries.
//!
//! `StreamingLookaheadCorrector` holds back only a tiny bounded tail window (`<= 14` chars,
//! and `0` chars at unambiguous clause boundaries `，。！？；：\n`), applies Aho-Corasick exact
//! aliases + 20,892-Hanzi Pinyin/English skeleton homophones + literal correction rules on the
//! rolling tail, and emits guaranteed-stable characters immediately to the OS keystroke typer!

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};

use crate::phonetic::{apply_phonetic_lexicon_pass_with_fuzzy, PhoneticLexiconHit};

#[derive(Debug, Clone)]
pub struct StreamingAliasRule {
    pub from: String,
    pub to: String,
}

pub struct StreamingLookaheadCorrector {
    canonical_phrases: Vec<String>,
    fuzzy_mandarin: bool,
    exact_ac: Option<AhoCorasick>,
    exact_replacements: Vec<String>,
    holdback_chars: usize,
    buffer: String,
    hits: Vec<PhoneticLexiconHit>,
}

const MIN_HOLDBACK_CHARS: usize = 6;
const MAX_HOLDBACK_CHARS: usize = 14;

fn is_hard_clause_boundary(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '！' | '？' | '；' | '：' | '\n' | '\r' | '!' | '?' | ';'
    )
}

fn is_ascii_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

impl StreamingLookaheadCorrector {
    pub fn new(
        canonical_phrases: Vec<String>,
        alias_rules: Vec<StreamingAliasRule>,
        fuzzy_mandarin: bool,
    ) -> Self {
        let mut patterns = Vec::new();
        let mut replacements = Vec::new();
        let mut max_pattern_chars = MIN_HOLDBACK_CHARS;

        for phrase in &canonical_phrases {
            let len = phrase.trim().chars().count();
            if len > max_pattern_chars {
                max_pattern_chars = len;
            }
        }

        for rule in alias_rules {
            let from_trimmed = rule.from.trim();
            let to_trimmed = rule.to.trim();
            if from_trimmed.is_empty()
                || to_trimmed.is_empty()
                || from_trimmed.eq_ignore_ascii_case(to_trimmed)
            {
                continue;
            }
            let pat_chars = from_trimmed.chars().count();
            if pat_chars > max_pattern_chars {
                max_pattern_chars = pat_chars;
            }
            patterns.push(from_trimmed.to_string());
            replacements.push(to_trimmed.to_string());
        }

        let exact_ac = if patterns.is_empty() {
            None
        } else {
            AhoCorasickBuilder::new()
                .ascii_case_insensitive(true)
                .match_kind(MatchKind::LeftmostLongest)
                .build(&patterns)
                .ok()
        };

        let holdback_chars = max_pattern_chars.clamp(MIN_HOLDBACK_CHARS, MAX_HOLDBACK_CHARS);

        Self {
            canonical_phrases,
            fuzzy_mandarin,
            exact_ac,
            exact_replacements: replacements,
            holdback_chars,
            buffer: String::new(),
            hits: Vec::new(),
        }
    }

    fn rewrite_buffer(&mut self) {
        if self.buffer.is_empty() {
            return;
        }

        // 1. Exact alias & literal correction rules (LeftmostLongest + ASCII word boundary guard)
        if let Some(ac) = &self.exact_ac {
            let mut out = String::with_capacity(self.buffer.len());
            let mut last = 0usize;
            for mat in ac.find_iter(&self.buffer) {
                let slice = &self.buffer[mat.start()..mat.end()];
                if slice.is_ascii() {
                    let prev_ok = self.buffer[..mat.start()]
                        .chars()
                        .next_back()
                        .map(|c| !is_ascii_word_char(c))
                        .unwrap_or(true);
                    let next_ok = self.buffer[mat.end()..]
                        .chars()
                        .next()
                        .map(|c| !is_ascii_word_char(c))
                        .unwrap_or(true);
                    if !prev_ok || !next_ok {
                        continue;
                    }
                }
                let target = &self.exact_replacements[mat.pattern().as_usize()];
                if slice == target {
                    continue;
                }
                out.push_str(&self.buffer[last..mat.start()]);
                out.push_str(target);
                self.hits.push(PhoneticLexiconHit {
                    from: slice.to_string(),
                    to: target.clone(),
                    match_kind: "streamAlias".to_string(),
                });
                last = mat.end();
            }
            if last > 0 {
                out.push_str(&self.buffer[last..]);
                self.buffer = out;
            }
        }

        // 2. Phonetic & tech homophone pass (20,892 Hanzi Pinyin + English consonant skeleton)
        if !self.canonical_phrases.is_empty() {
            let (rewritten, new_hits) = apply_phonetic_lexicon_pass_with_fuzzy(
                &self.buffer,
                &self.canonical_phrases,
                self.fuzzy_mandarin,
            );
            if rewritten != self.buffer {
                self.buffer = rewritten;
                self.hits.extend(new_hits);
            }
        }
    }

    /// Feeds a streaming LLM delta and returns the prefix that is guaranteed safe to type now.
    pub fn push_delta(&mut self, delta: &str) -> String {
        if delta.is_empty() {
            return String::new();
        }
        self.buffer.push_str(delta);

        // If the buffer contains an unambiguous clause boundary (`，。！？\n`), rewrite everything
        // up to and including the last clause boundary and emit it with ZERO holdback lag!
        if let Some((boundary_byte_end, _)) = self
            .buffer
            .char_indices()
            .filter(|&(_, ch)| is_hard_clause_boundary(ch))
            .next_back()
        {
            let split_at = boundary_byte_end
                + self.buffer[boundary_byte_end..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(0);
            let tail = self.buffer.split_off(split_at);
            self.rewrite_buffer();
            let emitted = std::mem::take(&mut self.buffer);
            self.buffer = tail;
            return emitted;
        }

        self.rewrite_buffer();
        let total_chars = self.buffer.chars().count();
        if total_chars <= self.holdback_chars {
            return String::new();
        }

        // Safe emit point: keep at least `holdback_chars` in buffer, AND avoid splitting in the
        // middle of an ongoing ASCII identifier token!
        let target_emit_chars = total_chars - self.holdback_chars;
        let mut emit_byte_idx = self
            .buffer
            .char_indices()
            .nth(target_emit_chars)
            .map(|(i, _)| i)
            .unwrap_or(0);

        // If `emit_byte_idx` lands inside an ASCII word, step back to the start of that ASCII word
        while emit_byte_idx > 0 {
            let prev_ch = self.buffer[..emit_byte_idx].chars().next_back();
            let next_ch = self.buffer[emit_byte_idx..].chars().next();
            if prev_ch.is_some_and(is_ascii_word_char) && next_ch.is_some_and(is_ascii_word_char) {
                emit_byte_idx -= prev_ch.map(char::len_utf8).unwrap_or(1);
            } else {
                break;
            }
        }

        if emit_byte_idx == 0 {
            return String::new();
        }

        let remaining = self.buffer.split_off(emit_byte_idx);
        std::mem::replace(&mut self.buffer, remaining)
    }

    /// Flushes all remaining buffered characters at stream completion.
    pub fn finish(&mut self) -> (String, Vec<PhoneticLexiconHit>) {
        self.rewrite_buffer();
        let tail = std::mem::take(&mut self.buffer);
        let hits = std::mem::take(&mut self.hits);
        (tail, hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_cross_chunk_chinese_and_english_homophones_without_losing_chars() {
        let mut corrector = StreamingLookaheadCorrector::new(
            vec!["Claude".to_string(), "FinalizeOrderGuard".to_string()],
            vec![StreamingAliasRule {
                from: "小李".to_string(),
                to: "小张".to_string(),
            }],
            true,
        );

        let mut typed = String::new();
        // Split "克劳德" and "小李" right across SSE token boundaries!
        for chunk in [
            "今天我们用克",
            "劳德配合小",
            "李重构了",
            " FinalizeOrder",
            "Guard，速度非常快。",
        ] {
            typed.push_str(&corrector.push_delta(chunk));
        }
        let (tail, hits) = corrector.finish();
        typed.push_str(&tail);

        assert_eq!(
            typed,
            "今天我们用Claude配合小张重构了 FinalizeOrderGuard，速度非常快。"
        );
        assert!(hits.len() >= 2);
    }

    #[test]
    fn flushes_immediately_at_clause_punctuation_for_zero_perceived_lag() {
        let mut corrector =
            StreamingLookaheadCorrector::new(vec!["Stype".to_string()], Vec::new(), true);
        let emitted = corrector.push_delta("你好斯泰普，");
        assert_eq!(emitted, "你好Stype，");
        let (tail, _) = corrector.finish();
        assert!(tail.is_empty());
    }
}
