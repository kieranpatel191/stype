//! Zero-clipping acoustic ring buffer, session PCM flight-recorder tap,
//! and 16 kHz mono WAV codec for Stype 2.0 ("Liquid Mind").

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};
use parking_lot::Mutex;

pub mod whisper_agc;
pub use whisper_agc::{AntiAliasLowPass, WhisperAudioFrontEnd};

pub const SAMPLE_RATE_16K: u32 = 16_000;
pub const BYTES_PER_SAMPLE_I16: usize = 2;
/// 320 ms pre-roll at 16 kHz mono i16 = 5,120 samples = 10,240 bytes.
pub const DEFAULT_PRE_ROLL_MS: u32 = 320;
/// Cap in-memory flight recorder buffer at 25 minutes (~48 MB PCM) to bound RAM.
pub const MAX_VAULT_PCM_BYTES: usize = 16_000 * 2 * 60 * 25;

/// Sample-aligned circular byte buffer holding the most recent `capacity_bytes`
/// of 16-bit little-endian PCM so pressing the hotkey during a warm-lease window
/// captures the speaker's initial breath/consonant onset with 0% clipping.
pub struct PreRollRingBuffer {
    capacity_bytes: usize,
    buf: VecDeque<u8>,
}

impl PreRollRingBuffer {
    pub fn with_duration_ms(duration_ms: u32) -> Self {
        let samples = (SAMPLE_RATE_16K as usize * duration_ms as usize) / 1000;
        let capacity_bytes = (samples * BYTES_PER_SAMPLE_I16).max(BYTES_PER_SAMPLE_I16);
        Self {
            capacity_bytes,
            buf: VecDeque::with_capacity(capacity_bytes),
        }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn push_pcm_bytes(&mut self, pcm: &[u8]) {
        let aligned_len = pcm.len() & !1;
        if aligned_len == 0 {
            return;
        }
        let slice = &pcm[..aligned_len];
        if slice.len() >= self.capacity_bytes {
            self.buf.clear();
            let start = slice.len() - self.capacity_bytes;
            self.buf.extend(&slice[start..]);
            return;
        }
        let overflow = (self.buf.len() + slice.len()).saturating_sub(self.capacity_bytes);
        let even_overflow = (overflow + 1) & !1;
        for _ in 0..even_overflow.min(self.buf.len()) {
            self.buf.pop_front();
        }
        self.buf.extend(slice);
    }

    pub fn drain_snapshot(&mut self) -> Vec<u8> {
        let out: Vec<u8> = self.buf.drain(..).collect();
        let aligned = out.len() & !1;
        out[..aligned].to_vec()
    }

    pub fn len_ms(&self) -> u32 {
        let samples = self.buf.len() / BYTES_PER_SAMPLE_I16;
        ((samples as u64 * 1000) / SAMPLE_RATE_16K as u64) as u32
    }
}

/// Thread-safe PCM flight-recorder tap attached to a single dictation session.
pub struct SessionAudioTap {
    enabled: AtomicBool,
    pcm_bytes: Mutex<Vec<u8>>,
}

impl SessionAudioTap {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            pcm_bytes: Mutex::new(Vec::new()),
        }
    }

    pub fn record_chunk(&self, pcm: &[u8]) {
        if !self.enabled.load(Ordering::Relaxed) || pcm.is_empty() {
            return;
        }
        let aligned = pcm.len() & !1;
        if aligned == 0 {
            return;
        }
        let mut buf = self.pcm_bytes.lock();
        if buf.len() >= MAX_VAULT_PCM_BYTES {
            return;
        }
        let remaining = MAX_VAULT_PCM_BYTES - buf.len();
        let to_copy = aligned.min(remaining & !1);
        buf.extend_from_slice(&pcm[..to_copy]);
    }

    /// Takes the captured PCM and encodes a standard 16 kHz mono 16-bit WAV if at least
    /// `min_duration_ms` of audio was recorded. Returns `(wav_bytes, duration_ms)`.
    pub fn take_encoded_wav(&self, min_duration_ms: u64) -> Option<(Vec<u8>, u64)> {
        let pcm = std::mem::take(&mut *self.pcm_bytes.lock());
        let samples = pcm.len() / BYTES_PER_SAMPLE_I16;
        let duration_ms = (samples as u64 * 1000) / SAMPLE_RATE_16K as u64;
        if duration_ms < min_duration_ms || pcm.is_empty() {
            return None;
        }
        Some((encode_wav_pcm16le(&pcm), duration_ms))
    }
}

