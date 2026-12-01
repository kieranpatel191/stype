//! Zero-clipping acoustic ring buffer, session PCM flight-recorder tap,
//! and 16 kHz mono WAV codec for Stype 2.0 ("Liquid Mind").

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};
use parking_lot::Mutex;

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
}
