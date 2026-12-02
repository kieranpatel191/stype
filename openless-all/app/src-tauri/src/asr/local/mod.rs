//! 本地双档离线 ASR 引擎入口（macOS: SenseVoice-Small INT8 + Qwen3-ASR AcLLM；Windows: Foundry Local）。

pub mod acllm_context;
pub mod cache;
pub mod download;
pub mod foundry;
pub mod foundry_native;
pub mod foundry_provider;
pub mod foundry_runtime;
mod local_provider;
pub mod models;
pub mod test_run;

pub use cache::LocalAsrCache;
#[allow(unused_imports)]
pub use foundry_provider::FoundryLocalWhisperAsr;
#[allow(unused_imports)]
pub use foundry_runtime::FoundryLocalRuntime;

#[cfg(target_os = "macos")]
mod qwen_engine;
#[cfg(target_os = "macos")]
mod qwen_ffi;
#[cfg(target_os = "macos")]
pub mod sensevoice_engine;

#[cfg(target_os = "macos")]
pub use local_provider::{decode_pcm_with_loaded_engine, LocalQwenAsr, LocalUnifiedAsr};
#[cfg(target_os = "macos")]
pub use qwen_engine::QwenAsrEngine;
#[cfg(target_os = "macos")]
pub use sensevoice_engine::SenseVoiceEngine;

pub use download::{DownloadManager, Mirror};
pub use models::{ModelId, ModelStatus};

/// 本地离线 ASR 在 active_asr 字段里的统一标识（历史名称保留 `"local-qwen3"` 以 100% 兼容存量配置）。
pub const PROVIDER_ID: &str = "local-qwen3";

pub fn is_local_qwen3(id: &str) -> bool {
    id == PROVIDER_ID
}
