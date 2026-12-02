//! Chatterfly-inspired inline spoken meta-commands:
//! 1. Orthographic & pronoun clarifications mid-speech ("女字旁的她", "弓长张", "全大写的 API")
//! 2. Trailing spoken task directives ("……翻译成英文", "……整理成要点清单")

use std::sync::OnceLock;

use regex::Regex;
use stype_domain::{
    AppliedInlineCommand, InlineCommandKind, InlineCommandParseResult, TrailingActionDirective,
};

struct OrthographicRule {
    phrase: &'static str,
    target_char: char,
    homophone_targets: &'static [char],
    replace_all_in_window: bool,
}

const ORTHOGRAPHIC_RULES: &[OrthographicRule] = &[
    // Pronoun gender clarifications (Chatterfly Scene 1: "等他来了再开——女字旁的她！")
    OrthographicRule {
        phrase: "女字旁的她",
        target_char: '她',
        homophone_targets: &['他', '它', '她'],
        replace_all_in_window: true,
    },
    OrthographicRule {
        phrase: "单人旁的他",
        target_char: '他',
        homophone_targets: &['她', '它', '他'],
        replace_all_in_window: true,
    },
    OrthographicRule {
        phrase: "宝盖头的它",
        target_char: '它',
        homophone_targets: &['他', '她', '它'],
        replace_all_in_window: true,
    },
    // Common Chinese surname & character clarifications
    OrthographicRule {
        phrase: "弓长张",
        target_char: '张',
        homophone_targets: &['章', '彰', '璋', '张'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "立早章",
        target_char: '章',
        homophone_targets: &['张', '彰', '璋', '章'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "木子李",
        target_char: '李',
        homophone_targets: &['理', '里', '礼', '梨', '李'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "双口吕",
        target_char: '吕',
        homophone_targets: &['旅', '履', '铝', '吕'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "口天吴",
        target_char: '吴',
        homophone_targets: &['无', '吾', '梧', '武', '胡', '吴'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "言午许",
        target_char: '许',
        homophone_targets: &['徐', '栩', '旭', '许'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "双人旁的徐",
        target_char: '徐',
        homophone_targets: &['许', '蓄', '旭', '徐'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "双人徐",
        target_char: '徐',
        homophone_targets: &['许', '蓄', '旭', '徐'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "草头黄",
        target_char: '黄',
        homophone_targets: &['王', '皇', '凰', '黄'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "草字头的黄",
        target_char: '黄',
        homophone_targets: &['王', '皇', '凰', '黄'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "三横王",
        target_char: '王',
        homophone_targets: &['黄', '汪', '亡', '王'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "耳东陈",
        target_char: '陈',
        homophone_targets: &['程', '成', '晨', '尘', '陈'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "双耳旁的陈",
        target_char: '陈',
        homophone_targets: &['程', '成', '晨', '尘', '陈'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "禾木程",
        target_char: '程',
        homophone_targets: &['陈', '成', '诚', '城', '程'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "禾木旁的程",
        target_char: '程',
        homophone_targets: &['陈', '成', '诚', '城', '程'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "古月胡",
        target_char: '胡',
        homophone_targets: &['湖', '狐', '壶', '吴', '胡'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "文刀刘",
        target_char: '刘',
        homophone_targets: &['留', '流', '柳', '牛', '刘'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "木易杨",
        target_char: '杨',
        homophone_targets: &['洋', '阳', '扬', '羊', '杨'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "双木林",
        target_char: '林',
        homophone_targets: &['琳', '霖', '临', '凌', '林'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "王字旁的琳",
        target_char: '琳',
        homophone_targets: &['林', '霖', '临', '琳'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "雨字头的霖",
        target_char: '霖',
        homophone_targets: &['林', '琳', '临', '霖'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "三点水的清",
        target_char: '清',
        homophone_targets: &['青', '轻', '晴', '倾', '清'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "日字旁的晴",
        target_char: '晴',
        homophone_targets: &['情', '晴', '清', '青'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "竖心旁的情",
        target_char: '情',
        homophone_targets: &['晴', '清', '青', '情'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "金字旁的钟",
        target_char: '钟',
        homophone_targets: &['中', '忠', '终', '周', '钟'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "走肖赵",
        target_char: '赵',
        homophone_targets: &['照', '兆', '召', '赵'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "草字头的蓝",
        target_char: '蓝',
        homophone_targets: &['兰', '篮', '拦', '岚', '蓝'],
        replace_all_in_window: false,
    },
    OrthographicRule {
        phrase: "竹字头的篮",
        target_char: '篮',
        homophone_targets: &['蓝', '兰', '拦', '篮'],
        replace_all_in_window: false,
    },
];

pub fn parse_and_apply_inline_commands(input: &str) -> InlineCommandParseResult {
    let mut working = input.to_string();
    let mut applied = Vec::new();

    // 1. Apply spoken Chinese orthographic clarifications ("……女字旁的她！")
    for rule in ORTHOGRAPHIC_RULES {
        while let Some(byte_pos) = working.find(rule.phrase) {
            let prefix_end = trim_connector_prefix(&working, byte_pos);
            let suffix_end = trim_trailing_punct(&working, byte_pos + rule.phrase.len());
            let mut prefix_chars: Vec<char> = working[..prefix_end].chars().collect();
            let window_len = if rule.replace_all_in_window { 36 } else { 18 };
            let win_start = prefix_chars.len().saturating_sub(window_len);

            let mut replaced_any = false;
            if rule.replace_all_in_window {
                for ch in prefix_chars[win_start..].iter_mut() {
                    if rule.homophone_targets.contains(ch) {
                        *ch = rule.target_char;
                        replaced_any = true;
                    }
                }
            } else {
                for ch in prefix_chars[win_start..].iter_mut().rev() {
                    if rule.homophone_targets.contains(ch) {
                        *ch = rule.target_char;
                        replaced_any = true;
                        break;
                    }
                }
            }

            if !replaced_any {
                break;
            }

            let rebuilt_prefix: String = prefix_chars.into_iter().collect();
            let remainder = &working[suffix_end..];
            working = join_cleanly(&rebuilt_prefix, remainder);
            applied.push(AppliedInlineCommand {
                kind: InlineCommandKind::CharClarification,
                spoken_phrase: rule.phrase.to_string(),
                replacement_summary: format!("{} -> {}", rule.phrase, rule.target_char),
            });
        }
    }

    // 2. Apply English inline case commands ("全大写的 api" -> "API")
    working = apply_english_case_commands(&working, &mut applied);

    // 3. Extract trailing translation or structural directive ("……翻译成英文")
    let trailing_directive = extract_trailing_directive(&mut working, &mut applied);

    InlineCommandParseResult {
        cleaned_transcript: working.trim().to_string(),
        applied_commands: applied,
        trailing_directive,
    }
}

fn trim_connector_prefix(text: &str, phrase_byte_pos: usize) -> usize {
    let before = &text[..phrase_byte_pos];
    let connectors = [
        "不对是",
        "不对，是",
        "啊不对是",
        "是那个",
        "是",
        "—",
        "——",
        "，",
        ",",
        "。",
        "、",
        " ",
    ];
    let mut trimmed = before;
    let mut changed = true;
    while changed {
        changed = false;
        for conn in connectors {
            if let Some(stripped) = trimmed.strip_suffix(conn) {
                trimmed = stripped;
                changed = true;
            }
        }
    }
    trimmed.len()
}

fn trim_trailing_punct(text: &str, after_byte_pos: usize) -> usize {
    let rest = &text[after_byte_pos..];
    let mut consumed = 0usize;
    for ch in rest.chars() {
        if matches!(ch, '！' | '!' | '。' | '，' | ',' | '、' | ' ') {
            consumed += ch.len_utf8();
        } else {
            break;
        }
    }
    after_byte_pos + consumed
}

fn join_cleanly(left: &str, right: &str) -> String {
    let l = left.trim_end();
    let r = right.trim_start();
    if r.is_empty() {
        return format!("{l}。");
    }
    if l.ends_with(['，', '。', '！', '？', ',', '.', '!', '?']) {
        format!("{l}{r}")
    } else {
        format!("{l}，{r}")
    }
}

fn apply_english_case_commands(text: &str, applied: &mut Vec<AppliedInlineCommand>) -> String {
    static UPPER_RE: OnceLock<Regex> = OnceLock::new();
    static LOWER_RE: OnceLock<Regex> = OnceLock::new();

    let upper_re = UPPER_RE.get_or_init(|| {
        Regex::new(r"(?i)全大写(?:的)?\s*([a-z][a-z0-9_-]{1,24})").expect("valid upper regex")
    });
    let lower_re = LOWER_RE.get_or_init(|| {
        Regex::new(r"(?i)全小写(?:的)?\s*([a-z][a-z0-9_-]{1,24})").expect("valid lower regex")
    });

    let mut out = upper_re
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let word = caps[1].to_ascii_uppercase();
            applied.push(AppliedInlineCommand {
                kind: InlineCommandKind::CaseTransform,
                spoken_phrase: caps[0].to_string(),
                replacement_summary: format!("-> {word}"),
            });
            word
        })
        .into_owned();

    out = lower_re
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            let word = caps[1].to_ascii_lowercase();
            applied.push(AppliedInlineCommand {
                kind: InlineCommandKind::CaseTransform,
                spoken_phrase: caps[0].to_string(),
                replacement_summary: format!("-> {word}"),
            });
            word
        })
        .into_owned();
    out
}

fn extract_trailing_directive(
    working: &mut String,
    applied: &mut Vec<AppliedInlineCommand>,
) -> TrailingActionDirective {
    static TRANSLATE_RE: OnceLock<Regex> = OnceLock::new();
    static FORMAT_RE: OnceLock<Regex> = OnceLock::new();

    let translate_re = TRANSLATE_RE.get_or_init(|| {
        Regex::new(
            r"[，,。.、—\s]*(?:请你?|帮我|麻烦)?(?:把(?:这段话|上面|这句话))?(?:翻译成|译成|翻成|转成)(英文|英语|日文|日语|韩文|韩语|法文|法语|德文|德语|西班牙语|俄语|繁体中文|繁体)[。！!？?\s]*$",
        )
        .expect("valid trailing translate regex")
    });

    if let Some(m) = translate_re.captures(working) {
        let full_match = m.get(0).expect("group 0");
        let body = working[..full_match.start()].trim();
        // Guard: only treat as trailing directive when there is actual content before it!
        if body.chars().count() >= 2 {
            let raw_lang = m[1].to_string();
            let normalized_lang = match raw_lang.as_str() {
                "英文" | "英语" => "English",
                "日文" | "日语" => "Japanese",
                "韩文" | "韩语" => "Korean",
                "法文" | "法语" => "French",
                "德文" | "德语" => "German",
                "西班牙语" => "Spanish",
                "俄语" => "Russian",
                "繁体中文" | "繁体" => "Traditional Chinese",
                other => other,
            }
            .to_string();
            let spoken = full_match.as_str().trim().to_string();
            *working = body.to_string();
            applied.push(AppliedInlineCommand {
                kind: InlineCommandKind::TrailingTranslate,
                spoken_phrase: spoken,
                replacement_summary: format!("翻译目标 -> {normalized_lang}"),
            });
            return TrailingActionDirective::Translate {
                target_language: normalized_lang,
            };
        }
    }

    let format_re = FORMAT_RE.get_or_init(|| {
        Regex::new(
            r"[，,。.、—\s]*(?:请你?|帮我)?(?:把(?:这段话|上面))?(?:整理成|列成|排成|变成)(要点清单|要点|待办清单|待办事项|步骤清单|正式邮件)[。！!？?\s]*$",
        )
        .expect("valid trailing format regex")
    });

    if let Some(m) = format_re.captures(working) {
        let full_match = m.get(0).expect("group 0");
        let body = working[..full_match.start()].trim();
        if body.chars().count() >= 4 {
            let hint = m[1].to_string();
            let spoken = full_match.as_str().trim().to_string();
            *working = body.to_string();
            applied.push(AppliedInlineCommand {
                kind: InlineCommandKind::TrailingFormat,
                spoken_phrase: spoken,
                replacement_summary: format!("排版结构 -> {hint}"),
            });
            return TrailingActionDirective::FormatStructure { style_hint: hint };
        }
    }

    TrailingActionDirective::None
}

/// Determines whether a spoken utterance should automatically route to the `✦ AI Command` track
/// instead of literal dictation polish.
///
/// - When `has_selection` is `true`, detects surgical edit/rewrite/translate/summarize instructions
///   aimed at the active text selection.
/// - When `has_selection` is `false`, detects explicit utterance-leading generative imperatives
///   (e.g. "帮我写一段…", "请起草…", "用 Python 写…", "Write a …") while never hijacking mid-sentence speech.
pub fn classify_voice_command_intent(text: &str, has_selection: bool) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }

    if has_selection {
        const SELECTION_EDIT_CUES: &[&str] = &[
            "把这段",
            "把这个",
            "把上面",
            "把选中",
            "把这句",
            "改写",
            "重写",
            "润色一下",
            "修改一下",
            "改成",
            "改为",
            "翻译",
            "译成",
            "总结",
            "概括",
            "提炼",
            "精简",
            "缩写",
            "缩短",
            "扩写",
            "展开写",
            "语气",
            "委婉",
            "礼貌一点",
            "正式一点",
            "解释一下",
            "纠错",
            "检查语法",
            "整理成",
            "列成",
        ];
        if SELECTION_EDIT_CUES.iter().any(|cue| trimmed.contains(cue)) {
            return true;
        }
        let lower = trimmed.to_ascii_lowercase();
        const EN_SELECTION_CUES: &[&str] = &[
            "rewrite",
            "rephrase",
            "translate",
            "summarize",
            "shorten",
            "make this",
            "make it more",
            "fix grammar",
            "explain this",
            "turn this into",
        ];
        if EN_SELECTION_CUES.iter().any(|cue| lower.contains(cue)) {
            return true;
        }
    }

    // Strip optional polite conversational openers before checking leading generative imperatives.
    let mut lead = trimmed;
    for opener in [
        "请问", "请帮我", "麻烦帮我", "麻烦你", "麻烦", "请你", "请", "帮我", "给我", "替我",
        "喂，", "嘿，", "AI，", "AI ",
    ] {
        if let Some(rest) = lead.strip_prefix(opener) {
            let rest = rest.trim_start_matches(['，', ',', ' ']);
            // Note: if the opener itself was "帮我"/"请帮我"/"给我"/"替我", check generative verbs directly!
            if matches!(opener, "请帮我" | "麻烦帮我" | "帮我" | "给我" | "替我") {
                const AFTER_HELP_VERBS: &[&str] = &[
                    "写", "起草", "生成", "拟", "列一个", "列一下", "列几", "编一个", "编一段",
                    "回复", "回一条", "回一封", "想一个", "想几个", "总结", "翻译", "解释",
                    "构思", "设计一段", "写段", "写封", "写篇", "写个", "介绍", "讲讲", "讲一下",
                    "分析", "对比", "解答", "回答", "计算", "算一下", "推荐", "润色", "改写",
                ];
                if AFTER_HELP_VERBS.iter().any(|v| rest.starts_with(v)) {
                    return true;
                }
            }
            lead = rest;
            break;
        }
    }

    const DIRECT_GENERATIVE_PREFIXES: &[&str] = &[
        "写一封",
        "写一段",
        "写一篇",
        "写一个",
        "写个",
        "写条",
        "起草一",
        "生成一",
        "拟一封",
        "拟一段",
        "列一个",
        "列一份",
        "介绍一下",
        "解释一下",
        "科普一下",
        "请解释",
        "请介绍",
        "什么是",
        "用英文写",
        "用中文写",
        "用日文写",
        "用韩文写",
        "用python写",
        "用rust写",
        "用typescript写",
        "用js写",
        "用sql写",
    ];
    let lead_lower = lead.to_lowercase();
    let compact_lead: String = lead_lower.chars().filter(|c| !c.is_whitespace()).collect();
    if DIRECT_GENERATIVE_PREFIXES
        .iter()
        .any(|p| compact_lead.starts_with(p))
    {
        return true;
    }

    const EN_GENERATIVE_PREFIXES: &[&str] = &[
        "write a ",
        "write an ",
        "draft a ",
        "draft an ",
        "generate a ",
        "compose a ",
    ];
    EN_GENERATIVE_PREFIXES
        .iter()
        .any(|p| lead_lower.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_chatterfly_pronoun_clarification_scene_1() {
        let raw = "大家七点半前到吧，因为小雨他八点到。灯先关着，等他来了再开——女字旁的她！哦对了，礼物大家AA吧";
        let res = parse_and_apply_inline_commands(raw);
        assert!(res.cleaned_transcript.contains("因为小雨她八点到"));
        assert!(res.cleaned_transcript.contains("等她来了再开"));
        assert!(!res.cleaned_transcript.contains("女字旁的她"));
        assert_eq!(res.applied_commands.len(), 1);
    }

    #[test]
    fn resolves_chatterfly_trailing_translation_scene_3() {
        let raw = "Molly，我们明天4点在场馆门口见吧，然后一起去排队买应援，翻译成英文。";
        let res = parse_and_apply_inline_commands(raw);
        assert_eq!(
            res.cleaned_transcript,
            "Molly，我们明天4点在场馆门口见吧，然后一起去排队买应援"
        );
        assert_eq!(
            res.trailing_directive,
            TrailingActionDirective::Translate {
                target_language: "English".to_string()
            }
        );
    }

    #[test]
    fn resolves_surname_and_uppercase_inline_commands() {
        let raw = "把这个接口交给小章跟进，弓长张，顺便检查一下全大写的 api 密钥";
        let res = parse_and_apply_inline_commands(raw);
        assert!(res.cleaned_transcript.contains("小张跟进"));
        assert!(!res.cleaned_transcript.contains("弓长张"));
        assert!(res.cleaned_transcript.contains("API"));
    }

    #[test]
    fn classifies_generative_and_selection_voice_commands_safely() {
        assert!(classify_voice_command_intent("帮我写一段委婉拒绝加班的回复", false));
        assert!(classify_voice_command_intent("请起草一封项目延期说明邮件", false));
        assert!(classify_voice_command_intent("用 Rust 写一个二分查找", false));
        assert!(!classify_voice_command_intent("今天下午三点我们开产品评审会", false));
        assert!(!classify_voice_command_intent("你跟王总说一下帮我写进会议纪要", false));
        assert!(classify_voice_command_intent("把这段语气改委婉一点", true));
        assert!(classify_voice_command_intent("翻译成英文", true));
    }
}
