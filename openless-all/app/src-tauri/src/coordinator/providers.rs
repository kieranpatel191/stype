use super::*;

#[cfg(test)]
pub(super) fn is_keyless_local_asr_provider(id: &str) -> bool {
    if crate::asr::local::is_local_qwen3(id) {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        crate::asr::local::foundry::is_foundry_local_whisper(id)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        false
    }
}

#[cfg(target_os = "macos")]
pub(super) fn ensure_local_qwen3_model_ready() -> Result<(), String> {
    let prefs = || -> Result<crate::types::UserPreferences, String> {
        crate::persistence::PreferencesStore::new()
            .map_err(|e| e.to_string())
            .map(|s| s.get())
    }()?;
    if crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model).is_none() {
        return Err(
            "尚未下载本机离线语音模型，请先在「设置 → 本地离线模型」下载 226MB 极速通用版或千问专业版"
                .to_string(),
        );
    }
    Ok(())
}

/// 一次 dictation 结束后，按 prefs.local_asr_keep_loaded_secs 决定何时释放
/// 内存里的 Qwen3-ASR 引擎。0 = 立即释放；其它值 = sleep N 秒后看 last_used。
/// 多次会话叠加多个 sleep 任务，每个独立 check：只要中间又被使用过就跳过释放。
pub(super) fn schedule_local_asr_release(inner: &Arc<Inner>) {
    let keep_secs = inner.prefs.get().local_asr_keep_loaded_secs;
    let cache = Arc::clone(&inner.local_asr_cache);
    if keep_secs == 0 {
        cache.release_now();
        return;
    }
    let dur = std::time::Duration::from_secs(keep_secs as u64);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(dur).await;
        cache.release_if_idle(dur);
    });
}

#[cfg(target_os = "windows")]
pub(super) fn foundry_local_asr_release_keep_secs(inner: &Arc<Inner>) -> u32 {
    inner.prefs.get().foundry_local_asr_keep_loaded_secs
}

#[cfg(target_os = "windows")]
pub(super) fn foundry_release_session_is_current(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    inner.state.lock().session_id == session_id
}

#[cfg(target_os = "windows")]
pub(super) fn schedule_foundry_local_asr_release(inner: &Arc<Inner>, session_id: SessionId) {
    let keep_secs = foundry_local_asr_release_keep_secs(inner);
    let runtime = Arc::clone(&inner.foundry_local_runtime);
    let inner = Arc::clone(inner);
    tauri::async_runtime::spawn(async move {
        if keep_secs > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(keep_secs as u64)).await;
        }
        if !foundry_release_session_is_current(&inner, session_id) {
            return;
        }
        if let Err(error) = runtime.release_now().await {
            log::warn!("[foundry-asr] scheduled release failed: {error:#}");
        }
    });
}

#[cfg(target_os = "macos")]
pub(super) fn qwen_force_language_for_working_languages(working_languages: &[String]) -> Option<String> {
    if working_languages.len() != 1 {
        return None;
    }
    let normalized = match working_languages[0].trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-tw" | "zh-hk" | "zh-hant" | "chinese" => "Chinese",
        "en" | "en-us" | "en-gb" | "english" => "English",
        "ja" | "ja-jp" | "japanese" => "Japanese",
        "ko" | "ko-kr" | "korean" => "Korean",
        "fr" | "french" => "French",
        "de" | "german" => "German",
        "es" | "spanish" => "Spanish",
        "ru" | "russian" => "Russian",
        _ => return None,
    };
    let supported = crate::asr::local::QwenAsrEngine::supported_languages();
    supported
        .into_iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(normalized))
}

#[cfg(target_os = "macos")]
pub(super) fn build_acllm_prompt_for_session(inner: &Arc<Inner>) -> Option<String> {
    let prefs = inner.prefs.get();
    let hotwords = asr_guidance_phrases(inner);
    if !prefs.local_asr_context_aware {
        return crate::asr::whisper::build_prompt_from_phrases(&hotwords);
    }
    let air_gap_active = inner.active_air_gap_enforced.load(std::sync::atomic::Ordering::SeqCst);
    let cursor_prefix = if air_gap_active {
        None
    } else {
        crate::asr::local::acllm_context::capture_safe_cursor_prefix(64)
    };
    let recent_edits: Vec<(String, String)> = inner
        .post_insert_learning
        .lock()
        .list()
        .into_iter()
        .take(8)
        .map(|item| (item.original_inserted, item.edited_span))
        .collect();
    let bundle = crate::asr::local::acllm_context::compose_acllm_prompt(
        cursor_prefix.as_deref(),
        &recent_edits,
        &hotwords,
    );
    log::info!(
        "[acllm] composed end-side context prompt: cursor_chars={} user_edits={} hotwords={}",
        bundle.cursor_prefix_chars,
        bundle.user_modify_count,
        bundle.hotword_count
    );
    bundle.prompt
}

#[cfg(target_os = "macos")]
pub(super) async fn build_local_qwen3(
    inner: &Arc<Inner>,
) -> anyhow::Result<Arc<crate::asr::local::LocalQwenAsr>> {
    build_local_qwen3_with_partial(inner, None).await
}

#[cfg(target_os = "macos")]
pub(super) async fn build_local_qwen3_with_partial(
    inner: &Arc<Inner>,
    partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> anyhow::Result<Arc<crate::asr::local::LocalQwenAsr>> {
    let prefs = inner.prefs.get();
    let model_id = crate::asr::local::models::resolve_ready_model(&prefs.local_asr_active_model)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "尚未下载本机离线语音模型（当前首选: {}）",
                prefs.local_asr_active_model
            )
        })?;
    let dir = crate::asr::local::models::model_dir(model_id)?;
    let app = inner
        .app
        .lock()
        .clone()
        .ok_or_else(|| anyhow::anyhow!("AppHandle 未绑定"))?;
    let prompt = build_acllm_prompt_for_session(inner);
    let force_language = qwen_force_language_for_working_languages(&prefs.working_languages);
    let sensevoice_lang_hint = if prefs.working_languages.len() == 1 {
        prefs.working_languages.first().cloned()
    } else {
        None
    };
    let want_two_pass_preview = prefs.local_asr_two_pass_synergy || model_id.is_sensevoice();
    let fast_vad_segment = prefs.local_asr_fast_vad_segment;

    let cache = Arc::clone(&inner.local_asr_cache);
    let (engine, live_preview_engine) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let primary = cache.get_or_load_model(model_id, &dir, sensevoice_lang_hint.as_deref())?;
        let preview = if want_two_pass_preview {
            cache.get_or_load_live_preview_sensevoice(sensevoice_lang_hint.as_deref())
        } else {
            None
        };
        Ok((primary, preview))
    })
    .await
    .map_err(|e| anyhow::anyhow!("spawn_blocking join failed: {e:#}"))??;

    Ok(crate::asr::local::LocalUnifiedAsr::new_unified(
        app,
        model_id,
        engine,
        live_preview_engine,
        prompt,
        force_language,
        fast_vad_segment,
        partial_callback,
    ))
}

