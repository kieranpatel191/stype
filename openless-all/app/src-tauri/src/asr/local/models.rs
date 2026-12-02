//! 本地离线 ASR 模型注册表（双引擎三档矩阵：SenseVoice-Small INT8 极速通用版 + Qwen3-ASR 专业上下文版）。
//!
//! 真实文件清单与尺寸通过 `download.rs` 实时从 HuggingFace / hf-mirror tree API 拉取；
//! `approx_bytes` 仅作离线/未联网状态下的 UI 预估兜底。

use std::path::PathBuf;

use anyhow::Result;
use serde::Serialize;

use crate::persistence;

/// 下载完成后落在模型目录里的哨兵文件名；存在 = 完整、可加载。
pub(super) const READY_SENTINEL: &str = ".openless-asr-ready";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelId {
    /// 通用极速版（~226 MB，sherpa-onnx INT8，中/英/粤/日/韩 5 语种 + 标点 + ITN，RTF ~0.02）
    SenseVoiceSmall,
    /// 专业上下文版（~1.2 GB，Apple Accelerate AMX/NEON，支持 AcLLM 光标前文与热词注入）
    Small06b,
    /// 旗舰精校版（~3.4 GB，16GB+ 内存推荐，复杂长句最高精度）
    Large17b,
}

impl ModelId {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelId::SenseVoiceSmall => "sensevoice-small-int8",
            ModelId::Small06b => "qwen3-asr-0.6b",
            ModelId::Large17b => "qwen3-asr-1.7b",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim() {
            "sensevoice-small-int8" | "sensevoice-small" => Some(ModelId::SenseVoiceSmall),
            "qwen3-asr-0.6b" => Some(ModelId::Small06b),
            "qwen3-asr-1.7b" => Some(ModelId::Large17b),
            _ => None,
        }
    }

    pub fn all() -> &'static [ModelId] {
        &[ModelId::SenseVoiceSmall, ModelId::Small06b, ModelId::Large17b]
    }

    /// HuggingFace repo id（用于拼 API + 下载 URL）。
    pub fn hf_repo(self) -> &'static str {
        match self {
            ModelId::SenseVoiceSmall => {
                "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17"
            }
            ModelId::Small06b => "Qwen/Qwen3-ASR-0.6B",
            ModelId::Large17b => "Qwen/Qwen3-ASR-1.7B",
        }
    }

    pub fn is_sensevoice(self) -> bool {
        matches!(self, ModelId::SenseVoiceSmall)
    }

    pub fn is_qwen(self) -> bool {
        matches!(self, ModelId::Small06b | ModelId::Large17b)
    }

    pub fn tier(self) -> &'static str {
        match self {
            ModelId::SenseVoiceSmall => "general-fast",
            ModelId::Small06b => "pro-context",
            ModelId::Large17b => "flagship-pro",
        }
    }

    pub fn engine_family(self) -> &'static str {
        match self {
            ModelId::SenseVoiceSmall => "sherpa-sensevoice-int8",
            ModelId::Small06b | ModelId::Large17b => "qwen3-acllm",
        }
    }

    pub fn recommended_ram_gb(self) -> u32 {
        match self {
            ModelId::SenseVoiceSmall => 4,
            ModelId::Small06b => 8,
            ModelId::Large17b => 16,
        }
    }

    pub fn approx_bytes(self) -> u64 {
        match self {
            ModelId::SenseVoiceSmall => 239_549_735,
            ModelId::Small06b => 1_220_000_000,
            ModelId::Large17b => 3_450_000_000,
        }
    }
}

/// 模型在本地的根目录（可能不存在）。
pub fn model_dir(id: ModelId) -> Result<PathBuf> {
    Ok(persistence::local_models_root()?.join(id.as_str()))
}

/// 完整且可加载？= 哨兵存在。
pub fn is_downloaded(id: ModelId) -> bool {
    let dir = match model_dir(id) {
        Ok(d) => d,
        Err(_) => return false,
    };
    dir.join(READY_SENTINEL).exists()
}

/// 解析一个当前本机实际已下载可用的离线模型：优先尊重 `preferred`，若未下载则按
/// `SenseVoiceSmall -> Small06b -> Large17b` 自动回退。
pub fn resolve_ready_model(preferred: &str) -> Option<ModelId> {
    if let Some(id) = ModelId::from_str(preferred) {
        if is_downloaded(id) {
            return Some(id);
        }
    }
    ModelId::all().iter().copied().find(|&id| is_downloaded(id))
}

/// 是否同时具备 SenseVoice 极速模型与任一 Qwen3 专业上下文模型（满足双擎流式重评条件）。
pub fn is_two_pass_synergy_ready() -> bool {
    is_downloaded(ModelId::SenseVoiceSmall)
        && (is_downloaded(ModelId::Small06b) || is_downloaded(ModelId::Large17b))
}

/// 已落盘的字节数（walk_dir 求和）。下载中也能显示真实进度。
pub fn downloaded_bytes(id: ModelId) -> u64 {
    let dir = match model_dir(id) {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let mut total: u64 = 0;
    walk_files(&dir, &mut |size| total += size);
    total
}

fn walk_files<F: FnMut(u64)>(dir: &std::path::Path, on_size: &mut F) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if name == READY_SENTINEL || name.ends_with(".partial.idx") {
            continue;
        }
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => walk_files(&path, on_size),
            Ok(ft) if ft.is_file() => {
                if name.ends_with(".partial") {
                    on_size(super::download::partial_actual_size(&path));
                } else if let Ok(meta) = entry.metadata() {
                    on_size(meta.len());
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub id: String,
    pub hf_repo: String,
    pub downloaded_bytes: u64,
    pub is_downloaded: bool,
    pub tier: String,
    pub engine_family: String,
    pub recommended_ram_gb: u32,
    pub approx_bytes: u64,
    pub supports_itn: bool,
    pub supports_context_prompt: bool,
    pub supports_live_preview: bool,
}

pub fn list_status() -> Vec<ModelStatus> {
    ModelId::all()
        .iter()
        .map(|&id| ModelStatus {
            id: id.as_str().to_string(),
            hf_repo: id.hf_repo().to_string(),
            downloaded_bytes: downloaded_bytes(id),
            is_downloaded: is_downloaded(id),
            tier: id.tier().to_string(),
            engine_family: id.engine_family().to_string(),
            recommended_ram_gb: id.recommended_ram_gb(),
            approx_bytes: id.approx_bytes(),
            supports_itn: true,
            supports_context_prompt: id.is_qwen(),
            supports_live_preview: id.is_sensevoice(),
        })
        .collect()
}

/// 删除本地模型目录（用户在 UI 主动删）。
pub fn delete_model(id: ModelId) -> Result<()> {
    let dir = model_dir(id)?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}
