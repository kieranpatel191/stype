//! SenseVoice-Small INT8 本地极速语音识别引擎（基于已静态链接的 `sherpa-onnx 1.13`）。
//!
//! 架构定位（对标并超越端侧通用版离线引擎）：
//! - **包体轻量**：INT8 量化整包仅 ~226 MB（`model.int8.onnx` + `tokens.txt`），不到传统端侧模型的 1/2；
//! - **原生多语种 + 标点 + ITN**：单次前向解码同时输出中/英/粤/日/韩文本、自然标点与阿拉伯数字规范化（`use_itn: true`）；
//! - **毫秒级首字与双擎协同**：RTF ~0.02（10 秒语音 ~150ms 解完），既可作为默认主力离线引擎，
//!   也可在专业模式下充当录音期间的实时流式字幕引擎（Two-Pass Live Preview）。

use std::path::Path;

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};

pub struct SenseVoiceEngine {
    recognizer: Mutex<OfflineRecognizer>,
}

impl SenseVoiceEngine {
    pub fn load(model_dir: &Path, language_hint: Option<&str>) -> Result<Self> {
        let int8_path = model_dir.join("model.int8.onnx");
        let fp32_path = model_dir.join("model.onnx");
        let model_path = if int8_path.exists() {
            int8_path
        } else if fp32_path.exists() {
            fp32_path
        } else {
            bail!(
                "SenseVoice 模型权重不存在（期望 model.int8.onnx）：{}",
                model_dir.display()
            );
        };

        let tokens_path = model_dir.join("tokens.txt");
        if !tokens_path.exists() {
            bail!(
                "SenseVoice 词表不存在（期望 tokens.txt）：{}",
                tokens_path.display()
            );
        }

        let model_str = model_path
            .to_str()
            .with_context(|| format!("模型路径非 UTF-8: {}", model_path.display()))?
            .to_string();
        let tokens_str = tokens_path
            .to_str()
            .with_context(|| format!("tokens 路径非 UTF-8: {}", tokens_path.display()))?
            .to_string();

        let lang = normalize_sensevoice_language(language_hint);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get() as i32)
            .unwrap_or(4)
            .clamp(2, 4);

        let mut config = OfflineRecognizerConfig::default();
        config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
            model: Some(model_str),
            language: Some(lang),
            use_itn: true,
        };
        config.model_config.tokens = Some(tokens_str);
        config.model_config.num_threads = threads;
        config.model_config.provider = Some("cpu".to_string());
        config.model_config.debug = false;

        let recognizer = OfflineRecognizer::create(&config)
            .ok_or_else(|| anyhow::anyhow!("sherpa-onnx 创建 SenseVoice 识别器失败: {}", model_dir.display()))?;

        Ok(Self {
            recognizer: Mutex::new(recognizer),
        })
    }

    pub fn transcribe_samples(&self, samples_16k: &[f32]) -> Result<String> {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }
        let guard = self.recognizer.lock();
        let stream = guard.create_stream();
        stream.accept_waveform(16_000, samples_16k);
        guard.decode(&stream);
        let raw = stream
            .get_result()
            .map(|r| r.text)
            .unwrap_or_default();
        Ok(strip_sensevoice_control_tags(&raw))
    }

    pub fn transcribe_segments(&self, segments: &[Vec<f32>]) -> Result<String> {
        if segments.is_empty() {
            return Ok(String::new());
        }
        if segments.len() == 1 {
            return self.transcribe_samples(&segments[0]);
        }
        let mut pieces = Vec::with_capacity(segments.len());
        for seg in segments {
            let piece = self.transcribe_samples(seg)?;
            let trimmed = piece.trim();
            if !trimmed.is_empty() {
                pieces.push(trimmed.to_string());
            }
        }
        Ok(join_segment_transcripts(&pieces))
    }
}

fn normalize_sensevoice_language(hint: Option<&str>) -> String {
    let Some(raw) = hint.map(str::trim).filter(|s| !s.is_empty()) else {
        return "auto".to_string();
    };
    match raw.to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-tw" | "zh-hk" | "zh-hant" | "chinese" => "zh".to_string(),
        "en" | "en-us" | "en-gb" | "english" => "en".to_string(),
        "ja" | "ja-jp" | "japanese" => "ja".to_string(),
        "ko" | "ko-kr" | "korean" => "ko".to_string(),
        "yue" | "cantonese" => "yue".to_string(),
        _ => "auto".to_string(),
    }
}

