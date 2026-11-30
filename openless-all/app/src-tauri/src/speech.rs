//! 本地语音朗读(划词问答的「发音」按钮)。
//!
//! 音色链:**豆包语音合成大模型优先**(v3 unidirectional,复用已配置的
//! volcengine app_key/access_key,resource-id seed-tts-1.0,中英混读自然)
//! → 任何一步失败**静默降级系统 `say`**(离线免费;CJK 占比挑 Tingting/Samantha)。
//! 接口文档:volcengine.com/docs/6561/1598757(2026-07 调研核实)。
//! 同一时刻只保留一个播放进程(say 或 afplay):新朗读先杀旧的,`stop` 显式停。

use std::path::PathBuf;
use std::process::Child;
use std::sync::Mutex;

struct SpeakingHandle {
    child: Child,
    temp_file: Option<PathBuf>,
}

/// 当前播放进程(say 或 afplay)及其待清理的临时音频文件。std Mutex 足够:锁内只有 kill/spawn,无跨 await。
static SPEAKING: Mutex<Option<SpeakingHandle>> = Mutex::new(None);
static SPEECH_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 朗读文本限长:发音场景是词/短语/句子,超长说明调用方传错了东西。
const MAX_SPEAK_CHARS: usize = 600;

fn normalize_tts_provider(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "volcengine" => "volcengine",
        "system" => "system",
        _ => "local",
    }
}

/// 发音(单词/短语/试听):尊重用户配置的 `tts_provider` 来源边界——
/// - `volcengine`:豆包优先 → 本地神经模型 → 系统 `say`
/// - `local`(默认):本地神经模型优先 → 系统 `say`(不静默外发云端)
/// - `system`:直走系统 `say`
pub async fn speak(text: &str, provider: &str, voice: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("朗读内容为空".to_string());
    }
    let clipped: String = trimmed.chars().take(MAX_SPEAK_CHARS).collect();
    let route = normalize_tts_provider(provider);
    stop();

    if route == "system" {
        return speak_system(&clipped);
    }

    // ① 仅当用户显式选择豆包时才请求云端 TTS。
    if route == "volcengine" {
        if let Some((app_id, token)) = volcengine_credentials() {
            match volcengine_tts(&clipped, &app_id, &token, voice).await {
                Ok(mp3) => {
                    return play_temp_file(mp3);
                }
                Err(e) => {
                    log::warn!("[speech] 发音豆包失败,降级本地模型: {e}");
                }
            }
        }
    }

    // ② 内置本地模型。
    let seq = SPEECH_TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let wav = std::env::temp_dir().join(format!(
        "openless-say-{}-{}.wav",
        std::process::id(),
        seq
    ));
    let units = prosody_units(&clipped);
    let out = wav.clone();
    let ok = tokio::task::spawn_blocking(move || synth_units_to_wav(&units, 1.0, &out))
        .await
        .unwrap_or(false);
    if ok {
        return play_temp_file(wav);
    }
    let _ = std::fs::remove_file(&wav);
    // ③ 系统兜底。
    log::warn!("[speech] 本地模型不可用,发音降级系统音色");
    speak_system(&clipped)
}

pub fn stop() {
    if let Some(mut handle) = SPEAKING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    {
        let _ = handle.child.kill();
        let _ = handle.child.wait();
        if let Some(temp_path) = handle.temp_file.take() {
            let _ = std::fs::remove_file(temp_path);
        }
    }
}

fn volcengine_credentials() -> Option<(String, String)> {
    use crate::persistence::{CredentialAccount, CredentialsVault};
    let app_id = CredentialsVault::get(CredentialAccount::VolcengineAppKey)
        .ok()
        .flatten()
        .filter(|v| !v.trim().is_empty())?;
    let token = CredentialsVault::get(CredentialAccount::VolcengineAccessKey)
        .ok()
        .flatten()
        .filter(|v| !v.trim().is_empty())?;
    Some((app_id, token))
}

/// 豆包语音合成大模型(v3 HTTP chunked 单向流式)。凭证与 bigasr 同源,
/// 但头名不同:TTS 用 X-Api-App-Id(值 = ASR 的 app_key)。
/// 响应为 NDJSON:每行 {"code":0,"data":"<b64>"},code=20000000 为结束帧;
/// 逐行解码拼接即完整 mp3。任何错误码转 Err 走系统音色降级。
const DEFAULT_BIGTTS_SPEAKER: &str = "zh_female_cancan_mars_bigtts";

