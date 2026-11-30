use super::*;

#[tauri::command]
pub fn get_credentials() -> CredentialsStatus {
    let snap = CredentialsVault::snapshot();
    let active_asr_provider = CredentialsVault::get_active_asr();
    let active_llm_provider = CredentialsVault::get_active_llm();
    let volcengine_configured = volcengine_configured(&snap);
    let asr_configured = asr_configured_for_provider(&active_asr_provider, &snap);
    let llm_configured = llm_configured_for_provider(&active_llm_provider, &snap);
    let asr_auth_mode = volcengine_asr_auth_mode(&snap).to_string();
    let asr_resource_id = snap.volcengine_resource_id.clone();
    CredentialsStatus {
        active_asr_provider,
        active_llm_provider,
        asr_configured,
        llm_configured,
        asr_auth_mode,
        asr_resource_id,
        volcengine_configured,
        ark_configured: llm_configured,
    }
}

#[tauri::command]
pub fn get_stype_doctor_status(coord: CoordinatorState<'_>) -> StypeDoctorStatus {
    let credentials = get_credentials();
    let (active_llm_provider, default_llm_model) = current_llm_provider_model();
    let microphone = permissions::check_microphone();
    let accessibility = permissions::check_accessibility();
    let hotkey = coord.hotkey_status();
    let history = coord.history().list();
    let vocab = coord.vocab().list();
    let latest = history
        .as_ref()
        .ok()
        .and_then(|items| items.iter().max_by_key(|session| &session.created_at));
    let latest_error = latest
        .and_then(|session| session.error_code.as_deref())
        .unwrap_or("");
    let latest_error_kind = classify_stype_doctor_error(latest_error);

    let history_check = match &history {
        Ok(items) => doctor_check(
            "historySave",
            "History 保存能力",
            StypeDoctorCheckStatus::Ok,
            format!("可读取 {} 条历史记录。", items.len()),
            "继续保留 raw/final/latency 证据链。",
        ),
        Err(error) => doctor_check(
            "historySave",
            "History 保存能力",
            StypeDoctorCheckStatus::Blocked,
            format!("History 读取失败：{error}"),
            "检查本机数据目录权限。",
        ),
    };

    let vocab_check = match &vocab {
        Ok(entries) => {
            let enabled_count = entries.iter().filter(|entry| entry.enabled).count();
            if enabled_count > 0 {
                doctor_check(
                    "personalTerms",
                    "个人词条生效能力",
                    StypeDoctorCheckStatus::Ok,
                    format!("{enabled_count} 个启用词条可用于纠错。"),
                    "继续从 History 把常错词加入词汇表。",
                )
            } else {
                doctor_check(
                    "personalTerms",
                    "个人词条生效能力",
                    StypeDoctorCheckStatus::Warning,
                    "还没有启用的个人词条。".into(),
                    "从 History 的学习入口添加常错词。",
                )
            }
        }
        Err(error) => doctor_check(
            "personalTerms",
            "个人词条生效能力",
            StypeDoctorCheckStatus::Blocked,
            format!("词汇表读取失败：{error}"),
            "检查本机词汇表文件权限。",
        ),
    };

    let asr_connection_status = if !credentials.asr_configured {
        StypeDoctorCheckStatus::Blocked
    } else if latest_error_kind == Some("asr") {
        StypeDoctorCheckStatus::Blocked
    } else if latest.is_some_and(|session| session.error_code.is_none()) {
        StypeDoctorCheckStatus::Ok
    } else {
        StypeDoctorCheckStatus::Unknown
    };
    let asr_connection_detail = match asr_connection_status {
        StypeDoctorCheckStatus::Ok => "最近一次会话没有 ASR 错误。".into(),
        StypeDoctorCheckStatus::Blocked if !credentials.asr_configured => {
            "ASR 尚未配置，无法连接。".into()
        }
        StypeDoctorCheckStatus::Blocked => format!("最近一次 ASR 错误：{latest_error}"),
        _ => "尚未完成本轮真实 ASR 连接验证。".into(),
    };

    let llm_validation = llm_validation_snapshot_for(&active_llm_provider, &default_llm_model);
    let llm_callable_status = stype_doctor_llm_callable_status(
        credentials.llm_configured,
        latest_error_kind,
        llm_validation.as_ref(),
    );
    let llm_callable_detail = match llm_callable_status {
        StypeDoctorCheckStatus::Ok => {
            let checked_at = llm_validation
                .as_ref()
                .map(|snapshot| snapshot.checked_at.as_str())
                .unwrap_or("unknown");
            format!("默认模型 {default_llm_model} 已通过主动验证：{checked_at}。")
        }
        StypeDoctorCheckStatus::Warning if !credentials.llm_configured => {
            "LLM 尚未配置；Raw 输入仍可试用，润色/QA 不可用。".into()
        }
        StypeDoctorCheckStatus::Blocked
            if latest_error_kind != Some("llm")
                && llm_validation.as_ref().is_some_and(|snapshot| !snapshot.ok) =>
        {
            let error_class = llm_validation
                .as_ref()
                .and_then(|snapshot| snapshot.error_class.as_deref())
                .unwrap_or("ValidationFailed");
            format!("默认模型 {default_llm_model} 最近主动验证失败：{error_class}。")
        }
        StypeDoctorCheckStatus::Blocked => format!("最近一次 LLM 错误：{latest_error}"),
        _ => format!(
            "默认模型 {default_llm_model} 尚未主动验证；最近 Raw 输入成功不会被当作模型可调用。"
        ),
    };

    let insertion_check = match latest {
        Some(session)
            if matches!(
                session.insert_status,
                InsertStatus::Inserted | InsertStatus::PasteSent
            ) =>
        {
            doctor_check(
                "targetInsertion",
                "目标应用插入能力",
                StypeDoctorCheckStatus::Ok,
                "最近一次会话已写入目标应用。".into(),
                "继续用 TextEdit 做发版前 smoke。",
            )
        }
        Some(session) if session.insert_status == InsertStatus::CopiedFallback => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Warning,
            "最近一次使用剪贴板兜底。".into(),
            "确认辅助功能权限后重试目标应用插入。",
        ),
        Some(session) if session.insert_status == InsertStatus::Failed => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Blocked,
            "最近一次插入失败。".into(),
            "先用 TextEdit 重测；失败时保留日志。",
        ),
        _ => doctor_check(
            "targetInsertion",
            "目标应用插入能力",
            StypeDoctorCheckStatus::Unknown,
            "尚无可判断的插入记录。".into(),
            "打开 TextEdit 说一句测试文本。",
        ),
    };

    let checks = vec![
        doctor_check(
            "microphone",
            "麦克风权限",
            permission_status_to_doctor(microphone),
            format!("当前状态：{microphone:?}"),
            "在系统设置里允许 Stype 使用麦克风。",
        ),
        doctor_check(
            "accessibility",
            "辅助功能权限",
            permission_status_to_doctor(accessibility),
            format!("当前状态：{accessibility:?}"),
            "打开系统设置并重新勾选 Stype。",
        ),
        doctor_check(
            "asrConfigured",
            "ASR 配置",
            if credentials.asr_configured {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Blocked
            },
            format!("当前 ASR：{}", credentials.active_asr_provider),
            "前往 Settings 填写火山 API Key 或选择本地 ASR。",
        ),
        doctor_check(
            "asrConnection",
            "ASR 连接",
            asr_connection_status,
            asr_connection_detail,
            "用 TextEdit 做一次真实语音输入验证。",
        ),
        doctor_check(
            "llmConfigured",
            "LLM 配置",
            if credentials.llm_configured {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Warning
            },
            format!("当前 LLM：{}", credentials.active_llm_provider),
            "LLM 可缺省，未配置时先用原文输入；需要润色再填 Ark Key。",
        ),
        doctor_check(
            "llmCallable",
            "默认 LLM 模型可调用性",
            llm_callable_status,
            llm_callable_detail,
            "使用 doubao-1-5-lite-32k-250115，或在火山方舟开通当前模型。",
        ),
        doctor_check(
            "hotkey",
            "热键安装状态",
            if hotkey.state == HotkeyStatusState::Installed {
                StypeDoctorCheckStatus::Ok
            } else {
                StypeDoctorCheckStatus::Blocked
            },
            hotkey
                .message
                .unwrap_or_else(|| format!("当前状态：{:?}", hotkey.state)),
            "重启 App；如仍失败，检查辅助功能权限。",
        ),
        insertion_check,
        history_check,
        vocab_check,
    ];
    let ready_for_trial = checks
        .iter()
        .all(|check| check.status != StypeDoctorCheckStatus::Blocked);

    StypeDoctorStatus {
        ready_for_trial,
        generated_at: Utc::now().to_rfc3339(),
        checks,
    }
}