/// `whisper` 是 OpenAI 原生；`siliconflow` / `zhipu` / `groq` 都暴露
/// OpenAI 兼容的 `/audio/transcriptions`，统一走 `WhisperBatchASR`。
/// 新增 OpenAI 兼容 ASR 时只需在这里加一项。
///
/// 注：DashScope 的 Qwen3-ASR-Flash 不在此列——它用 MultiModalConversation
/// (messages=[{content:[{audio:...}]}]) 协议，不是 Whisper multipart，需要
/// 单独 ASR 客户端，留给 V2。
pub(super) fn is_whisper_compatible_provider(id: &str) -> bool {
    matches!(id, "whisper" | "siliconflow" | "zhipu" | "groq")
}

pub(super) fn is_bailian_provider(id: &str) -> bool {
    id == crate::asr::bailian::PROVIDER_ID
}

pub(super) fn apply_chinese_script_preference(text: &str, pref: ChineseScriptPreference) -> String {
    if text.is_empty() {
        return String::new();
    }
    let config = match pref {
        ChineseScriptPreference::Simplified => Some(BuiltinConfig::T2s),
        ChineseScriptPreference::Traditional => Some(BuiltinConfig::S2t),
        ChineseScriptPreference::Auto => None,
    };
    let Some(config) = config else {
        return text.to_string();
    };
    match OpenCC::from_config(config) {
        Ok(converter) => converter.convert(text),
        Err(err) => {
            log::warn!("[coord] OpenCC init failed, skip script conversion: {err}");
            text.to_string()
        }
    }
}

pub(super) enum AuxiliaryStreamingConnector {
    Volcengine {
        asr: Arc<VolcengineStreamingASR>,
        bridge: Arc<DeferredAsrBridge>,
    },
    Bailian {
        asr: Arc<BailianRealtimeASR>,
        bridge: Arc<DeferredAsrBridge>,
    },
}

impl AuxiliaryStreamingConnector {
    pub(super) async fn open_session(&self) -> Result<(), String> {
        match self {
            Self::Volcengine { asr, .. } => asr.open_session().await.map_err(|e| e.to_string()),
            Self::Bailian { asr, .. } => asr.open_session().await.map_err(|e| e.to_string()),
        }
    }

    pub(super) fn attach(&self, label: &str) {
        match self {
            Self::Volcengine { asr, bridge } => {
                let target: Arc<dyn crate::asr::AudioConsumer> = Arc::clone(asr) as _;
                let flushed = bridge.attach(target);
                log::info!("[{label}] Volcengine ASR connected; flushed {flushed} deferred audio bytes");
            }
            Self::Bailian { asr, bridge } => {
                let target: Arc<dyn crate::asr::AudioConsumer> = Arc::clone(asr) as _;
                let flushed = bridge.attach(target);
                log::info!("[{label}] Bailian ASR connected; flushed {flushed} deferred audio bytes");
            }
        }
    }
}

pub(super) struct PreparedAuxiliaryAsr {
    pub(super) active_asr: ActiveAsr,
    pub(super) consumer: Arc<dyn crate::recorder::AudioConsumer>,
    pub(super) streaming_connector: Option<AuxiliaryStreamingConnector>,
}

pub(super) async fn prepare_auxiliary_active_asr(
    inner: &Arc<Inner>,
    partial_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> Result<PreparedAuxiliaryAsr, String> {
    let active_asr = CredentialsVault::get_active_asr();

    #[cfg(target_os = "windows")]
    if foundry::is_foundry_local_whisper(&active_asr) {
        let _ = partial_callback;
        let prefs = inner.prefs.get();
        let model_alias = if foundry::model_alias_is_known(&prefs.foundry_local_asr_model) {
            prefs.foundry_local_asr_model.clone()
        } else {
            foundry::DEFAULT_MODEL_ALIAS.to_string()
        };
        let language_hint = prefs.foundry_local_asr_language_hint.trim().to_string();
        let language_hint = if language_hint.is_empty() {
            None
        } else {
            Some(language_hint)
        };
        let local = Arc::new(FoundryLocalWhisperAsr::new(
            Arc::clone(&inner.foundry_local_runtime),
            model_alias,
            prefs.foundry_local_runtime_source.clone(),
            language_hint,
        ));
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&local) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::FoundryLocalWhisper(local),
            consumer,
            streaming_connector: None,
        });
    }

    #[cfg(target_os = "macos")]
    if crate::asr::local::is_local_qwen3(&active_asr) {
        let local = build_local_qwen3_with_partial(inner, partial_callback)
            .await
            .map_err(|e| format!("本地模型初始化失败: {e}"))?;
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&local) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Local(local),
            consumer,
            streaming_connector: None,
        });
    }

    if is_bailian_provider(&active_asr) {
        let _ = partial_callback;
        let asr = Arc::new(BailianRealtimeASR::new(read_bailian_credentials()));
        let bridge = Arc::new(DeferredAsrBridge::new());
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Bailian(Arc::clone(&asr)),
            consumer,
            streaming_connector: Some(AuxiliaryStreamingConnector::Bailian { asr, bridge }),
        });
    }

    if is_whisper_compatible_provider(&active_asr) {
        let _ = partial_callback;
        let (api_key, base_url, model) = read_whisper_credentials();
        let whisper_prompt =
            crate::asr::whisper::build_prompt_from_phrases(&asr_guidance_phrases(inner));
        let whisper = Arc::new(WhisperBatchASR::new(
            api_key,
            base_url,
            model,
            whisper_prompt,
        ));
        let consumer: Arc<dyn crate::recorder::AudioConsumer> = Arc::clone(&whisper) as _;
        return Ok(PreparedAuxiliaryAsr {
            active_asr: ActiveAsr::Whisper(whisper),
            consumer,
            streaming_connector: None,
        });
    }

    let asr = Arc::new(VolcengineStreamingASR::new(
        read_volc_credentials(),
        enabled_hotwords(inner),
    ));
    if let Some(cb) = partial_callback {
        asr.set_partial_callback(cb);
    }
    let bridge = Arc::new(DeferredAsrBridge::new());
    let consumer: Arc<dyn crate::recorder::AudioConsumer> = bridge.clone();
    Ok(PreparedAuxiliaryAsr {
        active_asr: ActiveAsr::Volcengine(Arc::clone(&asr)),
        consumer,
        streaming_connector: Some(AuxiliaryStreamingConnector::Volcengine { asr, bridge }),
    })
}