async fn volcengine_tts(
    text: &str,
    app_id: &str,
    token: &str,
    voice: &str,
) -> Result<std::path::PathBuf, String> {
    use base64::Engine;

    let speaker = {
        let v = voice.trim();
        if v.is_empty() { DEFAULT_BIGTTS_SPEAKER } else { v }
    };
    let body = serde_json::json!({
        "user": { "uid": "stype" },
        "req_params": {
            "text": text,
            "speaker": speaker,
            "audio_params": { "format": "mp3", "sample_rate": 24000 }
        }
    });
    let client = crate::polish::shared_http_client("https://openspeech.bytedance.com", 15);
    let resp = client
        .post("https://openspeech.bytedance.com/api/v3/tts/unidirectional")
        .header("X-Api-App-Id", app_id)
        .header("X-Api-Access-Key", token)
        .header("X-Api-Resource-Id", "seed-tts-1.0")
        .header("X-Api-Request-Id", uuid::Uuid::new_v4().to_string())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?;
    let status = resp.status();
    let raw = resp
        .text()
        .await
        .map_err(|e| format!("响应读取失败(HTTP {status}): {e}"))?;

    let mut audio: Vec<u8> = Vec::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let frame: serde_json::Value = serde_json::from_str(line)
            .map_err(|e| format!("响应帧解析失败(HTTP {status}): {e}; frame={}", &line[..line.len().min(160)]))?;
        let code = frame.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        match code {
            0 => {
                if let Some(data) = frame.get("data").and_then(|v| v.as_str()) {
                    let chunk = base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .map_err(|e| format!("音频解码失败: {e}"))?;
                    audio.extend_from_slice(&chunk);
                }
            }
            20000000 => break, // 结束帧
            _ => {
                let message = frame
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                return Err(format!(
                    "HTTP {status} code={code} message={message}(45000000=音色/服务未开通,请到火山控制台开通「语音合成大模型」)"
                ));
            }
        }
    }
    if audio.is_empty() {
        return Err(format!("HTTP {status} 未收到音频数据"));
    }
    let seq = SPEECH_TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "openless-tts-{}-{}.mp3",
        std::process::id(),
        seq
    ));
    std::fs::write(&path, &audio).map_err(|e| format!("音频落盘失败: {e}"))?;
    log::info!(
        "[speech] 豆包 TTS OK speaker={} ({} chars → {} bytes)",
        speaker,
        text.chars().count(),
        audio.len()
    );
    Ok(path)
}

fn install_speaking_handle(child: Child, temp_file: Option<PathBuf>) {
    let previous = {
        let mut guard = SPEAKING.lock().unwrap_or_else(|p| p.into_inner());
        guard.replace(SpeakingHandle { child, temp_file })
    };
    if let Some(mut old) = previous {
        let _ = old.child.kill();
        let _ = old.child.wait();
        if let Some(old_path) = old.temp_file.take() {
            let _ = std::fs::remove_file(old_path);
        }
    }
}

fn spawn_temp_cleanup_watcher(expected_path: PathBuf) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            let finished_path = {
                let mut guard = SPEAKING.lock().unwrap_or_else(|p| p.into_inner());
                let same_file = guard
                    .as_ref()
                    .and_then(|h| h.temp_file.as_ref())
                    .is_some_and(|p| p == &expected_path);
                if !same_file {
                    return;
                }
                let exited = guard
                    .as_mut()
                    .is_none_or(|h| !matches!(h.child.try_wait(), Ok(None)));
                if exited {
                    guard.take().and_then(|mut h| h.temp_file.take())
                } else {
                    None
                }
            };
            if let Some(path) = finished_path {
                let _ = std::fs::remove_file(path);
                return;
            }
        }
    });
}

fn play_temp_file(path: PathBuf) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let child = match std::process::Command::new("/usr/bin/afplay")
            .arg(&path)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(format!("播放启动失败: {e}"));
            }
        };
        install_speaking_handle(child, Some(path.clone()));
        spawn_temp_cleanup_watcher(path);
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = std::fs::remove_file(&path);
        log::warn!("[speech] 当前平台暂不支持播放");
        Ok(())
    }
}

fn play_file(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let child = std::process::Command::new("/usr/bin/afplay")
            .arg(path)
            .spawn()
            .map_err(|e| format!("播放启动失败: {e}"))?;
        install_speaking_handle(child, None);
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        log::warn!("[speech] 当前平台暂不支持播放");
        Ok(())
    }
}

fn speak_system(text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let voice = pick_voice(text);
        let spawn = |voice: Option<&str>| {
            let mut cmd = std::process::Command::new("/usr/bin/say");
            if let Some(v) = voice {
                cmd.arg("-v").arg(v);
            }
            cmd.arg(text).spawn()
        };
        let child = spawn(voice).or_else(|_| spawn(None)).map_err(|e| {
            log::warn!("[speech] say spawn failed: {e}");
            format!("朗读启动失败: {e}")
        })?;
        log::info!(
            "[speech] system voice speaking {} chars voice={}",
            text.chars().count(),
            voice.unwrap_or("default")
        );
        install_speaking_handle(child, None);
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        log::warn!("[speech] 当前平台暂不支持朗读");
        Ok(())
    }
}

