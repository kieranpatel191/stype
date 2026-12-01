//! Pure bounded-context domain contracts for Stype 2.0 ("Liquid Mind").
//!
//! Zero OS/Tauri/IO dependencies so every micro-crate and headless test suite
//! compiles in sub-second time across macOS, Windows, and Linux.

pub mod air_gap;
pub mod inline_command;
pub mod trace;
pub mod truth_lock;

pub use air_gap::*;
pub use inline_command::*;
pub use trace::*;
pub use truth_lock::*;