pub(super) async fn finalize_auxiliary_active_asr(
    inner: &Arc<Inner>,
    asr: ActiveAsr,
    label: &str,
) -> Result<crate::asr::RawTranscript, String> {
    let timeout_duration = std::time::Duration::from_secs(COORDINATOR_GLOBAL_TIMEOUT_SECS);
    match asr {
        ActiveAsr::Volcengine(asr) => {
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[{label}] send last frame failed: {e}");
            }
            match tokio::time::timeout(timeout_duration, asr.await_final_result()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    asr.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        ActiveAsr::Whisper(w) => {
            match tokio::time::timeout(timeout_duration, w.transcribe()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    w.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        ActiveAsr::Bailian(asr) => {
            if let Err(e) = asr.send_last_frame().await {
                log::error!("[{label}] Bailian send last frame failed: {e}");
            }
            match tokio::time::timeout(timeout_duration, asr.await_final_result()).await {
                Ok(Ok(raw)) => {
                    record_remote_asr_usage(raw.duration_ms);
                    Ok(raw)
                }
                Ok(Err(e)) => Err(format!("识别失败: {e}")),
                Err(_) => {
                    asr.cancel();
                    Err("识别超时".to_string())
                }
            }
        }
        #[cfg(target_os = "windows")]
        ActiveAsr::FoundryLocalWhisper(local) => {
            let result = local
                .transcribe(foundry_audio_transcribe_timeout_duration())
                .await;
            if foundry_local_asr_release_keep_secs(inner) == 0 {
                let _ = inner.foundry_local_runtime.release_now().await;
            }
            result.map_err(|e| format!("本地识别失败: {e}"))
        }
        #[cfg(target_os = "macos")]
        ActiveAsr::Local(local) => {
            let audio_secs = (local.buffer_duration_ms() as f64) / 1000.0;
            let local_timeout = local_qwen_transcribe_timeout(audio_secs);
            let result = tokio::time::timeout(local_timeout, local.transcribe()).await;
            inner.local_asr_cache.touch();
            schedule_local_asr_release(inner);
            match result {
                Ok(Ok(raw)) => Ok(raw),
                Ok(Err(e)) => Err(format!("本地识别失败: {e}")),
                Err(_) => Err("识别超时".to_string()),
            }
        }
    }
}

/// 润色文本；失败时返回原文 + 失败原因，调用方据此弹错误胶囊 + 写历史 error_code。
/// 之前固定返回 String，调用方拿不到失败信号 → 用户感知"为什么风格设置没生效"。issue #57。
/// 流式润色的三态结果。让上层（dictation pipeline）能区分「已经流出去了」、
/// 「降级到一次性」和「真失败了走 raw 兜底」三种 case。
pub enum StreamingPolishOutcome {
    /// 流式润色成功，`String` 是已经一边流一边交给 `on_delta` 的全部文本（用于写
    /// history、做词条命中统计）。调用方不应再 `inserter.insert(&text)`，因为字符
    /// 已经通过键盘事件落到光标处。
    Streamed(String),
    /// 当前配置不支持流式：用户没开 streaming_insert / Gemini provider / Codex
    /// provider / Raw 模式 / 翻译模式 / 不是 macOS。调用方应回到现有的
    /// `polish_or_passthrough` 一次性路径，跟历史行为完全一致。
    UnsupportedFallback,
    /// 流式过程中失败（HTTP / 解析 / 空流等）。`String` 是失败原因，调用方应当
    /// 走 raw 兜底（同 `polish_or_passthrough` 失败分支的语义）。
    Failed(String),
}

/// 流式润色入口。在不支持流式的所有 case 都返回 `UnsupportedFallback`，让调用方
/// 透明降级。不修改任何持久化 / 焦点 / 光标状态。
///
/// `on_delta` 每收到一个 SSE chunk 就被调用一次（同步），调用方负责把 chunk 实际
/// 模拟键盘事件落到光标 —— 见 `coordinator/dictation.rs` 的流式分支。
/// `should_cancel` 用户取消时返回 true，立即 break SSE 读循环避免烧 quota。
pub async fn polish_or_passthrough_streaming<F, C>(
    raw: &RawTranscript,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
    on_delta: F,
    should_cancel: C,
) -> StreamingPolishOutcome
where
    F: Fn(&str) + Send + Sync,
    C: Fn() -> bool + Send + Sync,
{
    if mode == PolishMode::Raw && !raw_mode_uses_llm(style_system_prompt) {
        log::info!("[coord] streaming polish skipped: mode=Raw, fall back to one-shot");
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        log::info!(
            "[coord] streaming polish skipped: active LLM provider=gemini (v1 not implemented), fall back to one-shot"
        );
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    let provider = match build_active_llm_provider(llm_thinking_enabled) {
        Ok(p) => p,
        Err(e) => {
            log::error!("[coord] streaming polish: build provider failed: {e}");
            return StreamingPolishOutcome::Failed(e.to_string());
        }
    };
    if !provider.supports_streaming_polish() {
        log::info!(
            "[coord] streaming polish skipped: provider does not support streaming (likely codex OAuth), fall back to one-shot"
        );
        return StreamingPolishOutcome::UnsupportedFallback;
    }
    log::info!(
        "[coord] streaming polish START: provider=openai-compatible mode={:?} raw_chars={} prior_turns={}",
        mode,
        raw.text.chars().count(),
        prior_turns.len()
    );
    match provider
        .polish_streaming(
            &raw.text,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            prior_turns,
            on_delta,
            should_cancel,
        )
        .await
    {
        Ok(text) => {
            log::info!(
                "[coord] streaming polish OK: final_chars={}",
                text.chars().count()
            );
            StreamingPolishOutcome::Streamed(text)
        }
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] streaming polish FAILED: {reason}");
            StreamingPolishOutcome::Failed(reason)
        }
    }
}

pub(super) fn flush_recorded_llm_usage() -> Option<u32> {
    let samples = crate::polish::drain_recorded_llm_usage_samples();
    let mut latest_cached: Option<u32> = None;
    for sample in samples {
        if sample.cached_prompt_tokens > 0 {
            latest_cached = Some(sample.cached_prompt_tokens.min(u32::MAX as u64) as u32);
        }
        if let Err(err) = crate::persistence::record_llm_usage_with_cache(
            sample.prompt_tokens,
            sample.completion_tokens,
            sample.cached_prompt_tokens,
        ) {
            log::warn!("[usage] record polish llm usage failed: {err:#}");
        }
    }
    latest_cached
}

pub(super) async fn polish_or_passthrough(
    raw: &RawTranscript,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
) -> (String, Option<String>) {
    if mode == PolishMode::Raw && !raw_mode_uses_llm(style_system_prompt) {
        return (raw.text.clone(), None);
    }
    match polish_text(
        &raw.text,
        mode,
        hotwords,
        style_system_prompt,
        working_languages,
        chinese_script_preference,
        output_language_preference,
        llm_thinking_enabled,
        front_app,
        prior_turns,
    )
    .await
    {
        Ok(s) => {
            let _ = flush_recorded_llm_usage();
            (s, None)
        }
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] polish failed, falling back to raw: {reason}");
            (raw.text.clone(), Some(reason))
        }
    }
}