/// 按 CJK 字符占比挑系统音色:中文占两成以上用 Tingting,否则 Samantha。
#[cfg(target_os = "macos")]
fn pick_voice(text: &str) -> Option<&'static str> {
    let total = text.chars().count().max(1);
    let cjk = text
        .chars()
        .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
        .count();
    if cjk * 5 >= total {
        Some("Tingting")
    } else {
        Some("Samantha")
    }
}

// ── 本地神经 TTS(MeloTTS zh_en via sherpa-onnx,模型内置 Resources) ──────
// 懒加载常驻:首次合成初始化(~1s),之后每段仅推理耗时。加载失败记日志,
// 朗读队列自动落回系统 say —— 本地模型永远只是"更好",不会"更坏"。

#[cfg(target_os = "macos")]
mod local_tts {
    use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig};
    use std::sync::Mutex;

    /// 外层 None=未初始化;内层 None=初始化失败(不再重试,日志已记)。
    static ENGINE: Mutex<Option<Option<OfflineTts>>> = Mutex::new(None);

    /// 模型目录:打包后 = Stype.app/Contents/Resources/tts/melo-zh-en;
    /// dev(cargo run)回落到仓库 src-tauri/resources/tts/melo-zh-en。
    fn model_dir() -> Option<std::path::PathBuf> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(contents) = exe.parent().and_then(|p| p.parent()) {
                for rel in ["Resources/tts/melo-zh-en", "Resources/resources/tts/melo-zh-en"] {
                    let packaged = contents.join(rel);
                    if packaged.join("model.onnx").exists() {
                        return Some(packaged);
                    }
                }
            }
        }
        let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/tts/melo-zh-en");
        dev.join("model.onnx").exists().then_some(dev)
    }

    pub fn model_available() -> bool {
        model_dir().is_some()
    }

    fn init_engine() -> Option<OfflineTts> {
        let dir = model_dir()?;
        let to_s = |p: std::path::PathBuf| Some(p.to_string_lossy().to_string());
        let mut config = OfflineTtsConfig::default();
        config.model.vits.model = to_s(dir.join("model.onnx"));
        config.model.vits.lexicon = to_s(dir.join("lexicon.txt"));
        config.model.vits.tokens = to_s(dir.join("tokens.txt"));
        config.model.vits.dict_dir = to_s(dir.join("dict"));
        // 模型自带的正则化规则:数字/日期/电话读法与多音字正音。不接的话
        // "2026年" 会被逐字念,接上后按自然语序读。
        let fsts = ["date.fst", "number.fst", "phone.fst", "new_heteronym.fst"]
            .iter()
            .map(|f| dir.join(f).to_string_lossy().to_string())
            .filter(|p| std::path::Path::new(p).exists())
            .collect::<Vec<_>>()
            .join(",");
        if !fsts.is_empty() {
            config.rule_fsts = Some(fsts);
        }
        config.model.num_threads = 4;
        match OfflineTts::create(&config) {
            Some(tts) => {
                log::info!("[speech] 本地 TTS 引擎就绪(MeloTTS zh_en)");
                Some(tts)
            }
            None => {
                log::warn!("[speech] 本地 TTS 初始化失败,长文将走系统音色(模型目录: {dir:?})");
                None
            }
        }
    }

    /// 合成一段拿原始采样(f32)与采样率:韵律拼接用。阻塞推理。
    pub fn synth_samples(text: &str, speed: f32) -> Option<(Vec<f32>, i32)> {
        let mut guard = ENGINE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            super::ENGINE_STATE.store(1, std::sync::atomic::Ordering::SeqCst);
            let engine = init_engine();
            super::ENGINE_STATE.store(
                if engine.is_some() { 2 } else { 3 },
                std::sync::atomic::Ordering::SeqCst,
            );
            *guard = Some(engine);
        }
        let engine = guard.as_ref().and_then(|inner| inner.as_ref())?;
        let generation = GenerationConfig {
            speed: speed.clamp(0.5, 2.0),
            sid: 0,
            ..GenerationConfig::default()
        };
        let audio =
            engine.generate_with_config(text, &generation, None::<fn(&[f32], f32) -> bool>)?;
        Some((audio.samples().to_vec(), audio.sample_rate()))
    }

    /// 合成一段到 wav。阻塞推理,调用方放 spawn_blocking。
    pub fn synth_to_wav(text: &str, speed: f32, out: &std::path::Path) -> bool {
        let mut guard = ENGINE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            super::ENGINE_STATE.store(1, std::sync::atomic::Ordering::SeqCst);
            let engine = init_engine();
            super::ENGINE_STATE.store(
                if engine.is_some() { 2 } else { 3 },
                std::sync::atomic::Ordering::SeqCst,
            );
            *guard = Some(engine);
        }
        let Some(engine) = guard.as_ref().and_then(|inner| inner.as_ref()) else {
            return false;
        };
        let generation = GenerationConfig {
            speed: speed.clamp(0.5, 2.0),
            sid: 0,
            ..GenerationConfig::default()
        };
        match engine.generate_with_config(text, &generation, None::<fn(&[f32], f32) -> bool>) {
            Some(audio) => audio.save(out.to_string_lossy().as_ref()),
            None => {
                log::warn!("[speech] 本地 TTS 合成失败({} chars)", text.chars().count());
                false
            }
        }
    }
}