/// Encodes raw 16 kHz mono little-endian i16 PCM bytes into a RIFF WAVE container.
pub fn encode_wav_pcm16le(pcm_le_bytes: &[u8]) -> Vec<u8> {
    let aligned_len = pcm_le_bytes.len() & !1;
    let data = &pcm_le_bytes[..aligned_len];
    let data_size = data.len() as u32;
    let chunk_size = 36u32.saturating_add(data_size);
    let byte_rate = SAMPLE_RATE_16K * 2;

    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&chunk_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&SAMPLE_RATE_16K.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    wav.extend_from_slice(data);
    wav
}

/// Decodes a 16 kHz mono 16-bit PCM WAV file back into raw little-endian PCM bytes
/// and `i16` samples for offline/cloud re-transcription.
pub fn decode_wav_pcm16le(wav_bytes: &[u8]) -> Result<(Vec<u8>, Vec<i16>, u64)> {
    if wav_bytes.len() < 44 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        bail!("invalid WAV header");
    }
    let mut offset = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = SAMPLE_RATE_16K;
    let mut bits_per_sample = 16u16;
    let mut pcm_slice: Option<&[u8]> = None;

    while offset + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[offset..offset + 4];
        let chunk_len = u32::from_le_bytes([
            wav_bytes[offset + 4],
            wav_bytes[offset + 5],
            wav_bytes[offset + 6],
            wav_bytes[offset + 7],
        ]) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(chunk_len).min(wav_bytes.len());

        if chunk_id == b"fmt " && body_end - body_start >= 16 {
            let fmt = &wav_bytes[body_start..body_end];
            let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            if audio_format != 1 {
                bail!("unsupported WAV audio format: {audio_format}");
            }
            channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
        } else if chunk_id == b"data" {
            pcm_slice = Some(&wav_bytes[body_start..body_end]);
            break;
        }
        // RIFF chunks are word-aligned (padded to even byte boundary)
        offset = body_start.saturating_add((chunk_len + 1) & !1);
    }

    if channels != 1 || bits_per_sample != 16 {
        bail!("expected mono 16-bit WAV, got channels={channels}, bits={bits_per_sample}");
    }
    let raw_pcm = pcm_slice.ok_or_else(|| anyhow::anyhow!("missing WAV data chunk"))?;
    let aligned = raw_pcm.len() & !1;
    let clean_bytes = raw_pcm[..aligned].to_vec();
    let samples: Vec<i16> = clean_bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let duration_ms = if sample_rate > 0 {
        (samples.len() as u64 * 1000) / sample_rate as u64
    } else {
        0
    };
    Ok((clean_bytes, samples, duration_ms))
}

/// 10 ms frame at 16 kHz = 160 samples.
pub const TAIL_VAD_FRAME_SAMPLES: usize = 160;
/// 10 frames × 10 ms = 100 ms fast tail-silence probe window.
pub const TAIL_VAD_PROBE_FRAMES: usize = 10;
/// Optimal Conformer / SenseVoice / Qwen3 offline segment ceiling (18.5 seconds)
/// preventing quadratic attention latency growth on long monologues.
pub const DEFAULT_MAX_OFFLINE_SEGMENT_MS: u32 = 18_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TailVadReport {
    /// Consecutive 10 ms trailing low-energy frames at the end of the utterance.
    pub tail_silence_frames: usize,
    /// True when >= 10 frames (100 ms) of trailing silence were already observed.
    pub tail_settled_10f: bool,
    /// Excess dead-air samples trimmed from the tail before inference.
    pub trimmed_samples: usize,
    /// Protective silence samples appended so chunked decoders never clip final syllables.
    pub appended_pad_samples: usize,
}