#[tauri::command]
pub async fn get_speed_doctor_snapshot(
    coord: CoordinatorState<'_>,
) -> Result<SpeedDoctorReport, String> {
    Ok(coord.run_speed_doctor(false).await)
}

#[tauri::command]
pub async fn run_speed_doctor_probe(
    coord: CoordinatorState<'_>,
) -> Result<SpeedDoctorReport, String> {
    Ok(coord.run_speed_doctor(true).await)
}

pub(super) fn doctor_check(
    id: &str,
    label: &str,
    status: StypeDoctorCheckStatus,
    detail: String,
    next_action: &str,
) -> StypeDoctorCheck {
    StypeDoctorCheck {
        id: id.into(),
        label: label.into(),
        status,
        detail,
        next_action: next_action.into(),
    }
}

pub(super) fn permission_status_to_doctor(status: PermissionStatus) -> StypeDoctorCheckStatus {
    match status {
        PermissionStatus::Granted | PermissionStatus::NotApplicable => StypeDoctorCheckStatus::Ok,
        PermissionStatus::Denied | PermissionStatus::Restricted => StypeDoctorCheckStatus::Blocked,
        PermissionStatus::NotDetermined => StypeDoctorCheckStatus::Warning,
    }
}

pub(super) fn stype_doctor_llm_callable_status(
    llm_configured: bool,
    latest_error_kind: Option<&str>,
    validation: Option<&ProviderValidationSnapshot>,
) -> StypeDoctorCheckStatus {
    if !llm_configured {
        return StypeDoctorCheckStatus::Warning;
    }
    if latest_error_kind == Some("llm") {
        return StypeDoctorCheckStatus::Blocked;
    }
    if let Some(validation) = validation {
        return if validation.ok {
            StypeDoctorCheckStatus::Ok
        } else {
            StypeDoctorCheckStatus::Blocked
        };
    }
    StypeDoctorCheckStatus::Unknown
}