// ── 朗读引擎(Read Aloud):长文切段顺序播放,toggle 语义 ────────────────
// 设计契约见 docs/zh-CN/2026-07-07-read-aloud-design.zh-CN.md。
// 代计数器 READ_GEN:每次 start/stop 自增,任务循环逐段校验,过期即退出——
// 与 QA 面板的 session_id 守卫同思路。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static READ_GEN: AtomicU64 = AtomicU64::new(0);
static READING_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 本地引擎状态:0=未初始化 1=预热中 2=就绪 3=初始化失败。
static ENGINE_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// 朗读阶段:0=空闲 1=合成中(第一声还没出来) 2=播放中。页面据此给反馈。
static READ_PHASE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn engine_state() -> &'static str {
    match ENGINE_STATE.load(Ordering::SeqCst) {
        1 => "warming",
        2 => "ready",
        3 => "failed",
        _ => {
            if local_model_ready() { "cold" } else { "missing" }
        }
    }
}

pub fn read_phase() -> &'static str {
    match READ_PHASE.load(Ordering::SeqCst) {
        1 => "synthesizing",
        2 => "playing",
        _ => "idle",
    }
}

/// 短文走豆包的阈值(字符):超过则逐段走免费通道(P2 本地模型,当前 say)。
const SHORT_TEXT_THRESHOLD: usize = 120;
/// 切段目标长度:句读边界聚合,过短合并、过长硬切。
const SEGMENT_TARGET_CHARS: usize = 280;
/// 首段目标长度:故意切小,让第一声尽快出来(后续段由预取无缝衔接)。
const FIRST_SEGMENT_TARGET_CHARS: usize = 80;

/// 本地神经模型是否可用(文件存在即视为可用;真实初始化仍是懒加载)。
/// 启动时后台预热本地引擎(懒加载首次 ~1.2s,预热后首次朗读即刻出声)。
pub fn prewarm_local_engine() {
    #[cfg(target_os = "macos")]
    {
        std::thread::Builder::new()
            .name("openless-tts-prewarm".into())
            .spawn(|| {
                let out = std::env::temp_dir().join("openless-tts-prewarm.wav");
                let _ = local_tts::synth_to_wav("你好", 1.0, &out);
                let _ = std::fs::remove_file(&out);
            })
            .ok();
    }
}

pub fn local_model_ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        local_tts::model_available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn is_reading() -> bool {
    READING_ACTIVE.load(Ordering::SeqCst)
}

pub fn stop_reading() {
    READ_GEN.fetch_add(1, Ordering::SeqCst);
    READING_ACTIVE.store(false, Ordering::SeqCst);
    READ_PHASE.store(0, Ordering::SeqCst);
    stop();
    log::info!("[speech] reading stopped");
}

