//! Isolated Hands-Free Voice Reply Channel for `Stype Voice MCP` (`stype_voice_ask_developer`).
//!
//! Fixes two critical flaws of naive `--toggle-dictation` reuse:
//! 1. **Zero Cursor / Clipboard Pollution**: Never invokes `TextInserter` or touches target-app
//!    focus — spoken architectural answers go exclusively back to the calling AI coding agent.
//! 2. **100% Hands-Free Auto-Endpointing VAD**: Detects speech onset and automatically finishes
//!    capture after `1.15s` of natural trailing silence (while still allowing manual `✓` / `×`
//!    clicks on the floating capsule).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::json;

use crate::coordinator::{emit_capsule, schedule_capsule_idle, Coordinator};
use crate::coordinator_state::SessionPhase;
use crate::recorder::{AudioConsumer, Recorder};
use crate::types::CapsuleState;

const SPEECH_ONSET_RMS: f32 = 0.018;
const SILENCE_FLOOR_RMS: f32 = 0.013;
const TRAILING_SILENCE_STOP_MS: u64 = 1_150;
const MIN_SPEECH_DURATION_MS: u64 = 320;

struct MemoryPcmCollector {
    pcm: Mutex<Vec<u8>>,
}

impl MemoryPcmCollector {
    fn new() -> Self {
        Self {
            pcm: Mutex::new(Vec::with_capacity(16_000 * 2 * 8)),
        }
    }

    fn take_bytes(&self) -> Vec<u8> {
        std::mem::take(&mut *self.pcm.lock())
    }
}

impl AudioConsumer for MemoryPcmCollector {
    fn consume_pcm_chunk(&self, pcm_s16le_16k_mono: &[u8]) {
        self.pcm.lock().extend_from_slice(pcm_s16le_16k_mono);
    }
}

#[derive(Default)]
pub(crate) struct McpVoiceCaptureControl {
    pub active: AtomicBool,
    pub finish_requested: AtomicBool,
    pub cancel_requested: AtomicBool,
}

fn validate_mcp_reply_output_path(candidate: &Path) -> Result<PathBuf, String> {
    let allowed_dir = crate::persistence::data_dir()
        .map_err(|e| e.to_string())?
        .join("mcp-replies");
    fs::create_dir_all(&allowed_dir).map_err(|e| format!("创建 mcp-replies 目录失败: {e}"))?;
    let canon_dir = allowed_dir
        .canonicalize()
        .unwrap_or_else(|_| allowed_dir.clone());
    let file_name = candidate
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| n.starts_with("reply-") && n.ends_with(".json") && !n.contains(".."))
        .ok_or_else(|| "非法的 MCP 语音回传文件名".to_string())?;
    Ok(canon_dir.join(file_name))
}

fn write_atomic_json(target: &Path, body: &serde_json::Value) {
    let tmp = target.with_extension("json.tmp");
    if let Ok(bytes) = serde_json::to_vec_pretty(body) {
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(&tmp, target);
        }
    }
}

impl Coordinator {
    pub fn try_intercept_capsule_for_mcp_voice(&self, confirm: bool) -> bool {
        if !self.inner.mcp_voice.active.load(Ordering::SeqCst) {
            return false;
        }
        if confirm {
            self.inner
                .mcp_voice
                .finish_requested
                .store(true, Ordering::SeqCst);
        } else {
            self.inner
                .mcp_voice
                .cancel_requested
                .store(true, Ordering::SeqCst);
        }
        true
    }