pub(super) fn current_llm_provider_model() -> (String, String) {
    let provider = CredentialsVault::get_active_llm();
    let snap = CredentialsVault::snapshot();
    let fallback = if provider == CODEX_OAUTH_PROVIDER_ID {
        CODEX_DEFAULT_MODEL
    } else {
        ARK_DEFAULT_LLM_MODEL
    };
    let model = snap
        .ark_model_id
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .unwrap_or(fallback)
        .to_string();
    let normalized = normalize_active_llm_model(&provider, model);
    (provider, normalized)
}

pub(super) fn normalize_active_llm_model(provider: &str, model: String) -> String {
    let trimmed = model.trim();
    if provider == "ark" && trimmed.eq_ignore_ascii_case(ARK_DEFAULT_LLM_MODEL) {
        ARK_DEFAULT_LLM_MODEL.to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn llm_validation_snapshot_for(provider: &str, model: &str) -> Option<ProviderValidationSnapshot> {
    LLM_VALIDATION_CACHE
        .lock()
        .clone()
        .filter(|snapshot| snapshot.provider == provider && snapshot.model == model)
}

pub(super) fn remember_llm_validation(provider: String, model: String, result: &Result<(), String>) {
    let snapshot = ProviderValidationSnapshot {
        provider,
        model,
        ok: result.is_ok(),
        checked_at: Utc::now().to_rfc3339(),
        error_class: result
            .as_ref()
            .err()
            .map(|error| provider_validation_error_class(error).to_string()),
    };
    *LLM_VALIDATION_CACHE.lock() = Some(snapshot);
}

pub(super) fn clear_llm_validation_cache() {
    *LLM_VALIDATION_CACHE.lock() = None;
}

pub(super) fn credential_account_affects_llm_validation(account: CredentialAccount) -> bool {
    matches!(
        account,
        CredentialAccount::ArkApiKey
            | CredentialAccount::ArkModelId
            | CredentialAccount::ArkEndpoint
    )
}

pub(super) fn provider_validation_error_class(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("modelnotopen") {
        "ModelNotOpen"
    } else if lower.contains("providerhttpstatus:401") || lower.contains("http 401") {
        "HTTP_401"
    } else if lower.contains("providerhttpstatus:403") || lower.contains("http 403") {
        "HTTP_403"
    } else if lower.contains("providerhttpstatus:429") || lower.contains("http 429") {
        "HTTP_429"
    } else if lower.contains("llmmodelmissing") {
        "ModelMissing"
    } else if lower.contains("endpoint") {
        "EndpointMissing"
    } else if lower.contains("api key") || lower.contains("authentication") {
        "Authentication"
    } else if lower.contains("timeout") {
        "Timeout"
    } else if lower.contains("network") {
        "Network"
    } else {
        "ValidationFailed"
    }
}

pub(super) fn classify_stype_doctor_error(error: &str) -> Option<&'static str> {
    let lower = error.to_ascii_lowercase();
    if lower.contains("modelnotopen")
        || lower.contains("authentication")
        || lower.contains("llm")
        || lower.contains("ark")
    {
        Some("llm")
    } else if lower.contains("asr")
        || lower.contains("volc")
        || lower.contains("403")
        || lower.contains("4500")
    {
        Some("asr")
    } else {
        None
    }
}

pub(super) fn volcengine_configured(snap: &CredentialsSnapshot) -> bool {
    let resource_ready = snap
        .volcengine_resource_id
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(true);
    resource_ready
        && (configured(&snap.asr_api_key)
            || (configured(&snap.volcengine_app_key) && configured(&snap.volcengine_access_key)))
}

pub(super) fn volcengine_asr_auth_mode(snap: &CredentialsSnapshot) -> &'static str {
    if configured(&snap.asr_api_key) {
        "apiKey"
    } else if configured(&snap.volcengine_app_key) && configured(&snap.volcengine_access_key) {
        "legacy"
    } else {
        "missing"
    }
}

pub(super) fn asr_configured_for_provider(provider: &str, snap: &CredentialsSnapshot) -> bool {
    if matches!(provider, "volcengine" | "morewater") {
        return volcengine_configured(snap);
    }
    if provider == crate::asr::local::PROVIDER_ID || active_foundry_asr_is_supported(provider) {
        // 本地 ASR 不依赖云端凭据。
        return true;
    }
    if provider == crate::asr::bailian::PROVIDER_ID {
        return configured(&snap.asr_api_key);
    }
    configured(&snap.asr_endpoint) && configured(&snap.asr_model)
}

