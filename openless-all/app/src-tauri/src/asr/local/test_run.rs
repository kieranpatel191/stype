//! 本地离线模型一键「加载 + 延迟与精度实测」（兼容 SenseVoice-Small INT8 与 Qwen3-ASR 全系列）。

#[cfg(target_os = "macos")]
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;

use super::models::{model_dir, ModelId};

/// 内嵌英文标准测试音频 `vendor/qwen-asr/samples/test_speech.wav`
#[cfg(target_os = "macos")]
const TEST_WAV: &[u8] = include_bytes!("../../../vendor/qwen-asr/samples/test_speech.wav");

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    pub backend: String,
    pub model_id: String,
    pub expected_text: String,
    pub transcribed_text: String,
    pub audio_ms: u64,
    pub load_ms: u64,
    pub transcribe_ms: u64,
}

#[cfg(target_os = "macos")]
pub async fn run_test(model_id: ModelId) -> Result<TestResult> {
    let dir = model_dir(model_id)?;
    if !dir.exists() {
        anyhow::bail!("模型目录不存在：{}（请先下载）", dir.display());
    }

    let samples = decode_wav_16k_mono(TEST_WAV)?;
    let audio_ms = (samples.len() as u64) * 1000 / 16_000;

    let load_start = Instant::now();
    let dir_for_blocking = dir.clone();

    if model_id.is_sensevoice() {
        let engine = tauri::async_runtime::spawn_blocking(move || {
            super::SenseVoiceEngine::load(&dir_for_blocking, Some("auto"))
        })
        .await
        .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;
        let load_ms = load_start.elapsed().as_millis() as u64;

        let trans_start = Instant::now();
        let text = tauri::async_runtime::spawn_blocking(move || {
            let prepared = stype_audio::prepare_f32_for_offline_asr(&samples, true);
            engine.transcribe_segments(&prepared.segments)
        })
        .await
        .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;
        let transcribe_ms = trans_start.elapsed().as_millis() as u64;

        return Ok(TestResult {
            backend: "sherpa-onnx INT8 (ARM NEON + ITN + 100ms TailVAD)".into(),
            model_id: model_id.as_str().into(),
            expected_text: "Hello. This is a test of the Voxtrail speech-to-text system.".into(),
            transcribed_text: text,
            audio_ms,
            load_ms,
            transcribe_ms,
        });
    }

    let engine = tauri::async_runtime::spawn_blocking(move || super::QwenAsrEngine::load(&dir_for_blocking))
        .await
        .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;
    let load_ms = load_start.elapsed().as_millis() as u64;

    let trans_start = Instant::now();
    let text = tauri::async_runtime::spawn_blocking(move || {
        let prepared = stype_audio::prepare_f32_for_offline_asr(&samples, true);
        let mut pieces = Vec::new();
        for seg in &prepared.segments {
            let part = engine.transcribe_audio(seg)?;
            if !part.trim().is_empty() {
                pieces.push(part.trim().to_string());
            }
        }
        anyhow::Ok(super::sensevoice_engine::join_segment_transcripts(&pieces))
    })
    .await
    .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;
    let transcribe_ms = trans_start.elapsed().as_millis() as u64;

    Ok(TestResult {
        backend: "Apple Accelerate (AMX/NEON · AcLLM Context Engine)".into(),
        model_id: model_id.as_str().into(),
        expected_text: "Hello. This is a test of the Voxtrail speech-to-text system.".into(),
        transcribed_text: text,
        audio_ms,
        load_ms,
        transcribe_ms,
    })
}

#[cfg(not(target_os = "macos"))]
pub async fn run_test(_model_id: ModelId) -> Result<TestResult> {
    anyhow::bail!("本地双档 ASR 引擎当前在 macOS 原生启用；Windows 端请使用上方 Foundry Local")
}

fn decode_wav_16k_mono(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        anyhow::bail!("不是有效的 RIFF/WAVE 文件");
    }

    let mut cursor = 12usize;
    let mut sample_rate: u32 = 0;
    let mut channels: u16 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_offset: usize = 0;
    let mut data_size: usize = 0;

    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
        let body_start = cursor + 8;

        match id {
            b"fmt " => {
                if body_start + 16 > bytes.len() {
                    anyhow::bail!("fmt chunk 越界");
                }
                let format =
                    u16::from_le_bytes(bytes[body_start..body_start + 2].try_into().unwrap());
                if format != 1 {
                    anyhow::bail!("只支持 PCM（format=1），当前 format={format}");
                }
                channels =
                    u16::from_le_bytes(bytes[body_start + 2..body_start + 4].try_into().unwrap());
                sample_rate =
                    u32::from_le_bytes(bytes[body_start + 4..body_start + 8].try_into().unwrap());
                bits_per_sample =
                    u16::from_le_bytes(bytes[body_start + 14..body_start + 16].try_into().unwrap());
            }
            b"data" => {
                data_offset = body_start;
                data_size = size;
                break;
            }
            _ => {}
        }
        let advance = size + (size & 1);
        cursor = body_start + advance;
    }

    if data_offset == 0 || data_size == 0 {
        anyhow::bail!("未找到 data chunk");
    }
    if sample_rate != 16_000 || channels != 1 || bits_per_sample != 16 {
        anyhow::bail!(
            "测试 WAV 必须是 16kHz mono 16-bit；实际 {sample_rate}Hz / {channels}ch / {bits_per_sample}bit"
        );
    }

    let data_end = (data_offset + data_size).min(bytes.len());
    let samples_i16 = &bytes[data_offset..data_end];
    let samples: Vec<f32> = samples_i16
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
        .collect();
    Ok(samples)
}