pub(super) async fn polish_text(
    raw: &str,
    mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
    prior_turns: &[(String, String)],
) -> anyhow::Result<String> {
    // 谷歌 Gemini 分支：所有 LLM provider 共用 ark.* 凭据槽，唯独 Gemini 走原生
    // generateContent / 自带 thinkingConfig 控制；其余 provider 走 OpenAI
    // 兼容协议，并在该路径里按 provider/channel 下发对应的思考开关。
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .polish(
                raw,
                mode,
                hotwords,
                style_system_prompt,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                front_app,
                prior_turns,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .polish(
            raw,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            prior_turns,
        )
        .await?)
}

pub(super) async fn execute_ai_command_text(
    instruction: &str,
    selected_text: Option<&str>,
    clipboard_reference: Option<&str>,
    hotwords: &[String],
    chinese_script_preference: ChineseScriptPreference,
    llm_thinking_enabled: bool,
) -> anyhow::Result<String> {
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .execute_ai_command(
                instruction,
                selected_text,
                clipboard_reference,
                hotwords,
                chinese_script_preference,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .execute_ai_command(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
        )
        .await?)
}

pub(super) async fn execute_ai_command_streaming<F, C>(
    instruction: &str,
    selected_text: Option<&str>,
    clipboard_reference: Option<&str>,
    hotwords: &[String],
    chinese_script_preference: ChineseScriptPreference,
    llm_thinking_enabled: bool,
    on_delta: F,
    should_cancel: C,
) -> anyhow::Result<String>
where
    F: Fn(&str) + Send + Sync,
    C: Fn() -> bool + Send + Sync,
{
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .execute_ai_command_streaming(
                instruction,
                selected_text,
                clipboard_reference,
                hotwords,
                chinese_script_preference,
                on_delta,
                should_cancel,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .execute_ai_command_streaming(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
            on_delta,
            should_cancel,
        )
        .await?)
}

/// 翻译路径——和 polish 一样失败时返回原文 + 失败原因，避免"不丢字"约定被违反（CLAUDE.md）。
pub(super) async fn translate_or_passthrough(
    raw: &RawTranscript,
    target_language: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
) -> (String, Option<String>) {
    match translate_text(
        &raw.text,
        target_language,
        working_languages,
        chinese_script_preference,
        output_language_preference,
        llm_thinking_enabled,
        front_app,
    )
    .await
    {
        Ok(s) => {
            let _ = flush_recorded_llm_usage();
            (s, None)
        }
        Err(e) => {
            let reason = e.to_string();
            log::error!("[coord] translate failed, falling back to raw: {reason}");
            (raw.text.clone(), Some(reason))
        }
    }
}

pub(super) async fn translate_text(
    raw: &str,
    target_language: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    llm_thinking_enabled: bool,
    front_app: Option<&str>,
) -> anyhow::Result<String> {
    // 见 polish_text 顶部注释——同样的 Gemini / OpenAI-compatible 路由逻辑。
    let active_llm = CredentialsVault::get_active_llm();
    if active_llm == "gemini" {
        let (api_key, model, base_url) = read_gemini_credentials()?;
        let provider = GeminiProvider::new(
            GeminiConfig::new(api_key, model, base_url).with_thinking_enabled(llm_thinking_enabled),
        );
        return Ok(provider
            .translate_to(
                raw,
                target_language,
                working_languages,
                chinese_script_preference,
                output_language_preference,
                front_app,
            )
            .await?);
    }

    let provider = build_active_llm_provider(llm_thinking_enabled)?;
    Ok(provider
        .translate_to(
            raw,
            target_language,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
        )
        .await?)
}

pub(super) fn read_whisper_credentials() -> (String, String, String) {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let base_url = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .ok()
        .flatten()
        .unwrap_or_default();
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "whisper-1".to_string());
    (api_key, base_url, model)
}

pub(super) fn read_bailian_credentials() -> BailianCredentials {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let endpoint = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_ENDPOINT.to_string());
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_MODEL.to_string());
    let vocabulary_id = CredentialsVault::get(CredentialAccount::AsrVocabularyId)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    BailianCredentials {
        api_key,
        endpoint,
        model,
        vocabulary_id,
    }
}

pub(super) fn read_volc_credentials() -> VolcengineCredentials {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let app_id = CredentialsVault::get(CredentialAccount::VolcengineAppKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let access_token = CredentialsVault::get(CredentialAccount::VolcengineAccessKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let resource_id = CredentialsVault::get(CredentialAccount::VolcengineResourceId)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| VolcengineCredentials::default_resource_id().to_string());
    VolcengineCredentials {
        endpoint: CredentialsVault::get(CredentialAccount::AsrEndpoint)
            .ok().flatten().unwrap_or_default(),
        api_key,
        app_id,
        access_token,
        resource_id,
    }
}

pub(super) const SCENE_ASR_GUIDANCE_LIMIT: usize = 100;
pub(super) const SCENE_ASR_GUIDANCE_PER_RULE_LIMIT: usize = 12;
pub(super) const SCENE_ASR_GUIDANCE_MAX_CHARS: usize = 24;

pub(super) fn enabled_hotwords(inner: &Arc<Inner>) -> Vec<DictionaryHotword> {
    inner
        .vocab
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|e| DictionaryHotword {
            phrase: e.phrase,
            enabled: e.enabled,
        })
        .collect()
}

pub(super) fn enabled_dictation_hotwords(inner: &Arc<Inner>) -> Vec<DictionaryHotword> {
    asr_guidance_phrases(inner)
        .into_iter()
        .map(|phrase| DictionaryHotword {
            phrase,
            enabled: true,
        })
        .collect()
}

pub(super) fn asr_guidance_phrases(inner: &Arc<Inner>) -> Vec<String> {
    let mut phrases = enabled_phrases(inner);
    append_correction_rule_target_phrases(inner, &mut phrases);
    append_recent_learned_edit_phrases(inner, &mut phrases);
    append_live_contextual_bias_phrases(inner, &mut phrases);
    append_scene_recognition_asr_guidance(inner, &mut phrases);
    append_workspace_symbol_asr_guidance(inner, &mut phrases);
    append_host_domain_asr_guidance(inner, &mut phrases);
    phrases
}