pub(super) fn llm_configured_for_provider(provider: &str, snap: &CredentialsSnapshot) -> bool {
    if provider == CODEX_OAUTH_PROVIDER_ID {
        return CodexOAuthCredentials::load_default().is_ok();
    }
    let endpoint = snap.ark_endpoint.as_deref().unwrap_or_default();
    let endpoint_and_model = configured(&snap.ark_endpoint) && configured(&snap.ark_model_id);
    if endpoint_and_model
        && llm_provider_default_endpoint(provider)
            .map(|default| same_llm_endpoint(endpoint, default))
            .unwrap_or(false)
    {
        return configured(&snap.ark_api_key);
    }
    endpoint_and_model
}

pub(super) fn llm_provider_default_endpoint(provider: &str) -> Option<&'static str> {
    match provider {
        "ark" => Some("https://ark.cn-beijing.volces.com/api/v3"),
        "deepseek" => Some("https://api.deepseek.com/v1"),
        "siliconflow" => Some("https://api.siliconflow.cn/v1"),
        "openai" => Some("https://api.openai.com/v1"),
        // 谷歌 Gemini 原生 API（v1beta）。后端 llm_gemini.rs 会拼成
        // `{baseUrl}/models/{model}:generateContent`，认证用 x-goog-api-key 头。
        "gemini" => Some("https://generativelanguage.googleapis.com/v1beta"),
        "mimo" => Some("https://api.xiaomimimo.com/v1"),
        "cometapi" => Some("https://api.cometapi.com/v1"),
        "openrouterFree" => Some("https://openrouter.ai/api/v1"),
        "alibabaCoding" => Some("https://coding-intl.dashscope.aliyuncs.com/v1"),
        "codingPlanX" => Some("https://api.codingplanx.ai/v1"),
        _ => None,
    }
}

pub(super) fn same_llm_endpoint(a: &str, b: &str) -> bool {
    fn normalize(value: &str) -> &str {
        value
            .trim()
            .trim_end_matches('/')
            .trim_end_matches("/chat/completions")
            .trim_end_matches('/')
    }
    normalize(a).eq_ignore_ascii_case(normalize(b))
}