/// 防御性清理 SenseVoice 可能输出的 `<|zh|>` / `<|HAPPY|>` / `<|BGM|>` 等特殊标记。
pub fn strip_sensevoice_control_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        if let Some(end_rel) = rest[start + 2..].find("|>") {
            rest = &rest[start + 2 + end_rel + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub fn join_segment_transcripts(pieces: &[String]) -> String {
    let mut combined = String::new();
    for piece in pieces {
        let p = piece.trim();
        if p.is_empty() {
            continue;
        }
        if combined.is_empty() {
            combined.push_str(p);
            continue;
        }
        let prev_last = combined.chars().last().unwrap_or(' ');
        let next_first = p.chars().next().unwrap_or(' ');
        if prev_last.is_ascii_alphanumeric() && next_first.is_ascii_alphanumeric() {
            combined.push(' ');
        } else if !matches!(
            prev_last,
            '。' | '，' | '！' | '？' | '；' | '、' | '.' | ',' | '!' | '?' | ';' | ' '
        ) {
            combined.push('，');
        }
        combined.push_str(p);
    }
    combined
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_sensevoice_special_tags_cleanly() {
        let raw = "<|zh|><|NEUTRAL|><|Speech|><|withitn|>今天下午3点开架构评审会。";
        assert_eq!(
            strip_sensevoice_control_tags(raw),
            "今天下午3点开架构评审会。"
        );
    }

    #[test]
    fn joins_multi_segment_transcripts_naturally() {
        let segs = vec![
            "第一段语音已经带了句号。".to_string(),
            "第二段没带标点".to_string(),
            "第三段继续收尾。".to_string(),
        ];
        assert_eq!(
            join_segment_transcripts(&segs),
            "第一段语音已经带了句号。第二段没带标点，第三段继续收尾。"
        );
    }

    #[test]
    fn live_sensevoice_int8_model_benchmark_when_installed() {
        let Ok(dir) = crate::asr::local::models::model_dir(
            crate::asr::local::models::ModelId::SenseVoiceSmall,
        ) else {
            return;
        };
        if !crate::asr::local::models::is_downloaded(
            crate::asr::local::models::ModelId::SenseVoiceSmall,
        ) {
            return;
        }
        let t0 = std::time::Instant::now();
        let engine = SenseVoiceEngine::load(&dir, Some("auto")).expect("load SenseVoice INT8");
        let load_ms = t0.elapsed().as_millis();

        let wav_bytes = include_bytes!("../../../vendor/qwen-asr/samples/test_speech.wav");
        let (_pcm, samples_i16, audio_ms) =
            stype_audio::decode_wav_pcm16le(wav_bytes).expect("decode test_speech.wav");
        let samples_f32: Vec<f32> = samples_i16.into_iter().map(|s| s as f32 / 32768.0).collect();

        let t1 = std::time::Instant::now();
        let prepared = stype_audio::prepare_f32_for_offline_asr(&samples_f32, true);
        let text = engine
            .transcribe_segments(&prepared.segments)
            .expect("transcribe SenseVoice");
        let infer_ms = t1.elapsed().as_millis();
        println!(
            "[sensevoice-bench] EN audio_ms={audio_ms} load_ms={load_ms} infer_ms={infer_ms} text={text:?}"
        );
        assert!(text.to_ascii_lowercase().contains("test"));

        if let Ok(zh_wav) = std::fs::read("/tmp/stype_sv_zh_test.wav") {
            let (_pcm2, zh_i16, zh_ms) =
                stype_audio::decode_wav_pcm16le(&zh_wav).expect("decode zh wav");
            let zh_f32: Vec<f32> = zh_i16.into_iter().map(|s| s as f32 / 32768.0).collect();
            let t2 = std::time::Instant::now();
            let prep_zh = stype_audio::prepare_f32_for_offline_asr(&zh_f32, true);
            let zh_text = engine
                .transcribe_segments(&prep_zh.segments)
                .expect("transcribe zh");
            let zh_infer_ms = t2.elapsed().as_millis();
            println!(
                "[sensevoice-bench] ZH audio_ms={zh_ms} infer_ms={zh_infer_ms} text={zh_text:?}"
            );
        }
    }
}