fn push_unique_guidance_phrase(phrases: &mut Vec<String>, candidate: &str) {
    let clean = candidate.trim();
    if clean.is_empty() || clean.chars().count() > 28 {
        return;
    }
    if !phrases.iter().any(|p| p.eq_ignore_ascii_case(clean)) {
        phrases.push(clean.to_string());
    }
}

pub(super) fn append_correction_rule_target_phrases(
    inner: &Arc<Inner>,
    phrases: &mut Vec<String>,
) {
    for rule in inner.correction_rules.list().unwrap_or_default() {
        if rule.enabled && !rule.replacement.contains("{num}") {
            push_unique_guidance_phrase(phrases, &rule.replacement);
        }
    }
}

pub(super) fn append_recent_learned_edit_phrases(
    inner: &Arc<Inner>,
    phrases: &mut Vec<String>,
) {
    for item in inner.post_insert_learning.lock().list().into_iter().take(10) {
        if let Some(right) = item.candidate.right.as_deref() {
            push_unique_guidance_phrase(phrases, right);
        }
    }
}

pub(super) fn append_live_contextual_bias_phrases(
    inner: &Arc<Inner>,
    phrases: &mut Vec<String>,
) {
    if inner
        .active_air_gap_enforced
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    let mut context_slices: Vec<String> = Vec::new();
    if let Some((_, tail)) = inner.active_preceding_field_tail.lock().clone() {
        context_slices.push(tail);
    }
    if let Ok(recent_hist) = inner.history.list() {
        for entry in recent_hist.into_iter().take(2) {
            if !entry.final_text.trim().is_empty() {
                context_slices.push(entry.final_text);
            }
        }
    }
    let refs: Vec<&str> = context_slices.iter().map(String::as_str).collect();
    for entity in stype_lexicon::extract_contextual_bias_entities(&refs, 12) {
        push_unique_guidance_phrase(phrases, &entity);
    }
}

pub(super) fn append_host_domain_asr_guidance(inner: &Arc<Inner>, phrases: &mut Vec<String>) {
    if !inner.prefs.get().ambient_host_adaptation_enabled {
        return;
    }
    let front_label = inner.state.lock().front_app.clone();
    let (front_name, front_bundle) =
        super::dictation::split_front_app_label(front_label.as_deref());
    for term in stype_lexicon::host_domain_hotwords_for_app(
        front_name.as_deref(),
        front_bundle.as_deref(),
    ) {
        push_unique_guidance_phrase(phrases, term);
    }
}

pub(super) fn append_workspace_symbol_asr_guidance(inner: &Arc<Inner>, phrases: &mut Vec<String>) {
    let prefs = inner.prefs.get();
    if !prefs.workspace_symbol_radar_enabled {
        return;
    }
    let front_label = inner.state.lock().front_app.clone();
    let (front_name, front_bundle) = super::dictation::split_front_app_label(front_label.as_deref());
    if !stype_lexicon::WorkspaceSymbolRadar::is_coding_app(
        front_name.as_deref(),
        front_bundle.as_deref(),
    ) && prefs.workspace_symbol_roots.is_empty()
    {
        return;
    }
    let (_, _, _, syms) = super::collect_active_workspace_symbols_for_inner(
        inner,
        front_name.as_deref(),
        front_bundle.as_deref(),
    );
    for sym in syms.into_iter().take(24) {
        if !phrases.iter().any(|p| p.eq_ignore_ascii_case(&sym)) {
            phrases.push(sym);
        }
    }
}

pub(super) fn append_scene_recognition_asr_guidance(inner: &Arc<Inner>, phrases: &mut Vec<String>) {
    let prefs = inner.prefs.get();
    let style_packs = inner.style_packs.list().unwrap_or_default();
    let before = phrases.len();
    append_scene_recognition_asr_guidance_from_prefs(
        &prefs.scene_recognition,
        &style_packs,
        phrases,
    );
    if phrases.len() > before {
        log::info!(
            "[scene-recognition] ASR guidance phrases prepared total={} added={} mode={:?}",
            phrases.len(),
            phrases.len() - before,
            prefs.scene_recognition.global_mode
        );
    }
}

pub(super) fn append_scene_recognition_asr_guidance_from_prefs(
    prefs: &crate::types::SceneRecognitionPrefs,
    style_packs: &[crate::types::StylePack],
    phrases: &mut Vec<String>,
) {
    if prefs.global_mode == SceneRecognitionMode::Off {
        return;
    }
    for rule in &prefs.rules {
        if !rule.enabled || matches!(rule.mode, crate::types::SceneRecognitionRuleMode::Off) {
            continue;
        }
        let rule_start_len = phrases.len();
        if let Some(pack) = style_packs
            .iter()
            .find(|pack| pack.id == rule.style_pack_id)
        {
            if let Some(profile) = pack.expert_profile.as_ref() {
                push_scene_asr_values_for_rule(
                    phrases,
                    &profile.trigger_suggestions,
                    rule_start_len,
                );
            }
            push_scene_asr_values_for_rule(phrases, &pack.app_profile_ids, rule_start_len);
            push_scene_asr_value_for_rule(phrases, &pack.name, rule_start_len);
            if let Some(profile) = pack.expert_profile.as_ref() {
                push_scene_asr_values_for_rule(phrases, &profile.user_phrases, rule_start_len);
            }
        }
        push_scene_asr_values_for_rule(phrases, &rule.trigger_phrases, rule_start_len);
        push_scene_asr_values_for_rule(phrases, &rule.app_matchers, rule_start_len);
        if phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT {
            break;
        }
    }
}

pub(super) fn push_scene_asr_values_for_rule(
    phrases: &mut Vec<String>,
    values: &[String],
    rule_start_len: usize,
) {
    for value in values {
        push_scene_asr_value_for_rule(phrases, value, rule_start_len);
        if scene_asr_rule_quota_reached(phrases, rule_start_len)
            || phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT
        {
            break;
        }
    }
}

pub(super) fn push_scene_asr_value_for_rule(phrases: &mut Vec<String>, value: &str, rule_start_len: usize) {
    if scene_asr_rule_quota_reached(phrases, rule_start_len) {
        return;
    }
    push_scene_asr_value(phrases, value);
}

pub(super) fn scene_asr_rule_quota_reached(phrases: &[String], rule_start_len: usize) -> bool {
    phrases.len().saturating_sub(rule_start_len) >= SCENE_ASR_GUIDANCE_PER_RULE_LIMIT
}