    pub async fn run_mcp_voice_reply_capture(&self, raw_output_path: String, timeout_secs: u32) {
        let Ok(safe_path) = validate_mcp_reply_output_path(Path::new(&raw_output_path)) else {
            log::warn!("[mcp-voice] rejected unsafe reply path: {raw_output_path}");
            return;
        };

        if self.inner.state.lock().phase != SessionPhase::Idle
            || self
                .inner
                .mcp_voice
                .active
                .swap(true, Ordering::SeqCst)
        {
            write_atomic_json(
                &safe_path,
                &json!({
                    "answered": false,
                    "timedOut": false,
                    "busy": true,
                    "reply": serde_json::Value::Null,
                }),
            );
            return;
        }

        self.inner
            .mcp_voice
            .finish_requested
            .store(false, Ordering::SeqCst);
        self.inner
            .mcp_voice
            .cancel_requested
            .store(false, Ordering::SeqCst);

        let collector = Arc::new(MemoryPcmCollector::new());
        let speech_started = Arc::new(AtomicBool::new(false));
        let onset_streak = Arc::new(AtomicU64::new(0));
        let speech_started_ms = Arc::new(AtomicU64::new(0));
        let last_voice_ms = Arc::new(AtomicU64::new(0));
        let capture_origin = Instant::now();

        let inner_for_lvl = Arc::clone(&self.inner);
        let speech_started_cb = Arc::clone(&speech_started);
        let onset_streak_cb = Arc::clone(&onset_streak);
        let speech_started_ms_cb = Arc::clone(&speech_started_ms);
        let last_voice_ms_cb = Arc::clone(&last_voice_ms);

        let level_cb: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |lvl: f32| {
            let now_ms = capture_origin.elapsed().as_millis() as u64;
            if lvl >= SPEECH_ONSET_RMS {
                let streak = onset_streak_cb.fetch_add(1, Ordering::Relaxed) + 1;
                if streak >= 2 && !speech_started_cb.swap(true, Ordering::SeqCst) {
                    speech_started_ms_cb.store(now_ms, Ordering::SeqCst);
                }
                last_voice_ms_cb.store(now_ms, Ordering::SeqCst);
            } else if lvl >= SILENCE_FLOOR_RMS && speech_started_cb.load(Ordering::Relaxed) {
                last_voice_ms_cb.store(now_ms, Ordering::SeqCst);
            } else {
                onset_streak_cb.store(0, Ordering::Relaxed);
            }

            let hint = if speech_started_cb.load(Ordering::Relaxed) {
                "🤖 正在聆听回答 · 停顿 1 秒自动回传"
            } else {
                "🤖 Agent 请示 · 直接开口回答（不触碰光标）"
            };
            emit_capsule(
                &inner_for_lvl,
                CapsuleState::Recording,
                lvl,
                now_ms,
                Some(hint.to_string()),
                None,
            );
        });

        let mic_name = super::resources::selected_microphone_device_name(&self.inner);
        let consumer: Arc<dyn AudioConsumer> = Arc::clone(&collector) as Arc<dyn AudioConsumer>;
        let (recorder, _startup_rx) = match Recorder::start(mic_name, consumer, level_cb) {
            Ok(pair) => pair,
            Err(err) => {
                log::error!("[mcp-voice] failed to open microphone: {err}");
                self.inner.mcp_voice.active.store(false, Ordering::SeqCst);
                write_atomic_json(
                    &safe_path,
                    &json!({
                        "answered": false,
                        "timedOut": false,
                        "error": err.to_string(),
                        "reply": serde_json::Value::Null,
                    }),
                );
                return;
            }
        };

        emit_capsule(
            &self.inner,
            CapsuleState::Recording,
            0.04,
            0,
            Some("🤖 Agent 请示 · 直接开口回答（不触碰光标）".to_string()),
            None,
        );

        let max_wait = Duration::from_secs(timeout_secs.clamp(4, 60) as u64);
        let mut cancelled = false;
        loop {
            tokio::time::sleep(Duration::from_millis(80)).await;
            if self.inner.mcp_voice.cancel_requested.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            if self.inner.mcp_voice.finish_requested.load(Ordering::SeqCst) {
                break;
            }
            let now_ms = capture_origin.elapsed().as_millis() as u64;
            if speech_started.load(Ordering::SeqCst) {
                let onset_ms = speech_started_ms.load(Ordering::SeqCst);
                let last_ms = last_voice_ms.load(Ordering::SeqCst);
                if now_ms.saturating_sub(onset_ms) >= MIN_SPEECH_DURATION_MS
                    && now_ms.saturating_sub(last_ms) >= TRAILING_SILENCE_STOP_MS
                {
                    break;
                }
            }
            if capture_origin.elapsed() >= max_wait {
                break;
            }
        }