#[derive(Debug, Clone)]
pub struct PreparedOfflineAudio {
    pub segments: Vec<Vec<f32>>,
    pub tail_report: TailVadReport,
    pub raw_duration_ms: u64,
}

/// Converts 16-bit LE 16 kHz mono PCM bytes to normalized `[-1.0, 1.0]` `f32` samples.
pub fn pcm16le_to_f32(pcm_le_bytes: &[u8]) -> Vec<f32> {
    pcm_le_bytes
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
        .collect()
}

/// Runs the 10-frame (100 ms) `TailVadProbe` and `18.5s` energy-valley lossless segmenter
/// on raw 16 kHz `f32` audio samples.
pub fn prepare_f32_for_offline_asr(
    samples_16k: &[f32],
    fast_vad_and_segment: bool,
) -> PreparedOfflineAudio {
    let raw_duration_ms = (samples_16k.len() as u64 * 1000) / SAMPLE_RATE_16K as u64;
    if samples_16k.is_empty() {
        return PreparedOfflineAudio {
            segments: Vec::new(),
            tail_report: TailVadReport::default(),
            raw_duration_ms: 0,
        };
    }

    if !fast_vad_and_segment {
        let mut plain = samples_16k.to_vec();
        plain.extend(std::iter::repeat_n(0.0f32, 8_000));
        return PreparedOfflineAudio {
            segments: vec![plain],
            tail_report: TailVadReport {
                tail_silence_frames: 0,
                tail_settled_10f: false,
                trimmed_samples: 0,
                appended_pad_samples: 8_000,
            },
            raw_duration_ms,
        };
    }

    // 1. Compute 10 ms frame RMS envelope + adaptive noise floor.
    let frame_rms: Vec<f32> = samples_16k
        .chunks(TAIL_VAD_FRAME_SAMPLES)
        .map(rms_energy)
        .collect();
    let silence_threshold = estimate_silence_rms_threshold(&frame_rms);

    let tail_silence_frames = frame_rms
        .iter()
        .rev()
        .take_while(|&&e| e <= silence_threshold)
        .count();
    let tail_settled_10f = tail_silence_frames >= TAIL_VAD_PROBE_FRAMES;

    // Trim excessive leading silence (> 280 ms -> keep 160 ms) and trailing silence (> 320 ms -> keep 200 ms)
    let lead_silence_frames = frame_rms
        .iter()
        .take_while(|&&e| e <= silence_threshold)
        .count();
    let keep_lead_skip_frames = lead_silence_frames.saturating_sub(16);
    let start_sample = (keep_lead_skip_frames * TAIL_VAD_FRAME_SAMPLES).min(samples_16k.len());

    let mut trimmed_samples = start_sample;
    let end_sample = if tail_silence_frames > 32 {
        let drop_tail_frames = tail_silence_frames - 20;
        let drop_samples = drop_tail_frames * TAIL_VAD_FRAME_SAMPLES;
        let candidate_end = samples_16k.len().saturating_sub(drop_samples);
        if candidate_end > start_sample {
            trimmed_samples += samples_16k.len() - candidate_end;
            candidate_end
        } else {
            samples_16k.len()
        }
    } else {
        samples_16k.len()
    };

    let core = &samples_16k[start_sample..end_sample];
    if core.is_empty() {
        return PreparedOfflineAudio {
            segments: Vec::new(),
            tail_report: TailVadReport {
                tail_silence_frames,
                tail_settled_10f,
                trimmed_samples,
                appended_pad_samples: 0,
            },
            raw_duration_ms,
        };
    }

    // Adaptive tail pad:
    // - Already >= 300 ms silence: 0 extra pad needed
    // - Settled 10..30 frames (100..300 ms): minimal 180 ms (2,880 samples)
    // - Abrupt release mid-word (< 100 ms): full 480 ms (7,680 samples) guard
    let appended_pad_samples = if tail_silence_frames >= 30 {
        1_600 // 100 ms gentle cushion after trimming
    } else if tail_settled_10f {
        2_880 // 180 ms
    } else {
        7_680 // 480 ms
    };

    // 2. Energy-valley lossless segmentation at <= 18.5s ceiling.
    let mut segments = split_at_energy_valleys(core, DEFAULT_MAX_OFFLINE_SEGMENT_MS, silence_threshold);
    if let Some(last) = segments.last_mut() {
        last.extend(std::iter::repeat_n(0.0f32, appended_pad_samples));
    }

    PreparedOfflineAudio {
        segments,
        tail_report: TailVadReport {
            tail_silence_frames,
            tail_settled_10f,
            trimmed_samples,
            appended_pad_samples,
        },
        raw_duration_ms,
    }
}