/// 朗读入口(toggle 由调用方处理 is_reading 分支)。阻塞直到读完或被停,
/// 调用方应放 async_runtime::spawn 里(内部合成走 async,播放段间 await)。
pub async fn start_reading(text: String, provider: &str, voice: &str, speed: f32) {
    let gen = READ_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    READING_ACTIVE.store(true, Ordering::SeqCst);
    READ_PHASE.store(1, Ordering::SeqCst);
    let total_chars = text.chars().count();
    let segments = group_units(prosody_units(&text));
    log::info!(
        "[speech] reading start: {} chars → {} segments (short_threshold={})",
        total_chars,
        segments.len(),
        SHORT_TEXT_THRESHOLD
    );

    // 三种来源分工:local(默认)=全程本地模型;volcengine=短文豆包/长文本地
    // (省额度);system=全程系统音色。本地失败一律退 say。
    let use_volc_short = provider == "volcengine"
        && total_chars <= SHORT_TEXT_THRESHOLD
        && volcengine_credentials().is_some();
    let allow_local = true; // say 只是内部兜底,本地模型永远是免费通道首选

    // 本地合成预取:播放第 N 段时后台合成第 N+1 段,段间无缝。
    let mut prefetch: Option<(std::path::PathBuf, tokio::task::JoinHandle<bool>)> = None;
    for (index, segment) in segments.iter().enumerate() {
        if READ_GEN.load(Ordering::SeqCst) != gen {
            cleanup_prefetch(prefetch.take()).await;
            return; // 被新一轮朗读/停止取代
        }
        log::info!("[speech] reading segment {}/{}", index + 1, segments.len());
        let segment_text = segment
            .iter()
            .map(|u| u.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let mut played = if use_volc_short {
            match volcengine_credentials() {
                Some((app_id, token)) => match volcengine_tts(&segment_text, &app_id, &token, voice).await {
                    Ok(mp3) => {
                        let ok = play_file_and_wait(&mp3, gen).await;
                        let _ = std::fs::remove_file(&mp3);
                        ok
                    }
                    Err(e) => {
                        log::warn!("[speech] reading 豆包段失败,降级: {e}");
                        false
                    }
                },
                None => false,
            }
        } else {
            false
        };
        if !played && allow_local {
            // 免费通道①:本地神经模型(MeloTTS)。取预取结果或现场合成。
            let (wav, ok) = match prefetch.take() {
                Some((path, handle)) => {
                    let ok = handle.await.unwrap_or(false);
                    (path, ok)
                }
                None => {
                    let path = reading_wav_path(index);
                    let units = segment.clone();
                    let out = path.clone();
                    let ok = tokio::task::spawn_blocking(move || synth_units_to_wav(&units, speed, &out))
                        .await
                        .unwrap_or(false);
                    (path, ok)
                }
            };
            if READ_GEN.load(Ordering::SeqCst) != gen {
                let _ = std::fs::remove_file(&wav);
                return;
            }
            if ok {
                // 播放前先启动下一段预取(仅本地通道有意义)。
                if index + 1 < segments.len() {
                    let next_path = reading_wav_path(index + 1);
                    let next_units = segments[index + 1].clone();
                    let np = next_path.clone();
                    prefetch = Some((
                        next_path,
                        tokio::task::spawn_blocking(move || synth_units_to_wav(&next_units, speed, &np)),
                    ));
                }
                played = play_file_and_wait(&wav, gen).await;
                let _ = std::fs::remove_file(&wav);
            }
        }
        if !played {
            // 免费通道②:系统 say 兜底(system 来源直达这里)。
            if !speak_system_and_wait(&segment_text, speed, gen).await {
                cleanup_prefetch(prefetch.take()).await;
                break;
            }
        }
    }
    cleanup_prefetch(prefetch.take()).await;
    if READ_GEN.load(Ordering::SeqCst) == gen {
        READING_ACTIVE.store(false, Ordering::SeqCst);
        READ_PHASE.store(0, Ordering::SeqCst);
        log::info!("[speech] reading finished");
    }
}

fn reading_wav_path(index: usize) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "openless-read-{}-{}.wav",
        std::process::id(),
        index
    ))
}

#[cfg(test)]
fn synth_local_sync(text: &str, speed: f32, out: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        local_tts::synth_to_wav(text, speed, out)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, speed, out);
        false
    }
}

async fn cleanup_prefetch(prefetch: Option<(std::path::PathBuf, tokio::task::JoinHandle<bool>)>) {
    if let Some((path, handle)) = prefetch {
        let _ = handle.await;
        let _ = std::fs::remove_file(path);
    }
}

/// 播放文件并等待结束;期间代变化(被停)则杀进程返回 false。
async fn play_file_and_wait(path: &std::path::Path, gen: u64) -> bool {
    if play_file(path).is_err() {
        return false;
    }
    READ_PHASE.store(2, Ordering::SeqCst);
    wait_current_playback(gen).await
}

async fn speak_system_and_wait(text: &str, speed: f32, gen: u64) -> bool {
    #[cfg(target_os = "macos")]
    {
        let rate = (175.0 * speed.clamp(0.5, 2.0)) as i32;
        let voice = pick_voice(text);
        let mut cmd = std::process::Command::new("/usr/bin/say");
        if let Some(v) = voice {
            cmd.arg("-v").arg(v);
        }
        let child = match cmd.arg("-r").arg(rate.to_string()).arg(text).spawn() {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[speech] reading say spawn failed: {e}");
                return false;
            }
        };
        install_speaking_handle(child, None);
        READ_PHASE.store(2, Ordering::SeqCst);
        wait_current_playback(gen).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, speed, gen);
        false
    }
}

