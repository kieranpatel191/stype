use serde::{Deserialize, Serialize};

use crate::truth_lock::TruthLockSummaryStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DictationTrackMode {
    /// `🎙️` Express track: cleans, structures, or translates the user's speech without answering questions.
    #[default]
    Express,
    /// `✦` Command track: treats voice as an instruction (selection rewrite, grounded generation, or Q&A).
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PipelineStageKind {
    CaptureAndAirGap,
    AudioAndVault,
    SpokenMetaCommand,
    PhoneticAndWorkspaceLexicon,
    DualTrackTransform,
    SemanticTruthLock,
    TargetInsertion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageOutcomeStatus {
    Applied,
    Bypassed,
    Fallback,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStageSpan {
    pub stage: PipelineStageKind,
    pub status: StageOutcomeStatus,
    #[serde(default)]
    pub duration_ms: u64,
    pub summary: String,
    #[serde(default)]
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionTraceDag {
    pub session_id: String,
    #[serde(default)]
    pub track_mode: DictationTrackMode,
    #[serde(default)]
    pub warm_stream_hit: bool,
    #[serde(default)]
    pub pre_roll_ms: u32,
    #[serde(default)]
    pub audio_archived: bool,
    #[serde(default)]
    pub air_gap_enforced: bool,
    #[serde(default)]
    pub air_gap_matched_app: Option<String>,
    #[serde(default)]
    pub meta_commands_applied: Vec<String>,
    #[serde(default)]
    pub lexicon_hits: Vec<String>,
    #[serde(default)]
    pub workspace_symbols_injected: usize,
    #[serde(default)]
    pub scene_match_reason: Option<String>,
    #[serde(default)]
    pub skill_badge: Option<String>,
    #[serde(default)]
    pub truth_lock_status: TruthLockSummaryStatus,
    #[serde(default)]
    pub stages: Vec<PipelineStageSpan>,
}