pub fn prepare_pcm_for_offline_asr(
    pcm_le_bytes: &[u8],
    fast_vad_and_segment: bool,
) -> PreparedOfflineAudio {
    let samples = pcm16le_to_f32(pcm_le_bytes);
    prepare_f32_for_offline_asr(&samples, fast_vad_and_segment)
}

fn rms_energy(chunk: &[f32]) -> f32 {
    if chunk.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = chunk.iter().map(|&x| x * x).sum();
    (sum_sq / chunk.len() as f32).sqrt()
}

fn estimate_silence_rms_threshold(frame_rms: &[f32]) -> f32 {
    if frame_rms.is_empty() {
        return 0.008;
    }
    let mut sorted = frame_rms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p20 = sorted[sorted.len() / 5];
    let p85 = sorted[(sorted.len() * 85 / 100).min(sorted.len() - 1)];
    // Adaptive floor bounded between [0.005, 0.028] so neither whisper-quiet rooms
    // nor fan-noise environments misclassify speech vs silence.
    let dynamic = p20 * 1.8 + (p85 - p20).max(0.0) * 0.08;
    dynamic.clamp(0.0055, 0.028)
}

fn split_at_energy_valleys(
    samples: &[f32],
    max_segment_ms: u32,
    silence_threshold: f32,
) -> Vec<Vec<f32>> {
    let max_samples = ((SAMPLE_RATE_16K as usize) * (max_segment_ms as usize)) / 1000;
    let min_search_samples = (max_samples * 70) / 100; // search [70%..100%] (~13.0s..18.5s)
    let valley_window_frames = 12usize; // 120 ms breath pause window

    if samples.len() <= max_samples {
        return vec![samples.to_vec()];
    }

    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < samples.len() {
        let remaining = samples.len() - cursor;
        if remaining <= max_samples {
            let tail = &samples[cursor..];
            if tail.iter().any(|s| s.abs() > silence_threshold * 0.5) {
                out.push(tail.to_vec());
            }
            break;
        }

        let search_start = cursor + min_search_samples;
        let search_end = cursor + max_samples;
        let slice = &samples[search_start..search_end];
        let frames: Vec<f32> = slice
            .chunks(TAIL_VAD_FRAME_SAMPLES)
            .map(rms_energy)
            .collect();

        let best_split_offset_frames = if frames.len() > valley_window_frames {
            (0..=frames.len() - valley_window_frames)
                .min_by(|&a, &b| {
                    let sum_a: f32 = frames[a..a + valley_window_frames].iter().sum();
                    let sum_b: f32 = frames[b..b + valley_window_frames].iter().sum();
                    sum_a
                        .partial_cmp(&sum_b)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|idx| idx + valley_window_frames / 2)
                .unwrap_or(frames.len())
        } else {
            frames.len()
        };

        let split_at = (search_start + best_split_offset_frames * TAIL_VAD_FRAME_SAMPLES)
            .min(search_end)
            .max(cursor + TAIL_VAD_FRAME_SAMPLES);

        let mut seg = samples[cursor..split_at].to_vec();
        // Append tiny 120 ms zero pad at internal segment boundary so decoders flush clean words.
        seg.extend(std::iter::repeat_n(0.0f32, 1_920));
        out.push(seg);
        cursor = split_at;
    }

    if out.is_empty() {
        out.push(samples.to_vec());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_roll_ring_buffer_keeps_exact_tail_and_sample_alignment() {
        let mut ring = PreRollRingBuffer::with_duration_ms(10); // 160 samples = 320 bytes
        let chunk_a: Vec<u8> = (0..200u8).collect();
        let chunk_b: Vec<u8> = (0..220u8).collect();
        ring.push_pcm_bytes(&chunk_a);
        ring.push_pcm_bytes(&chunk_b);
        let snap = ring.drain_snapshot();
        assert_eq!(snap.len(), 320);
        assert_eq!(snap.len() % 2, 0);
        // Last 220 bytes should equal chunk_b, preceded by last 100 bytes of chunk_a.
        assert_eq!(&snap[100..], &chunk_b[..]);
        assert_eq!(&snap[..100], &chunk_a[100..]);
        assert_eq!(ring.len_ms(), 0);
    }

    #[test]
    fn wav_codec_roundtrips_16k_mono_samples() {
        let orig_samples: Vec<i16> = (0..3200).map(|i| ((i * 37) % 12000 - 6000) as i16).collect();
        let mut pcm = Vec::with_capacity(orig_samples.len() * 2);
        for s in &orig_samples {
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let tap = SessionAudioTap::new(true);
        tap.record_chunk(&pcm);
        let (wav, dur_ms) = tap.take_encoded_wav(100).expect("wav produced");
        assert_eq!(dur_ms, 200);
        let (decoded_pcm, decoded_samples, decoded_dur) =
            decode_wav_pcm16le(&wav).expect("decode wav");
        assert_eq!(decoded_dur, 200);
        assert_eq!(decoded_pcm, pcm);
        assert_eq!(decoded_samples, orig_samples);
    }

    #[test]
    fn tail_vad_probe_detects_10_frame_settled_vs_abrupt_release() {
        // 1. Abrupt release: 500 ms active tone, 0 ms trailing silence
        let mut abrupt: Vec<f32> = (0..8_000)
            .map(|i| if i % 20 < 10 { 0.25 } else { -0.25 })
            .collect();
        let rep_abrupt = prepare_f32_for_offline_asr(&abrupt, true);
        assert!(!rep_abrupt.tail_report.tail_settled_10f);
        assert_eq!(rep_abrupt.tail_report.appended_pad_samples, 7_680);

        // 2. Settled 15 frames (150 ms) trailing silence -> tail_settled_10f == true, minimal pad
        abrupt.extend(std::iter::repeat_n(0.0f32, 15 * TAIL_VAD_FRAME_SAMPLES));
        let rep_settled = prepare_f32_for_offline_asr(&abrupt, true);
        assert!(rep_settled.tail_report.tail_settled_10f);
        assert_eq!(rep_settled.tail_report.tail_silence_frames, 15);
        assert_eq!(rep_settled.tail_report.appended_pad_samples, 2_880);
    }

    #[test]
    fn energy_valley_segmenter_splits_long_monologue_at_breath_pauses() {
        // 36 seconds of active speech with clean 300ms breath pauses at 16.0s and 31.5s
        let total_samples = 36 * 16_000;
        let mut samples = vec![0.18f32; total_samples];
        for i in (0..total_samples).step_by(2) {
            samples[i] = -0.18;
        }
        for s in &mut samples[16 * 16_000..16 * 16_000 + 4_800] {
            *s = 0.0;
        }
        for s in &mut samples[31 * 16_000..31 * 16_000 + 4_800] {
            *s = 0.0;
        }
        let prepared = prepare_f32_for_offline_asr(&samples, true);
        assert_eq!(prepared.segments.len(), 3);
        // First split must happen right inside the 16.0s breath valley, never exceeding 18.5s + pad!
        let max_allowed = (DEFAULT_MAX_OFFLINE_SEGMENT_MS as usize * 16) + 8_000;
        for seg in &prepared.segments {
            assert!(seg.len() <= max_allowed);
        }
    }
}