pub(super) fn configured(field: &Option<String>) -> bool {
    field
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LocalAsrReleasePlan {
    pub(super) qwen: bool,
    pub(super) foundry: bool,
}

pub(super) fn local_asr_release_plan_for_provider(provider: &str) -> LocalAsrReleasePlan {
    LocalAsrReleasePlan {
        qwen: provider != crate::asr::local::PROVIDER_ID,
        foundry: provider != FOUNDRY_LOCAL_PROVIDER_ID,
    }
}

pub(super) async fn release_foundry_runtime_if_inactive(
    runtime: &Arc<FoundryLocalRuntime>,
    release_foundry: bool,
) {
    if release_foundry {
        runtime.request_cancel_prepare();
        if let Err(error) = runtime.release_now().await {
            log::warn!("[foundry-asr] release inactive runtime failed: {error:#}");
        }
    }
}

#[tauri::command]
pub fn set_credential(window: Window, account: String, value: String) -> Result<(), String> {
    ensure_main_window(&window)?;
    let acc = parse_account(&account)?;
    let result = if value.is_empty() {
        CredentialsVault::remove(acc).map_err(|e| e.to_string())
    } else {
        CredentialsVault::set(acc, &value).map_err(|e| e.to_string())
    };
    if result.is_ok() && credential_account_affects_llm_validation(acc) {
        clear_llm_validation_cache();
    }
    result
}

#[tauri::command]
pub async fn set_active_asr_provider(
    coord: CoordinatorState<'_>,
    runtime: State<'_, Arc<FoundryLocalRuntime>>,
    provider: String,
) -> Result<(), String> {
    if provider == FOUNDRY_LOCAL_PROVIDER_ID && !active_foundry_asr_is_supported(&provider) {
        return Err("Foundry Local Whisper is only available on Windows".to_string());
    }
    CredentialsVault::set_active_asr_provider(&provider).map_err(|e| e.to_string())?;
    let release_plan = local_asr_release_plan_for_provider(&provider);
    if provider == crate::asr::local::PROVIDER_ID {
        // 切到本地 ASR → 后台预加载模型，下次按 hotkey 时不必等数秒。
        coord.preload_local_asr_in_background();
    }
    if release_plan.qwen {
        // 切回云端 → 用户已不需要本地引擎，立刻释放 1.2GB+ RAM；不释放的话只会等到
        // schedule_local_asr_release 的下一次 dictation 才触发，而切回云端后根本不会
        // 再走 local 路径，引擎会驻留到进程退出。
        coord.release_local_asr_engine();
    }
    release_foundry_runtime_if_inactive(runtime.inner(), release_plan.foundry).await;
    Ok(())
}

#[tauri::command]
pub fn set_active_llm_provider(provider: String) -> Result<(), String> {
    let result = CredentialsVault::set_active_llm_provider(&provider).map_err(|e| e.to_string());
    if result.is_ok() {
        clear_llm_validation_cache();
    }
    result
}

/// 读出某个账号的实际值（用于设置页预填表单）。
/// 凭据来自系统凭据库；只允许主设置窗口读取 raw secret，避免胶囊 / QA 等辅助窗口默认暴露。
#[tauri::command]
pub fn read_credential(window: Window, account: String) -> Result<Option<String>, String> {
    ensure_main_window(&window)?;
    let acc = parse_account(&account)?;
    CredentialsVault::get(acc).map_err(|e| e.to_string())
}

pub(super) fn ensure_main_window(window: &Window) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("credential access is only allowed from the main window".to_string())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCheckResult {
    ok: bool,
}

#[derive(Serialize)]
pub struct ProviderModelsResult {
    models: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantModelSourceStatus {
    custom_base_url: String,
    api_key_configured: bool,
}

#[tauri::command]
pub async fn validate_provider_credentials(kind: String) -> Result<ProviderCheckResult, String> {
    match kind.as_str() {
        "llm" => {
            let (provider, model) = current_llm_provider_model();
            log::info!("[provider-check] validate llm start provider={provider} model={model}");
            let result = validate_llm_provider().await;
            if let Err(error) = &result {
                log::warn!(
                    "[provider-check] validate llm failed provider={provider} model={model} error_class={}",
                    provider_validation_error_class(error)
                );
            } else {
                log::info!("[provider-check] validate llm ok provider={provider} model={model}");
            }
            remember_llm_validation(provider, model, &result);
            result.map(|()| ProviderCheckResult { ok: true })
        }
        "asr" => {
            let provider = CredentialsVault::get_active_asr();
            log::info!("[provider-check] validate asr start provider={provider}");
            let result = validate_asr_provider().await;
            if let Err(error) = &result {
                log::warn!(
                    "[provider-check] validate asr failed provider={provider} error_class={}",
                    provider_validation_error_class(error)
                );
            } else {
                log::info!("[provider-check] validate asr ok provider={provider}");
            }
            result.map(|()| ProviderCheckResult { ok: true })
        }
        _ => Err(format!("unknown provider kind: {kind}")),
    }
}

#[tauri::command]
pub async fn list_provider_models(kind: String) -> Result<ProviderModelsResult, String> {
    if kind == "asr" && matches!(CredentialsVault::get_active_asr().as_str(), "volcengine" | "morewater") {
        return Ok(ProviderModelsResult {
            models: crate::asr::VolcengineCredentials::known_resource_ids()
                .iter()
                .map(|resource_id| (*resource_id).to_string())
                .collect(),
        });
    }
    if kind == "asr" && CredentialsVault::get_active_asr() == crate::asr::bailian::PROVIDER_ID {
        return Ok(ProviderModelsResult {
            models: vec![crate::asr::bailian::DEFAULT_MODEL.to_string()],
        });
    }
    if kind == "llm" && CredentialsVault::get_active_llm() == CODEX_OAUTH_PROVIDER_ID {
        return Ok(ProviderModelsResult {
            models: vec![
                CODEX_DEFAULT_MODEL.to_string(),
                "gpt-5.3-codex".to_string(),
                "gpt-5.4".to_string(),
                "gpt-5.5".to_string(),
            ],
        });
    }
    let config = read_openai_provider_config(&kind)?;
    fetch_provider_models(&config)
        .await
        .map(|models| ProviderModelsResult { models })
}

#[tauri::command]
pub fn assistant_get_model_source_status(
    coord: CoordinatorState<'_>,
) -> Result<AssistantModelSourceStatus, String> {
    let prefs = coord.prefs().get();
    let api_key_configured = CredentialsVault::get(CredentialAccount::AssistantApiKey)
        .map_err(|e| e.to_string())?
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    Ok(AssistantModelSourceStatus {
        custom_base_url: prefs.assistant_custom_base_url,
        api_key_configured,
    })
}

#[tauri::command]
pub async fn assistant_list_models(
    coord: CoordinatorState<'_>,
) -> Result<ProviderModelsResult, String> {
    let prefs = coord.prefs().get();
    let custom_base_url = prefs.assistant_custom_base_url.trim().to_string();
    if custom_base_url.is_empty() {
        return list_provider_models("llm".to_string()).await;
    }
    let api_key = CredentialsVault::get(CredentialAccount::AssistantApiKey)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if api_key.trim().is_empty() {
        return Err("助手 API Key 为空".to_string());
    }
    fetch_provider_models(&ProviderConfig {
        base_url: custom_base_url,
        api_key,
    })
    .await
    .map(|models| ProviderModelsResult { models })
}

pub(super) struct ProviderConfig {
    pub(super) base_url: String,
    pub(super) api_key: String,
}

pub(super) fn read_openai_provider_config(kind: &str) -> Result<ProviderConfig, String> {
    let (api_key_account, endpoint_account, api_key_required) = match kind {
        "llm" => (
            CredentialAccount::ArkApiKey,
            CredentialAccount::ArkEndpoint,
            false,
        ),
        "asr" => (
            CredentialAccount::AsrApiKey,
            CredentialAccount::AsrEndpoint,
            true,
        ),
        _ => return Err(format!("unknown provider kind: {kind}")),
    };
    let api_key = CredentialsVault::get(api_key_account)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let base_url = CredentialsVault::get(endpoint_account)
        .map_err(|e| e.to_string())?
        .or_else(|| {
            if kind == "llm" {
                llm_provider_default_endpoint(&CredentialsVault::get_active_llm())
                    .map(str::to_string)
            } else {
                None
            }
        })
        .unwrap_or_default();
    if api_key_required && api_key.trim().is_empty() {
        return Err("API Key 为空".to_string());
    }
    if base_url.trim().is_empty() {
        return Err("Endpoint 为空".to_string());
    }
    Ok(ProviderConfig { base_url, api_key })
}

pub(super) async fn validate_llm_provider() -> Result<(), String> {
    let llm_thinking_enabled = PreferencesStore::new()
        .map_err(|e| e.to_string())?
        .get()
        .llm_thinking_enabled;
    if CredentialsVault::get_active_llm() == CODEX_OAUTH_PROVIDER_ID {
        let model = CredentialsVault::get(CredentialAccount::ArkModelId)
            .map_err(|e| e.to_string())?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| CODEX_DEFAULT_MODEL.to_string());
        let model = normalize_active_llm_model(CODEX_OAUTH_PROVIDER_ID, model);
        let provider = CodexOAuthLLMProvider::new(
            CodexOAuthConfig::new(model).with_thinking_enabled(llm_thinking_enabled),
        );
        return provider
            .polish(
                "验证连接",
                PolishMode::Raw,
                &[],
                "",
                &[],
                ChineseScriptPreference::Auto,
                OutputLanguagePreference::Auto,
                None,
                &[],
            )
            .await
            .map(|_| ())
            .map_err(llm_validation_error_message);
    }

    let config = read_openai_provider_config("llm")?;
    let active_llm = CredentialsVault::get_active_llm();
    let model = CredentialsVault::get(CredentialAccount::ArkModelId)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "llmModelMissing".to_string())?;
    let model = normalize_active_llm_model(&active_llm, model);
    let provider = OpenAICompatibleLLMProvider::new(
        OpenAICompatibleConfig::new(
            active_llm.clone(),
            active_llm,
            config.base_url,
            config.api_key,
            model,
        )
        .with_thinking_enabled(llm_thinking_enabled),
    );
    provider
        .polish(
            "验证连接",
            PolishMode::Raw,
            &[],
            "",
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            None,
            &[],
        )
        .await
        .map(|_| ())
        .map_err(llm_validation_error_message)
}

