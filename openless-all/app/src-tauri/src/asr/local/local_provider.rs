//! 本地双档离线语音识别会话适配器（支持录音期实时字幕流 + 双擎重评 + 100ms 尾静音快检 + 18.5s 无损切段）。

#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::Instant;

#[cfg(target_os = "macos")]
use anyhow::{Context, Result};
#[cfg(target_os = "macos")]
use parking_lot::Mutex;
#[cfg(target_os = "macos")]
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "macos")]
use super::{
    cache::LoadedLocalEngine, sensevoice_engine::join_segment_transcripts, ModelId,
    SenseVoiceEngine,
};
#[cfg(target_os = "macos")]
use crate::asr::RawTranscript;

#[cfg(target_os = "macos")]
pub type LocalQwenAsr = LocalUnifiedAsr;

#[cfg(target_os = "macos")]
pub struct LocalUnifiedAsr {
    model_id: ModelId,
    engine: LoadedLocalEngine,
    live_preview_engine: Option<Arc<SenseVoiceEngine>>,
    buffer: Arc<Mutex<Vec<u8>>>,
    app: AppHandle,
    prompt: Option<String>,
    force_language: Option<String>,
    fast_vad_segment: bool,
    partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
    session_started_at: Instant,
    first_partial_ms: Arc<AtomicU64>,
    preview_stopped: Arc<AtomicBool>,
}

#[cfg(target_os = "macos")]
impl LocalUnifiedAsr {
    #[allow(clippy::too_many_arguments)]
    pub fn new_unified(
        app: AppHandle,
        model_id: ModelId,
        engine: LoadedLocalEngine,
        live_preview_engine: Option<Arc<SenseVoiceEngine>>,
        prompt: Option<String>,
        force_language: Option<String>,
        fast_vad_segment: bool,
        partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Arc<Self> {
        let instance = Arc::new(Self {
            model_id,
            engine,
            live_preview_engine,
            buffer: Arc::new(Mutex::new(Vec::new())),
            app,
            prompt,
            force_language,
            fast_vad_segment,
            partial_callback,
            session_started_at: Instant::now(),
            first_partial_ms: Arc::new(AtomicU64::new(0)),
            preview_stopped: Arc::new(AtomicBool::new(false)),
        });
        instance.spawn_live_preview_loop_if_available();
        instance
    }

    fn spawn_live_preview_loop_if_available(self: &Arc<Self>) {
        let Some(preview_sv) = self.live_preview_engine.clone() else {
            return;
        };
        let Some(cb) = self.partial_callback.clone() else {
            return;
        };
        let buf_ref = Arc::clone(&self.buffer);
        let stopped = Arc::clone(&self.preview_stopped);
        let first_partial = Arc::clone(&self.first_partial_ms);
        let started_at = self.session_started_at;

        tauri::async_runtime::spawn(async move {
            let mut last_decoded_len = 0usize;
            // 最长取最近 12 秒滑窗做录音期实时字幕（12s * 16000 * 2 = 384,000 bytes），保证单次预览 < 80ms。
            const PREVIEW_WINDOW_BYTES: usize = 12 * 16_000 * 2;
            const MIN_NEW_BYTES_STEP: usize = 16_000 * 2 / 4; // >= 250ms 新音频才重算

            loop {
                tokio::time::sleep(std::time::Duration::from_millis(780)).await;
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let snapshot: Option<Vec<u8>> = {
                    let guard = buf_ref.lock();
                    let cur_len = guard.len() & !1;
                    if cur_len < 16_000 || cur_len.saturating_sub(last_decoded_len) < MIN_NEW_BYTES_STEP {
                        None
                    } else {
                        last_decoded_len = cur_len;
                        let start = cur_len.saturating_sub(PREVIEW_WINDOW_BYTES) & !1;
                        Some(guard[start..cur_len].to_vec())
                    }
                };

                let Some(window_bytes) = snapshot else {
                    continue;
                };
                if stopped.load(Ordering::SeqCst) {
                    break;
                }

                let sv = Arc::clone(&preview_sv);
                let res = tauri::async_runtime::spawn_blocking(move || {
                    let f32_samples = stype_audio::pcm16le_to_f32(&window_bytes);
                    sv.transcribe_samples(&f32_samples)
                })
                .await;

                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(Ok(text)) = res {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        let elapsed_ms = started_at.elapsed().as_millis() as u64;
                        let _ = first_partial.compare_exchange(
                            0,
                            elapsed_ms.max(1),
                            Ordering::SeqCst,
                            Ordering::SeqCst,
                        );
                        cb(trimmed.to_string());
                    }
                }
            }
        });
    }

