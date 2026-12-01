use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InlineCommandKind {
    CharClarification,
    CaseTransform,
    TrailingTranslate,
    TrailingFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedInlineCommand {
    pub kind: InlineCommandKind,
    pub spoken_phrase: String,
    pub replacement_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TrailingActionDirective {
    #[default]
    None,
    Translate {
        target_language: String,
    },
    FormatStructure {
        style_hint: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InlineCommandParseResult {
    pub cleaned_transcript: String,
    #[serde(default)]
    pub applied_commands: Vec<AppliedInlineCommand>,
    #[serde(default)]
    pub trailing_directive: TrailingActionDirective,
}
