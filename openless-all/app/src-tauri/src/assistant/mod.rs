//! 语音助手后端地基：会话、记忆、skill、工具和 OpenAI-compatible tool calling harness。
//!
//! Phase 1 只提供 Rust 后端能力；窗口、语音热键和前端入口留到后续阶段。

pub mod engine;
pub mod memory;
pub mod skills;
pub mod store;
pub mod tools;

pub use tools::AssistantRuntime;
