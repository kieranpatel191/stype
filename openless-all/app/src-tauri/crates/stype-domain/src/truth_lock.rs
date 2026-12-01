use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TruthAnchorKind {
    Numeric,
    Negation,
    LockedTerm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TruthAnchor {
    pub kind: TruthAnchorKind,
    pub raw_token: String,
    pub normalized_value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffOp {
    Equal,
    Delete,
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSegment {
    pub op: DiffOp,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TruthLockSummaryStatus {
    #[default]
    Skipped,
    Verified,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TruthLockAuditResult {
    #[serde(default)]
    pub status: TruthLockSummaryStatus,
    #[serde(default)]
    pub locked_anchors: Vec<TruthAnchor>,
    #[serde(default)]
    pub missing_numbers: Vec<String>,
    #[serde(default)]
    pub missing_locked_terms: Vec<String>,
    #[serde(default)]
    pub negation_dropped: bool,
    #[serde(default)]
    pub diff_segments: Vec<DiffSegment>,
}