/// 轮询等当前播放进程退出(50ms 步进);代变化即杀进程退出。
async fn wait_current_playback(gen: u64) -> bool {
    loop {
        if READ_GEN.load(Ordering::SeqCst) != gen {
            stop();
            return false;
        }
        let (done, temp_to_remove) = {
            let mut guard = SPEAKING.lock().unwrap_or_else(|p| p.into_inner());
            match guard.as_mut() {
                None => (true, None),
                Some(handle) => match handle.child.try_wait() {
                    Ok(Some(_)) | Err(_) => {
                        let temp = guard.take().and_then(|mut h| h.temp_file.take());
                        (true, temp)
                    }
                    Ok(None) => (false, None),
                },
            }
        };
        if let Some(path) = temp_to_remove {
            let _ = std::fs::remove_file(path);
        }
        if done {
            return READ_GEN.load(Ordering::SeqCst) == gen;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// 韵律单元:一句话 + 句尾应停顿的毫秒数。停顿由我们在音频层插静音控制,
/// 不指望模型"读出"标点(用户实测 MeloTTS 对句读/换行停顿不敏感)。
#[derive(Debug, Clone, PartialEq)]
pub struct ProsodyUnit {
    pub text: String,
    pub pause_ms: u32,
}

/// 句末停顿(。！？!?)
const PAUSE_SENTENCE_MS: u32 = 360;
/// 分句停顿(；;)与英文句点
const PAUSE_CLAUSE_MS: u32 = 280;
/// 换行(同段内)
const PAUSE_LINE_MS: u32 = 520;
/// 空行(段落)
const PAUSE_PARAGRAPH_MS: u32 = 760;
/// 破折号(——/—/–):语义转折,停顿且不送模型(会被乱念)
const PAUSE_DASH_MS: u32 = 320;
/// 省略号(……/…/...):余味停顿,同样不送模型
const PAUSE_ELLIPSIS_MS: u32 = 450;
/// 冒号(：/:):提起下文的短停顿(时间 3:15 与 URL 里的冒号不断)
const PAUSE_COLON_MS: u32 = 240;

/// 把原文解析成韵律单元:在句读/换行处断开,记录该处应有的停顿。
/// 逗号、顿号留在单元内部交给模型;连续换行折叠成一次段落停顿。
pub fn prosody_units(text: &str) -> Vec<ProsodyUnit> {
    let text = normalize_for_tts(text);
    let mut units: Vec<ProsodyUnit> = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '。' | '！' | '？' | '!' | '?' => {
                current.push(ch);
                flush_unit(&mut units, &mut current, PAUSE_SENTENCE_MS);
            }
            // 破折号族:折叠连续(——),断句停顿,字符本身不进模型。
            '—' | '―' | '–' => {
                while matches!(chars.peek(), Some('—' | '―' | '–')) {
                    chars.next();
                }
                break_with_pause(&mut units, &mut current, PAUSE_DASH_MS);
            }
            // 省略号:…… 或 … ,不进模型。
            '…' => {
                while chars.peek() == Some(&'…') {
                    chars.next();
                }
                break_with_pause(&mut units, &mut current, PAUSE_ELLIPSIS_MS);
            }
            // 冒号:提起下文停顿;时间(3:15)/URL(://) 里的冒号不断。
            '：' | ':' => {
                let next_is_tight = chars
                    .peek()
                    .is_some_and(|c| c.is_ascii_digit() || *c == '/');
                if ch == ':' && next_is_tight {
                    current.push(ch);
                    continue;
                }
                current.push(ch);
                flush_unit(&mut units, &mut current, PAUSE_COLON_MS);
            }
            '.' | '；' | ';' => {
                // "..." 省略号写法:折叠成一次余味停顿,点号不进模型。
                if ch == '.' && chars.peek() == Some(&'.') {
                    while chars.peek() == Some(&'.') {
                        chars.next();
                    }
                    break_with_pause(&mut units, &mut current, PAUSE_ELLIPSIS_MS);
                    continue;
                }
                current.push(ch);
                // 点号后紧跟字母/数字不断句:小数(1.5)、域名(a.b)、文件名(x.txt)。
                // 真正的英文句号后面必然是空格或行尾,不受影响。
                if ch == '.' && chars.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
                    continue;
                }
                flush_unit(&mut units, &mut current, PAUSE_CLAUSE_MS);
            }
            '\n' => {
                let mut newlines = 1;
                while chars.peek() == Some(&'\n') {
                    chars.next();
                    newlines += 1;
                }
                let pause = if newlines > 1 { PAUSE_PARAGRAPH_MS } else { PAUSE_LINE_MS };
                if current.trim().is_empty() {
                    // 空单元说明停顿紧跟上一句:升级上一单元的停顿。
                    if let Some(last) = units.last_mut() {
                        last.pause_ms = last.pause_ms.max(pause);
                    }
                    current.clear();
                } else {
                    flush_unit(&mut units, &mut current, pause);
                }
            }
            _ => current.push(ch),
        }
    }
    flush_unit(&mut units, &mut current, PAUSE_SENTENCE_MS);
    units
}