pub(super) fn llm_validation_error_message(error: LLMError) -> String {
    match error {
        LLMError::InvalidResponse { body, .. }
            if body.to_ascii_lowercase().contains("modelnotopen") =>
        {
            "llmModelNotOpen".to_string()
        }
        LLMError::InvalidResponse { status, .. } => {
            format!("providerHttpStatus:{status}")
        }
        other => other.to_string(),
    }
}

pub(super) async fn validate_asr_provider() -> Result<(), String> {
    let active_asr = CredentialsVault::get_active_asr();
    match asr_validation_route(&active_asr) {
        AsrValidationRoute::Keyless => return Ok(()),
        AsrValidationRoute::Volcengine => return validate_volcengine_asr_provider().await,
        AsrValidationRoute::Bailian => return validate_bailian_asr_provider().await,
        AsrValidationRoute::OpenAiCompatible => {}
    }

    let config = read_openai_provider_config("asr")?;
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "asrModelMissing".to_string())?;
    validate_asr_transcription(&config, model.trim()).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AsrValidationRoute {
    Keyless,
    Volcengine,
    Bailian,
    OpenAiCompatible,
}

pub(super) fn asr_validation_route(provider: &str) -> AsrValidationRoute {
    if active_asr_is_keyless_for_validation(provider) {
        AsrValidationRoute::Keyless
    } else if matches!(provider, "volcengine" | "morewater") {
        AsrValidationRoute::Volcengine
    } else if provider == crate::asr::bailian::PROVIDER_ID {
        AsrValidationRoute::Bailian
    } else {
        AsrValidationRoute::OpenAiCompatible
    }
}

pub(super) fn validate_volcengine_asr_credentials_shape(
    credentials: &crate::asr::VolcengineCredentials,
) -> Result<(), String> {
    let looks_like_ark_key = [
        credentials.api_key.as_str(),
        credentials.app_id.as_str(),
        credentials.access_token.as_str(),
    ]
    .iter()
    .any(|value| value.trim().to_ascii_lowercase().starts_with("ark-"));
    if looks_like_ark_key {
        return Err("volcengineAsrKeyLooksLikeArk".to_string());
    }
    Ok(())
}

pub(super) fn volcengine_asr_validation_error_message(error: crate::asr::VolcengineASRError) -> String {
    let message = error.to_string();
    if message.contains("HTTP 401") {
        "volcengineAsrUnauthorized".to_string()
    } else {
        message
    }
}

pub(super) async fn validate_volcengine_asr_provider() -> Result<(), String> {
    let snap = CredentialsVault::snapshot();
    let credentials = crate::asr::VolcengineCredentials {
        endpoint: snap.asr_endpoint.unwrap_or_default(),
        api_key: snap.asr_api_key.unwrap_or_default(),
        app_id: snap.volcengine_app_key.unwrap_or_default(),
        access_token: snap.volcengine_access_key.unwrap_or_default(),
        resource_id: snap.volcengine_resource_id.unwrap_or_else(|| {
            crate::asr::VolcengineCredentials::default_resource_id().to_string()
        }),
    };
    if !credentials.is_configured() {
        return Err("API Key 为空".to_string());
    }
    validate_volcengine_asr_credentials_shape(&credentials)?;
    let asr = Arc::new(crate::asr::VolcengineStreamingASR::new(
        credentials,
        Vec::new(),
    ));
    let result = asr
        .open_session()
        .await
        .map_err(volcengine_asr_validation_error_message);
    asr.cancel();
    result
}