pub(super) fn push_scene_asr_value(phrases: &mut Vec<String>, value: &str) {
    if phrases.len() >= SCENE_ASR_GUIDANCE_LIMIT {
        return;
    }
    let trimmed = value.trim();
    let char_count = trimmed.chars().count();
    if trimmed.is_empty() || char_count > SCENE_ASR_GUIDANCE_MAX_CHARS {
        return;
    }
    if phrases
        .iter()
        .any(|phrase| phrase.eq_ignore_ascii_case(trimmed))
    {
        return;
    }
    phrases.push(trimmed.to_string());
}

/// 读 Gemini 凭据。所有 LLM provider 共用 ark.* 槽位（persistence 没做 per-provider
/// 隔离），所以这里也是从 `ArkApiKey` / `ArkModelId` / `ArkEndpoint` 三个槽读，
/// 但回退默认值改成谷歌的：base_url 默认 `https://generativelanguage.googleapis.com/v1beta`，
/// 模型默认 `gemini-2.5-flash`。Settings.tsx::onLlmProviderChange 在用户切到 gemini
/// 时会强制把 endpoint/model 覆盖为这两个默认值，所以 99% 情况下槽里读出来就是
/// 这两个；这里的 `unwrap_or_else` 是给极端情况兜底（如旧版本切换 bug 留下的脏数据）。
///
/// base_url 末尾去掉 `/`，让 `llm_gemini::generate_content_url` 拼接稳定。
/// 不去 `/chat/completions` 后缀——OpenAI 兼容路径才会有那个后缀，原生 Gemini 不会。
pub(super) fn read_gemini_credentials() -> anyhow::Result<(String, String, String)> {
    let api_key = CredentialsVault::get(CredentialAccount::ArkApiKey)?.unwrap_or_default();
    let model = CredentialsVault::get(CredentialAccount::ArkModelId)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "gemini-2.5-flash".to_string());
    let base_url = CredentialsVault::get(CredentialAccount::ArkEndpoint)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".to_string());
    if api_key.trim().is_empty() {
        anyhow::bail!("API Key 为空");
    }
    let base_url = base_url.trim_end_matches('/').to_string();
    Ok((api_key, model, base_url))
}

pub(super) async fn prewarm_active_llm_if_needed(llm_thinking_enabled: bool) {
    let active = CredentialsVault::get_active_llm();
    if active == "gemini" || active == CODEX_OAUTH_PROVIDER_ID {
        return;
    }
    if let Ok(provider) = build_active_llm_provider(llm_thinking_enabled) {
        provider.prewarm_connection().await;
    }
}

pub(super) fn build_active_llm_provider(llm_thinking_enabled: bool) -> anyhow::Result<ActiveLLMProvider> {
    let active = CredentialsVault::get_active_llm();
    let model =
        CredentialsVault::get(CredentialAccount::ArkModelId)?.filter(|s| !s.trim().is_empty());
    if active == CODEX_OAUTH_PROVIDER_ID {
        let config =
            CodexOAuthConfig::new(model.unwrap_or_else(|| CODEX_DEFAULT_MODEL.to_string()))
                .with_thinking_enabled(llm_thinking_enabled);
        return Ok(ActiveLLMProvider::Codex(CodexOAuthLLMProvider::new(config)));
    }

    let api_key = CredentialsVault::get(CredentialAccount::ArkApiKey)?.unwrap_or_default();
    let model = model.unwrap_or_else(|| {
        if active == "ark" {
            ARK_DEFAULT_LLM_MODEL.to_string()
        } else {
            "deepseek-v3-2".to_string()
        }
    });
    let endpoint = resolve_ark_endpoint(&api_key)?;
    let base_url = endpoint
        .trim_end_matches("/chat/completions")
        .trim_end_matches('/')
        .to_string();
    let config = OpenAICompatibleConfig::new(active, "Stype LLM", base_url, api_key, model)
        .with_thinking_enabled(llm_thinking_enabled);
    Ok(ActiveLLMProvider::OpenAI(OpenAICompatibleLLMProvider::new(
        config,
    )))
}

pub(super) fn resolve_ark_endpoint(api_key: &str) -> anyhow::Result<String> {
    let endpoint = CredentialsVault::get(CredentialAccount::ArkEndpoint)?.filter(|s| !s.is_empty());
    resolve_ark_endpoint_with_policy(api_key, endpoint)
}

pub(super) fn resolve_ark_endpoint_with_policy(
    api_key: &str,
    endpoint: Option<String>,
) -> anyhow::Result<String> {
    if api_key.trim().is_empty() && endpoint.is_none() {
        anyhow::bail!("API Key 为空");
    }
    Ok(endpoint
        .unwrap_or_else(|| "https://ark.cn-beijing.volces.com/api/v3/chat/completions".to_string()))
}