/// 断句但不携带触发字符(破折号/省略号):当前积累文本成单元;
/// 若当前为空(符号紧跟上一句),把停顿并到上一单元。
fn break_with_pause(units: &mut Vec<ProsodyUnit>, current: &mut String, pause_ms: u32) {
    if current.trim().is_empty() {
        if let Some(last) = units.last_mut() {
            last.pause_ms = last.pause_ms.max(pause_ms);
        }
        current.clear();
        return;
    }
    flush_unit(units, current, pause_ms);
}

/// 送模型前的轻量清洗:markdown 噪声与排版残渣。
/// - 反引号/星号(代码与加粗标记)整批移除
/// - 行首的 `#` 标题记号、`- `/`* `/`> ` 列表引用记号剥掉(行为换行,停顿已有)
/// - tab → 空格,3+ 连续空格折叠
fn normalize_for_tts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(b) => (b, true),
            None => (line, false),
        };
        let trimmed = body.trim_start();
        let stripped = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("> "))
            .unwrap_or_else(|| trimmed.trim_start_matches('#').trim_start());
        out.push_str(stripped);
        if newline {
            out.push('\n');
        }
    }
    let mut cleaned = String::with_capacity(out.len());
    let mut space_run = 0;
    for ch in out.chars() {
        match ch {
            '`' | '*' => continue,
            '\t' | ' ' => {
                space_run += 1;
                if space_run <= 2 {
                    cleaned.push(' ');
                }
            }
            _ => {
                space_run = 0;
                cleaned.push(ch);
            }
        }
    }
    cleaned
}

fn flush_unit(units: &mut Vec<ProsodyUnit>, current: &mut String, pause_ms: u32) {
    let text = current.trim();
    if !text.is_empty() {
        // 超长无句读的单元硬切(保险,极少触发)。
        let chars: Vec<char> = text.chars().collect();
        for chunk in chars.chunks(SEGMENT_TARGET_CHARS) {
            units.push(ProsodyUnit {
                text: chunk.iter().collect(),
                pause_ms: 0,
            });
        }
        if let Some(last) = units.last_mut() {
            last.pause_ms = pause_ms;
        }
    }
    current.clear();
}

/// 韵律单元按长度分组成播放段:首段小(快出声),后续大(减少调度)。
pub fn group_units(units: Vec<ProsodyUnit>) -> Vec<Vec<ProsodyUnit>> {
    let mut segments: Vec<Vec<ProsodyUnit>> = Vec::new();
    let mut buf: Vec<ProsodyUnit> = Vec::new();
    let mut buf_chars = 0usize;
    for unit in units {
        let target = if segments.is_empty() {
            FIRST_SEGMENT_TARGET_CHARS
        } else {
            SEGMENT_TARGET_CHARS
        };
        let len = unit.text.chars().count();
        if buf_chars > 0 && buf_chars + len > target {
            segments.push(std::mem::take(&mut buf));
            buf_chars = 0;
        }
        buf_chars += len;
        buf.push(unit);
    }
    if !buf.is_empty() {
        segments.push(buf);
    }
    segments
}

/// 逐单元合成 + 按标点插静音 → 单个 16-bit PCM wav。任一单元失败即整段失败(退 say)。
fn synth_units_to_wav(units: &[ProsodyUnit], speed: f32, out: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut samples: Vec<f32> = Vec::new();
        let mut sample_rate: i32 = 0;
        for unit in units {
            let Some((chunk, rate)) = local_tts::synth_samples(&unit.text, speed) else {
                return false;
            };
            if sample_rate == 0 {
                sample_rate = rate;
            }
            samples.extend_from_slice(&chunk);
            if unit.pause_ms > 0 && sample_rate > 0 {
                // 语速也作用于停顿:读得快,停顿相应收短。
                let scaled = (unit.pause_ms as f32 / speed.clamp(0.5, 2.0)) as u32;
                let n = (sample_rate as u64 * scaled as u64 / 1000) as usize;
                samples.extend(std::iter::repeat(0.0_f32).take(n));
            }
        }
        if samples.is_empty() || sample_rate <= 0 {
            return false;
        }
        write_wav_i16(out, &samples, sample_rate as u32)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (units, speed, out);
        false
    }
}