pub(super) async fn validate_bailian_asr_provider() -> Result<(), String> {
    let api_key = CredentialsVault::get(CredentialAccount::AsrApiKey)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if api_key.trim().is_empty() {
        return Err("API Key 为空".to_string());
    }
    let endpoint = CredentialsVault::get(CredentialAccount::AsrEndpoint)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_ENDPOINT.to_string());
    let model = CredentialsVault::get(CredentialAccount::AsrModel)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::asr::bailian::DEFAULT_MODEL.to_string());
    let vocabulary_id = CredentialsVault::get(CredentialAccount::AsrVocabularyId)
        .map_err(|e| e.to_string())?
        .filter(|s| !s.trim().is_empty());
    let asr = std::sync::Arc::new(crate::asr::BailianRealtimeASR::new(
        crate::asr::BailianCredentials {
            api_key,
            endpoint,
            model,
            vocabulary_id,
        },
    ));
    asr.open_session().await.map_err(|e| e.to_string())?;
    crate::asr::AudioConsumer::consume_pcm_chunk(
        &*asr,
        &vec![0u8; crate::asr::bailian::TARGET_AUDIO_CHUNK_BYTES],
    );
    asr.send_last_frame().await.map_err(|e| e.to_string())?;
    asr.await_final_result()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub(super) fn active_asr_is_keyless_for_validation(provider: &str) -> bool {
    provider == crate::asr::local::PROVIDER_ID || active_foundry_asr_is_supported(provider)
}

pub(super) fn active_foundry_asr_is_supported(provider: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        provider == FOUNDRY_LOCAL_PROVIDER_ID
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = provider;
        false
    }
}

pub(super) async fn validate_asr_transcription(config: &ProviderConfig, model: &str) -> Result<(), String> {
    const MAX_ASR_VALIDATE_BODY_BYTES: usize = 1024 * 1024;
    let url = asr_transcriptions_url(&config.base_url)?;
    let wav = encode_wav_16k_mono_silence(250);
    let wav_part = reqwest::multipart::Part::bytes(wav)
        .file_name("openless-asr-check.wav")
        .mime_str("audio/wav")
        .map_err(|e| format!("请求体构建失败: {e}"))?;
    let form = reqwest::multipart::Form::new()
        .part("file", wav_part)
        .text("model", model.to_string());
    let client = shared_http_client(&url, 20);
    let response = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", config.api_key))
        .multipart(form)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "providerRequestTimeout".to_string()
            } else {
                "providerNetworkError".to_string()
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("providerHttpStatus:{}", status.as_u16()));
    }
    if let Some(len) = response.content_length() {
        if len as usize > MAX_ASR_VALIDATE_BODY_BYTES {
            return Err("providerResponseTooLarge".to_string());
        }
    }
    use futures_util::StreamExt;
    let mut body = Vec::<u8>::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "providerReadResponseFailed".to_string())?;
        if body.len().saturating_add(chunk.len()) > MAX_ASR_VALIDATE_BODY_BYTES {
            return Err("providerResponseTooLarge".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value = serde_json::from_slice(&body).map_err(|_| "asrInvalidJson".to_string())?;
    if !json.is_object() || json.get("text").is_none() {
        return Err("asrMissingTextField".to_string());
    }
    Ok(())
}

pub(super) fn asr_transcriptions_url(base_url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(base_url.trim()).map_err(|_| "endpointInvalid".to_string())?;
    let host = parsed.host_str().unwrap_or_default();
    let localhost = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
    if parsed.scheme() != "https" && !localhost {
        return Err("endpointMustUseHttps".to_string());
    }

    // Work on the URL path only so we don't corrupt query parameters.
    let mut url = parsed.clone();
    let path = parsed.path().trim_end_matches('/');
    let next_path = if path.ends_with("/audio/transcriptions") {
        path.to_string()
    } else if path.ends_with("/audio") {
        format!("{path}/transcriptions")
    } else if let Some(prefix) = path.strip_suffix("/chat/completions") {
        format!("{prefix}/audio/transcriptions")
    } else {
        format!("{path}/audio/transcriptions")
    };
    url.set_path(&next_path);
    Ok(url.to_string())
}

pub(super) fn encode_wav_16k_mono_silence(duration_ms: u32) -> Vec<u8> {
    let sample_rate: u32 = 16_000;
    let num_channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let samples = (sample_rate as usize * duration_ms as usize) / 1000;
    let pcm_len = samples * bytes_per_sample;
    let data_size = pcm_len as u32;
    let byte_rate = sample_rate * num_channels as u32 * bits_per_sample as u32 / 8;
    let block_align = num_channels * bits_per_sample / 8;
    let chunk_size = 36 + data_size;

    let mut wav = Vec::with_capacity(44 + pcm_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&chunk_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&num_channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    wav.resize(44 + pcm_len, 0);
    wav
}

pub(super) async fn fetch_provider_models(config: &ProviderConfig) -> Result<Vec<String>, String> {
    let url = models_url(&config.base_url);
    let is_gemini = is_gemini_base_url(&config.base_url);
    log::info!("[provider-check] GET {url} (gemini={is_gemini})");
    let client = shared_http_client(&config.base_url, 15);
    let mut request = client.get(&url);
    if !config.api_key.trim().is_empty() {
        // 谷歌原生 generativelanguage.googleapis.com 不识别 Bearer Authorization,
        // 必须用 x-goog-api-key 头。其它 OpenAI 兼容 provider 仍走 Bearer。
        if is_gemini {
            request = request.header("x-goog-api-key", config.api_key.as_str());
        } else {
            request = request.header("Authorization", format!("Bearer {}", config.api_key));
        }
    }
    let response = request.send().await.map_err(|e| {
        if e.is_timeout() {
            "请求超时".to_string()
        } else {
            format!("网络错误: {e}")
        }
    })?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("读取响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("providerHttpStatus:{}", status.as_u16()));
    }
    if is_gemini {
        parse_gemini_model_ids(&body)
    } else {
        parse_model_ids(&body)
    }
}

pub(super) fn is_gemini_base_url(base_url: &str) -> bool {
    base_url.contains("generativelanguage.googleapis.com")
}

pub(super) fn models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/models") {
        return trimmed.to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/chat/completions") {
        return format!("{prefix}/models");
    }
    format!("{trimmed}/models")
}