        recorder.stop();
        self.inner.mcp_voice.active.store(false, Ordering::SeqCst);

        if cancelled || !speech_started.load(Ordering::SeqCst) {
            emit_capsule(
                &self.inner,
                if cancelled {
                    CapsuleState::Cancelled
                } else {
                    CapsuleState::Idle
                },
                0.0,
                0,
                None,
                None,
            );
            if cancelled {
                schedule_capsule_idle(&self.inner, 800);
            }
            write_atomic_json(
                &safe_path,
                &json!({
                    "answered": false,
                    "timedOut": !cancelled,
                    "cancelled": cancelled,
                    "reply": serde_json::Value::Null,
                }),
            );
            return;
        }

        let pcm_bytes = collector.take_bytes();
        let duration_ms = (pcm_bytes.len() as u64 / 32).max(1);
        emit_capsule(
            &self.inner,
            CapsuleState::Transcribing,
            0.0,
            duration_ms,
            Some("🤖 正在识别并回传给 Agent…".to_string()),
            None,
        );

        let raw_res =
            match super::dictation::retranscribe_pcm_bytes(&self.inner, &pcm_bytes).await {
                Ok(r) => r,
                Err(_) => {
                    match super::dictation::retranscribe_pcm_bytes_prefer_offline(
                        &self.inner,
                        &pcm_bytes,
                    )
                    .await
                    {
                        Ok(r) => r,
                        Err(err) => {
                            emit_capsule(
                                &self.inner,
                                CapsuleState::Error,
                                0.0,
                                duration_ms,
                                Some(format!("语音识别失败: {err}")),
                                None,
                            );
                            schedule_capsule_idle(&self.inner, 1500);
                            write_atomic_json(
                                &safe_path,
                                &json!({
                                    "answered": false,
                                    "timedOut": false,
                                    "error": err,
                                    "reply": serde_json::Value::Null,
                                }),
                            );
                            return;
                        }
                    }
                }
            };

        let raw_trimmed = raw_res.text.trim().to_string();
        if raw_trimmed.is_empty() {
            emit_capsule(&self.inner, CapsuleState::Idle, 0.0, 0, None, None);
            write_atomic_json(
                &safe_path,
                &json!({
                    "answered": false,
                    "timedOut": true,
                    "reply": serde_json::Value::Null,
                }),
            );
            return;
        }

        let prefs = self.inner.prefs.get();
        let vocab_entries = self.inner.vocab.list().unwrap_or_default();
        let (after_vocab, _) = super::dictation::apply_personal_term_corrections_to_text(
            &raw_trimmed,
            &vocab_entries,
            None,
            None,
        );
        let mut canonical: Vec<String> = vocab_entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| e.phrase.clone())
            .collect();
        if prefs.workspace_symbol_radar_enabled {
            let inspection = self.inspect_workspace_symbol_radar();
            canonical.extend(inspection.symbols);
        }
        let (final_reply, _) = if prefs.phonetic_lexicon_enabled {
            stype_lexicon::apply_phonetic_lexicon_pass_with_fuzzy(
                &after_vocab,
                &canonical,
                prefs.phonetic_fuzzy_enabled,
            )
        } else {
            (after_vocab, Vec::new())
        };

        write_atomic_json(
            &safe_path,
            &json!({
                "answered": true,
                "timedOut": false,
                "reply": final_reply,
                "rawTranscript": raw_trimmed,
                "durationMs": duration_ms,
            }),
        );

        let chars = final_reply.chars().count() as u32;
        emit_capsule(
            &self.inner,
            CapsuleState::Done,
            0.0,
            duration_ms,
            Some("🤖 已语音回复 Agent（未改动光标）".to_string()),
            Some(chars),
        );
        schedule_capsule_idle(&self.inner, 1400);
    }
}