pub(super) fn run_golden_accuracy_benchmark_cli() -> i32 {
    struct Case {
        id: &'static str,
        app: &'static str,
        raw: &'static str,
        groups: &'static [&'static [&'static str]],
        forbid: &'static [&'static str],
    }

    const CASES: &[Case] = &[
        Case {
            id: "gh-issues",
            app: "Antigravity",
            raw: "同时也看一下我们 GitHub 上面的。三个一数。",
            groups: &[&["三个 issue", "3 个 issue", "三个issue", "3个issue"]],
            forbid: &["一数"],
        },
        Case {
            id: "md-feed",
            app: "Antigravity",
            raw: "你把你的这个看法和总的报告写成一个 ND 文件，我未给予主会话。",
            groups: &[&["MD 文件", "MD文件", ".md"], &["喂给主会话"]],
            forbid: &["ND", "未给予"],
        },
        Case {
            id: "jianying",
            app: "Antigravity",
            raw: "可以调节的那些滑杆参数还是要足够的，而且要比剪剪映的效果要更多。更优质。",
            groups: &[&["剪映"], &["滑杆"]],
            forbid: &["剪剪映"],
        },
        Case {
            id: "clash-cfg",
            app: "Antigravity",
            raw: "以下这个项目有没有必要集成在我们的 NClash 里边？我们与和我们原有的配置规则有什么冲突吗？",
            groups: &[&["mClash", "Clash"]],
            forbid: &["NClash", "我们与和我们"],
        },
        Case {
            id: "speed-acc",
            app: "Antigravity",
            raw: "初字速度好像村的比肩要快了，但是整体的视觉得准确率好低啊",
            groups: &[
                &["出字速度"],
                &["真的比之前"],
                &["识别准确率", "识别的准确率"],
            ],
            forbid: &["初字", "村的比肩"],
        },
        Case {
            id: "bageshuo",
            app: "Antigravity",
            raw: "确定已经把对标的品牌的优势都吸收了吗？尤其是腾讯和把哥说",
            groups: &[&["叭哥说"]],
            forbid: &["把哥说"],
        },
        Case {
            id: "pr-branch",
            app: "Cursor",
            raw: "帮我提一个皮尔到主分支，顺便跑一下单测",
            groups: &[&["PR"]],
            forbid: &["皮尔"],
        },
        Case {
            id: "readme-doc",
            app: "Cursor",
            raw: "顺便把瑞德米文档更新一下，里面的安装步骤写错了",
            groups: &[&["README"]],
            forbid: &["瑞德米"],
        },
        Case {
            id: "token-cache",
            app: "Antigravity",
            raw: "检查一下前缀缓存有没有命中，别每次都烧偷肯",
            groups: &[&["token", "Token"]],
            forbid: &["偷肯"],
        },
        Case {
            id: "vps-canvas",
            app: "微信",
            raw: "我们的无线画布也是接了这些模型的，全部都是通过 BPS 反向隧道到我本地跑6000的服务器",
            groups: &[&["无限画布"], &["VPS"], &["6000"]],
            forbid: &["无线画布", "BPS"],
        },
        Case {
            id: "codex-app",
            app: "Antigravity",
            raw: "你帮我审查一下，我现在 CodeS APP 里边运行对话的状态正常吗？",
            groups: &[&["Codex"]],
            forbid: &["CodeS"],
        },
        Case {
            id: "proxy-tizi",
            app: "Antigravity",
            raw: "我希望以后就默认用NClash去作为我的主要的代理梯址",
            groups: &[&["mClash", "Clash"], &["代理梯子"]],
            forbid: &["梯址", "NClash"],
        },
        Case {
            id: "commit-rollback",
            app: "Cursor",
            raw: "先看下代码仓最近三次可密特记录再回滚",
            groups: &[&["commit"]],
            forbid: &["可密特"],
        },
        Case {
            id: "self-correct-time",
            app: "微信",
            raw: "我们明天下午两点呃不对三点半在飞书开评审会",
            groups: &[&["三点半", "3点半", "3:30"]],
            forbid: &["两点"],
        },
        Case {
            id: "truth-numbers",
            app: "微信",
            raw: "千万不要删那5个表，保留前3天的备份就行",
            groups: &[&["不要"], &["5"], &["3", "三"]],
            forbid: &[],
        },
        Case {
            id: "filler-repeat",
            app: "Antigravity",
            raw: "这个是语义语义的一个理解，不对吗？",
            groups: &[&["语义"]],
            forbid: &["语义语义"],
        },
    ];

    const LEGACY_PROMPT: &str = "# 角色\n你是桌面语音输入法的极速语境同音纠偏与轻度顺滑器（对标微信输入法高精度语音输入）。\n\n# 当前任务\n对 `<raw_transcript>` 中的语音识别草稿做语境同音字纠偏与轻度口语顺滑，直接输出最终文本正文。\n\n# 核心规则\n1. 语境同音与近音纠偏（最高优先级）：结合整句语法语义、输入框紧邻前文、当前应用与专名热词，精准修正 ASR 同音错字、平翘舌（z/c/s↔zh/ch/sh）、前后鼻音（in/en↔ing/eng）、送气/不送气及分词粘连误听（例如「初字速度/兔子速度/数字速度」→「出字速度」，「视觉得准确率」→「识别的准确率」，「村的比肩」→「真的比之前」）。\n2. 轻度顺滑：剔除无意义口癖（呃、嗯、那个啥）与口误重说（中途改口以最终意思为准），补齐自然标点。\n3. 忠实克制：原句已通顺准确处保持原词原意，严格保留数字、否定词与英文术语；严禁扩写、严禁回答提问、严禁加引号或解释前缀。\n\n# 示例\n输入：<raw_transcript>\n初字速度好像村的比肩要快了，但是整体的视觉得准确率好低啊\n</raw_transcript>\n输出：出字速度好像真的比之前要快了，但是整体的识别准确率好低啊。";

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("failed to init tokio runtime: {e}");
            return 1;
        }
    };

    let active_asr = CredentialsVault::get_active_asr();
    let volc_res = read_volc_credentials().resource_id;
    let active_llm = CredentialsVault::get_active_llm();
    let configured_model = CredentialsVault::get(CredentialAccount::ArkModelId)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ARK_DEFAULT_LLM_MODEL.to_string());
    println!(
        "=== STYPE GOLDEN ACCURACY BENCHMARK (active_asr={active_asr} resource_id={volc_res} active_llm={active_llm} configured_model={configured_model}) ==="
    );

    let rules = crate::persistence::CorrectionRuleStore::new()
        .and_then(|s| s.list())
        .unwrap_or_default();
    let base_vocab: Vec<String> = crate::persistence::DictionaryStore::new()
        .and_then(|s| s.list())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.enabled)
        .map(|e| e.phrase)
        .collect();

    let api_key = CredentialsVault::get(CredentialAccount::ArkApiKey)
        .ok()
        .flatten()
        .unwrap_or_default();
    let endpoint = match resolve_ark_endpoint(&api_key) {
        Ok(ep) => ep,
        Err(e) => {
            eprintln!("LLM endpoint unavailable: {e}");
            return 1;
        }
    };
    let base_url = endpoint
        .trim_end_matches("/chat/completions")
        .trim_end_matches('/')
        .to_string();

    let mut candidate_models = vec![configured_model.clone()];
    if active_llm == "ark" {
        for extra in [
            "doubao-1-5-lite-32k-250115",
            "doubao-seed-2-0-lite-260215",
            "doubao-1-5-pro-32k-250115",
        ] {
            if !candidate_models.iter().any(|m| m == extra) {
                candidate_models.push(extra.to_string());
            }
        }
    }

    rt.block_on(async move {
        let langs = vec!["简体中文".to_string()];

        // 1. Run LEGACY BASELINE on configured_model (old prompt, 4 base hotwords, old case-sensitive replace)
        let legacy_provider = OpenAICompatibleLLMProvider::new(
            OpenAICompatibleConfig::new(
                active_llm.clone(),
                "Benchmark Legacy",
                base_url.clone(),
                api_key.clone(),
                configured_model.clone(),
            )
            .with_thinking_enabled(false),
        );
        let mut legacy_pass = 0usize;
        let mut legacy_ms = Vec::new();
        println!("\n--- [TRACK A] LEGACY BASELINE ({configured_model} + legacy prompt + {}-word bare vocab) ---", base_vocab.len());
        for c in CASES {
            let t0 = std::time::Instant::now();
            let first_ms_cell = std::sync::atomic::AtomicU64::new(0);
            let res = legacy_provider
                .polish_streaming(
                    c.raw,
                    PolishMode::Light,
                    &base_vocab,
                    LEGACY_PROMPT,
                    &langs,
                    ChineseScriptPreference::Simplified,
                    OutputLanguagePreference::Auto,
                    Some(c.app),
                    &[],
                    |_| {
                        let _ = first_ms_cell.compare_exchange(
                            0,
                            (t0.elapsed().as_millis() as u64).max(1),
                            std::sync::atomic::Ordering::SeqCst,
                            std::sync::atomic::Ordering::SeqCst,
                        );
                    },
                    || false,
                )
                .await;
            let first_ms = first_ms_cell.load(std::sync::atomic::Ordering::SeqCst);
            let total = t0.elapsed().as_millis() as u64;
            match res {
                Ok(mut out) => {
                    for r in rules.iter().filter(|r| r.enabled) {
                        out = out.replace(&r.pattern, &r.replacement);
                    }
                    legacy_ms.push((first_ms, total));
                    let ok = c.groups.iter().all(|g| g.iter().any(|needle| out.contains(needle)))
                        && c.forbid.iter().all(|bad| !out.contains(bad));
                    if ok {
                        legacy_pass += 1;
                    }
                    println!(
                        "[{}] {:18} ttft={:4}ms total={:4}ms -> {}",
                        if ok { "PASS" } else { "FAIL" },
                        c.id,
                        first_ms,
                        total,
                        out
                    );
                }
                Err(e) => println!("[ERR ] {:18} -> {e}", c.id),
            }
        }
        legacy_ms.sort_by_key(|x| x.1);
        let leg_p50 = legacy_ms.get(legacy_ms.len() / 2).copied().unwrap_or((0, 0));
        let leg_p95 = legacy_ms
            .get((legacy_ms.len() * 95 / 100).min(legacy_ms.len().saturating_sub(1)))
            .copied()
            .unwrap_or((0, 0));
        println!(
            "LEGACY SUMMARY: {}/{} ({:.1}%) | P50 ttft={}ms total={}ms | P95 ttft={}ms total={}ms",
            legacy_pass,
            CASES.len(),
            legacy_pass as f64 * 100.0 / CASES.len() as f64,
            leg_p50.0,
            leg_p50.1,
            leg_p95.0,
            leg_p95.1
        );

        // 2. Run UNIFIED UPGRADED PIPELINE across candidate_models
        for model_id in &candidate_models {
            let provider = OpenAICompatibleLLMProvider::new(
                OpenAICompatibleConfig::new(
                    active_llm.clone(),
                    "Benchmark Unified",
                    base_url.clone(),
                    api_key.clone(),
                    model_id.clone(),
                )
                .with_thinking_enabled(false),
            );
            // Quick 1-probe availability check for extra candidate models
            if model_id != &configured_model {
                let probe = provider
                    .polish_streaming(
                        "测试",
                        PolishMode::Light,
                        &[],
                        crate::polish::prompts::fast_light_rectify_system_prompt(),
                        &langs,
                        ChineseScriptPreference::Simplified,
                        OutputLanguagePreference::Auto,
                        None,
                        &[],
                        |_| {},
                        || false,
                    )
                    .await;
                if let Err(err) = probe {
                    println!("\n--- [SKIP CANDIDATE {model_id}] unavailable on account: {err} ---");
                    continue;
                }
            }

            println!("\n--- [TRACK B] UNIFIED ARCHITECTURE ({model_id} + AppCatalog hotwords + PhoneticLexicon + Case-Insensitive Rules + TruthLock Synergy) ---");
            let mut pass = 0usize;
            let mut times = Vec::new();
            for c in CASES {
                let mut hw = base_vocab.clone();
                for r in rules.iter().filter(|r| r.enabled) {
                    if !hw.iter().any(|x| x.eq_ignore_ascii_case(&r.replacement)) {
                        hw.push(r.replacement.clone());
                    }
                }
                for term in stype_lexicon::host_domain_hotwords_for_app(Some(c.app), None) {
                    if !hw.iter().any(|x| x.eq_ignore_ascii_case(term)) {
                        hw.push((*term).to_string());
                    }
                }
                let (pre_lex, _) = stype_lexicon::apply_phonetic_lexicon_pass(c.raw, &hw);
                let pre_ruled = crate::correction::apply_correction_rules(&pre_lex, &rules);

                let t0 = std::time::Instant::now();
                let first_ms_cell = std::sync::atomic::AtomicU64::new(0);
                let res = provider
                    .polish_streaming(
                        &pre_ruled,
                        PolishMode::Light,
                        &hw,
                        crate::polish::prompts::fast_light_rectify_system_prompt(),
                        &langs,
                        ChineseScriptPreference::Simplified,
                        OutputLanguagePreference::Auto,
                        Some(c.app),
                        &[],
                        |_| {
                            let _ = first_ms_cell.compare_exchange(
                                0,
                                (t0.elapsed().as_millis() as u64).max(1),
                                std::sync::atomic::Ordering::SeqCst,
                                std::sync::atomic::Ordering::SeqCst,
                            );
                        },
                        || false,
                    )
                    .await;
                let first_ms = first_ms_cell.load(std::sync::atomic::Ordering::SeqCst);
                let total = t0.elapsed().as_millis() as u64;
                match res {
                    Ok(streamed) => {
                        let mut final_out = crate::correction::apply_correction_rules(&streamed, &rules);
                        let audit = stype_intent::audit_truth_lock_and_diff(c.raw, &final_out, &[], false);
                        if audit.status == stype_domain::TruthLockSummaryStatus::Warning {
                            final_out = pre_ruled.clone();
                        }
                        times.push((first_ms, total));
                        let ok = c.groups.iter().all(|g| g.iter().any(|needle| final_out.contains(needle)))
                            && c.forbid.iter().all(|bad| !final_out.contains(bad));
                        if ok {
                            pass += 1;
                        }
                        println!(
                            "[{}] {:18} ttft={:4}ms total={:4}ms truth={:?} -> {}",
                            if ok { "PASS" } else { "FAIL" },
                            c.id,
                            first_ms,
                            total,
                            audit.status,
                            final_out
                        );
                    }
                    Err(e) => println!("[ERR ] {:18} -> {e}", c.id),
                }
            }
            times.sort_by_key(|x| x.1);
            let p50 = times.get(times.len() / 2).copied().unwrap_or((0, 0));
            let p95 = times
                .get((times.len() * 95 / 100).min(times.len().saturating_sub(1)))
                .copied()
                .unwrap_or((0, 0));
            println!(
                "UNIFIED SUMMARY ({model_id}): {}/{} ({:.1}%) | P50 ttft={}ms total={}ms | P95 ttft={}ms total={}ms",
                pass,
                CASES.len(),
                pass as f64 * 100.0 / CASES.len() as f64,
                p50.0,
                p50.1,
                p95.0,
                p95.1
            );
        }
    });
    0
}