/// 最小 16-bit PCM 单声道 WAV 写出。
fn write_wav_i16(path: &std::path::Path, samples: &[f32], sample_rate: u32) -> bool {
    let mut data: Vec<u8> = Vec::with_capacity(44 + samples.len() * 2);
    let byte_rate = sample_rate * 2;
    let data_len = (samples.len() * 2) as u32;
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + data_len).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&sample_rate.to_le_bytes());
    data.extend_from_slice(&byte_rate.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        data.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, data).is_ok()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{group_units, pick_voice, prosody_units};

    #[test]
    fn prosody_pauses_follow_punctuation_and_blank_lines() {
        // 验证意图:句号=句停顿;逗号不断开;空行升级为段落停顿;小数点不断句。
        let units = prosody_units("第一句，带逗号。第二句！\n\n新段落 1.5 倍速。");
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].text, "第一句，带逗号。");
        assert_eq!(units[0].pause_ms, 360);
        assert_eq!(units[1].pause_ms, 760); // 句停顿被空行升级为段落停顿
        assert!(units[2].text.contains("1.5"));
    }

    #[test]
    fn dash_ellipsis_colon_and_markdown_are_handled() {
        // 破折号:断句停顿,符号不进文本。
        let units = prosody_units("他停了下来——然后继续说。");
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "他停了下来");
        assert_eq!(units[0].pause_ms, 320);
        // 省略号(两种写法)同样不进文本。
        let e = prosody_units("等等……好吧。再想想...算了。");
        assert!(e.iter().all(|u| !u.text.contains('…') && !u.text.contains("..")));
        // 冒号断句;时间与 URL 不误伤。
        let c = prosody_units("注意：会议 3:15 开始,详见 https://a.b/c 页面。");
        assert_eq!(c[0].text, "注意：");
        assert_eq!(c[0].pause_ms, 240);
        assert!(c[1].text.contains("3:15"));
        assert!(c[1].text.contains("https://a.b/c"));
        // markdown 噪声清洗:标题井号/加粗星号/反引号/列表记号不进模型。
        let m = prosody_units("## 标题\n- **重点** `code` 内容。");
        assert!(m.iter().all(|u| !u.text.contains('#')
            && !u.text.contains('*')
            && !u.text.contains('`')));
        assert!(m.iter().any(|u| u.text.contains("重点")));
    }

    #[test]
    fn grouping_keeps_first_segment_small_and_hard_splits_long_runs() {
        let long = "很长的句子".repeat(80); // 400 字无句读 → 硬切
        let segs = group_units(prosody_units(&long));
        assert!(segs.len() >= 2);
        let many = "短句。".repeat(60);
        let grouped = group_units(prosody_units(&many));
        let first_len: usize = grouped[0].iter().map(|u| u.text.chars().count()).sum();
        assert!(first_len <= 80 + 3, "首段应小于等于首段目标,实际 {first_len}");
    }

    /// 真合成冒烟:模型在 dev 目录存在时,初始化引擎并合成一小段中英混排,
    /// 断言 wav 落盘且非空。验证意图=引擎配置(路径/词典)与推理链真的能出声,
    /// 而不只是编译通过。模型缺失(如 CI)自动跳过。
    #[test]
    fn local_tts_synthesizes_when_model_present() {
        let dev_model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/tts/melo-zh-en/model.onnx");
        if !dev_model.exists() {
            eprintln!("skip: 本地 TTS 模型缺失");
            return;
        }
        let out = std::env::temp_dir().join("openless-tts-smoke.wav");
        let _ = std::fs::remove_file(&out);
        let ok = super::synth_local_sync("你好，hello world。", 1.0, &out);
        assert!(ok, "本地合成应成功");
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        assert!(size > 10_000, "wav 应非空,实际 {size} bytes");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn voice_follows_language() {
        assert_eq!(pick_voice("sandbox mechanism"), Some("Samantha"));
        assert_eq!(pick_voice("沙箱是一种隔离机制"), Some("Tingting"));
        // 中英混排:中文过两成即用中文音色(混排句由中文音色读更自然)。
        assert_eq!(pick_voice("这个 sandbox 很安全"), Some("Tingting"));
    }

    #[test]
    fn normalize_tts_provider_defaults_unknown_to_local() {
        assert_eq!(super::normalize_tts_provider("volcengine"), "volcengine");
        assert_eq!(super::normalize_tts_provider("  SYSTEM "), "system");
        assert_eq!(super::normalize_tts_provider("local"), "local");
        assert_eq!(super::normalize_tts_provider(""), "local");
    }
}