    pub fn buffer_duration_ms(&self) -> u64 {
        (self.buffer.lock().len() as u64 / 2) * 1000 / 16_000
    }

    pub async fn transcribe(self: Arc<Self>) -> Result<RawTranscript> {
        self.preview_stopped.store(true, Ordering::SeqCst);
        let pcm_bytes = std::mem::take(&mut *self.buffer.lock());
        if pcm_bytes.is_empty() {
            return Ok(RawTranscript {
                text: String::new(),
                duration_ms: 0,
                asr_first_partial_ms: None,
            });
        }

        let first_partial_recorded = {
            let v = self.first_partial_ms.load(Ordering::SeqCst);
            if v > 0 { Some(v) } else { None }
        };

        let text = decode_pcm_with_loaded_engine(
            &self.app,
            self.model_id,
            self.engine.clone(),
            pcm_bytes.clone(),
            self.prompt.clone(),
            self.force_language.clone(),
            self.fast_vad_segment,
            self.partial_callback.clone(),
        )
        .await?;

        let duration_ms = (pcm_bytes.len() as u64 / 2) * 1000 / 16_000;
        Ok(RawTranscript {
            text,
            duration_ms,
            asr_first_partial_ms: first_partial_recorded,
        })
    }

    pub fn cancel(&self) {
        self.preview_stopped.store(true, Ordering::SeqCst);
        self.buffer.lock().clear();
    }
}

/// 供主听写结束与「云端波动自动离线兜底」复用的统一 PCM 解码入口。
#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
pub async fn decode_pcm_with_loaded_engine(
    app: &AppHandle,
    model_id: ModelId,
    engine: LoadedLocalEngine,
    pcm_bytes: Vec<u8>,
    prompt: Option<String>,
    force_language: Option<String>,
    fast_vad_segment: bool,
    partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> Result<String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let prepared = stype_audio::prepare_pcm_for_offline_asr(&pcm_bytes, fast_vad_segment);
        if prepared.segments.is_empty() {
            return Ok(String::new());
        }
        log::info!(
            "[local-asr] decoding model={} raw_ms={} segments={} tail_10f_settled={} pad_samples={}",
            model_id.as_str(),
            prepared.raw_duration_ms,
            prepared.segments.len(),
            prepared.tail_report.tail_settled_10f,
            prepared.tail_report.appended_pad_samples
        );

        match engine {
            LoadedLocalEngine::SenseVoice(sv) => sv.transcribe_segments(&prepared.segments),
            LoadedLocalEngine::Qwen3(qwen) => {
                let mut seg_texts = Vec::with_capacity(prepared.segments.len());
                let mut streamed_so_far = String::new();
                for seg in &prepared.segments {
                    let piece_text = qwen.transcribe_stream_with_options(
                        seg,
                        prompt.as_deref(),
                        force_language.as_deref(),
                        |piece: &str| {
                            let _ = app_clone.emit("local-asr-token", piece.to_string());
                            if let Some(cb) = partial_callback.as_ref() {
                                streamed_so_far.push_str(piece);
                                let trimmed = streamed_so_far.trim();
                                if !trimmed.is_empty() {
                                    cb(trimmed.to_string());
                                }
                            }
                        },
                    )?;
                    let clean = piece_text.trim();
                    if !clean.is_empty() {
                        seg_texts.push(clean.to_string());
                    }
                }
                Ok(join_segment_transcripts(&seg_texts))
            }
        }
    })
    .await
    .context("local ASR spawn_blocking join 失败")?
}

#[cfg(target_os = "macos")]
impl crate::recorder::AudioConsumer for LocalUnifiedAsr {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        self.buffer.lock().extend_from_slice(pcm);
    }
}

#[cfg(target_os = "macos")]
impl crate::asr::AudioConsumer for LocalUnifiedAsr {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        self.buffer.lock().extend_from_slice(pcm);
    }
}