pub(super) fn parse_model_ids(body: &str) -> Result<Vec<String>, String> {
    let json: Value =
        serde_json::from_str(body).map_err(|e| format!("模型列表不是有效 JSON: {e}"))?;
    let data = json
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "模型列表缺少 data 数组".to_string())?;
    let mut models = data
        .iter()
        .filter(|item| model_list_item_is_available(item))
        .filter_map(|item| item.get("id").and_then(|id| id.as_str()))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    models.sort();
    models.dedup();
    Ok(models)
}

pub(super) fn model_list_item_is_available(item: &Value) -> bool {
    let unavailable = ["shutdown", "offline", "disabled", "deleted"];
    ["status", "model_status", "state"]
        .iter()
        .filter_map(|key| item.get(*key).and_then(|value| value.as_str()))
        .map(|status| status.trim().to_ascii_lowercase())
        .all(|status| !unavailable.contains(&status.as_str()))
}

/// 谷歌 v1beta/models 响应形状：`{models: [{name: "models/gemini-2.5-flash",
/// supportedGenerationMethods: ["generateContent", ...], ...}, ...]}`。
/// 与 OpenAI `{data: [{id: "..."}]}` 不兼容，所以单独解析；name 字段去掉
/// "models/" 前缀后即是 ProviderTools「拉取模型」按钮可直接写入 ark.model_id
/// 的字符串。
///
/// 过滤：只保留声明支持 `generateContent` 的模型——Google 的 model list 同时
/// 暴露 embedding (`gemini-embedding-2`)、TTS、image 等不支持
/// generateContent 的家族；用户选中那种 ID 后 polish 必失败（PR #398 pr_agent
/// 漏洞反馈）。`supportedGenerationMethods` 字段缺失时保守保留——某些 preview
/// 模型可能未暴露这个字段，宁误显示也不要把新模型挡在外面。
pub(super) fn parse_gemini_model_ids(body: &str) -> Result<Vec<String>, String> {
    let json: Value =
        serde_json::from_str(body).map_err(|e| format!("模型列表不是有效 JSON: {e}"))?;
    let models = json
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Gemini 模型列表缺少 models 数组".to_string())?;
    let mut ids = models
        .iter()
        .filter(|item| {
            match item
                .get("supportedGenerationMethods")
                .and_then(|v| v.as_array())
            {
                Some(methods) => methods
                    .iter()
                    .any(|m| m.as_str() == Some("generateContent")),
                None => true, // 字段缺失：保守包含
            }
        })
        .filter_map(|item| item.get("name").and_then(|n| n.as_str()))
        .map(|name| {
            name.strip_prefix("models/")
                .unwrap_or(name)
                .trim()
                .to_string()
        })
        .filter(|id| !id.is_empty())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub(super) fn parse_account(s: &str) -> Result<CredentialAccount, String> {
    match s {
        "volcengine.app_key" => Ok(CredentialAccount::VolcengineAppKey),
        "volcengine.access_key" => Ok(CredentialAccount::VolcengineAccessKey),
        "volcengine.resource_id" => Ok(CredentialAccount::VolcengineResourceId),
        "ark.api_key" => Ok(CredentialAccount::ArkApiKey),
        "assistant.api_key" => Ok(CredentialAccount::AssistantApiKey),
        "ark.model_id" => Ok(CredentialAccount::ArkModelId),
        "ark.endpoint" => Ok(CredentialAccount::ArkEndpoint),
        "asr.api_key" => Ok(CredentialAccount::AsrApiKey),
        "asr.endpoint" => Ok(CredentialAccount::AsrEndpoint),
        "asr.model" => Ok(CredentialAccount::AsrModel),
        "asr.vocabulary_id" => Ok(CredentialAccount::AsrVocabularyId),
        _ => Err(format!("unknown account: {s}")),
    }
}
