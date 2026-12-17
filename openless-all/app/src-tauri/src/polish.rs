//! OpenAI-compatible chat completions client + polish prompts.
//!
//! 提示词在 `prompts` 模块中维护：使用 `# 角色 / # 任务 / # 通用规则 / # 输出 / # 示例`
//! 段落式结构，每个 mode 有独立的 1-shot 示例。重写背景见 issue #47。

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use thiserror::Error;

use crate::types::{ChineseScriptPreference, OutputLanguagePreference, PolishMode, QaChatMessage};

const DEFAULT_TEMPERATURE: f32 = 0.3;
const FAST_RECTIFY_TEMPERATURE: f32 = 0.1;
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 30;
/// 动态尾部上下文分隔锚点：保证静态角色指令与热词块始终固定在 Byte 0 命中前缀 KV-Cache，
/// 而动态变化的输入框紧邻前文参考统一追加在 `system_prompt` 最末尾。
pub const DYNAMIC_PROMPT_TAIL_MARKER: &str = "\n\n<!--DYNAMIC_TAIL-->\n";
pub const CODEX_OAUTH_PROVIDER_ID: &str = "codex_oauth";
pub const CODEX_DEFAULT_BASE_URL: &str = "https://chatgpt.com/backend-api";
pub const CODEX_DEFAULT_MODEL: &str = "gpt-5.3-codex-spark";
const CODEX_MIN_TOKEN_TTL_SECS: u64 = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LlmTokenUsageSample {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_prompt_tokens: u64,
}

fn recorded_llm_usages() -> &'static parking_lot::Mutex<Vec<LlmTokenUsageSample>> {
    static STORE: std::sync::OnceLock<parking_lot::Mutex<Vec<LlmTokenUsageSample>>> =
        std::sync::OnceLock::new();
    STORE.get_or_init(|| parking_lot::Mutex::new(Vec::new()))
}

fn push_llm_usage_from_json(json: &Value) {
    let Some(usage) = json.get("usage") else {
        return;
    };
    let prompt_tokens = usage
        .get("prompt_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let completion_tokens = usage
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached_prompt_tokens = usage
        .pointer("/prompt_tokens_details/cached_tokens")
        .and_then(Value::as_u64)
        .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    if prompt_tokens == 0 && completion_tokens == 0 && cached_prompt_tokens == 0 {
        return;
    }
    let mut guard = recorded_llm_usages().lock();
    if guard.len() >= 32 {
        guard.remove(0);
    }
    guard.push(LlmTokenUsageSample {
        prompt_tokens,
        completion_tokens,
        cached_prompt_tokens,
    });
}

pub fn drain_recorded_llm_usage_samples() -> Vec<LlmTokenUsageSample> {
    std::mem::take(&mut *recorded_llm_usages().lock())
}

fn supports_stream_include_usage(config: &OpenAICompatibleConfig) -> bool {
    let p = config.provider_id.trim().to_ascii_lowercase();
    matches!(
        p.as_str(),
        "ark" | "openai" | "deepseek" | "bailian" | "dashscope" | "groq" | "moonshot" | "siliconflow"
    )
}

#[derive(Clone, Debug)]
pub struct OpenAICompatibleConfig {
    pub provider_id: String,
    pub display_name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub extra_headers: HashMap<String, String>,
    pub temperature: f32,
    pub request_timeout_secs: u64,
    /// true = 让支持的 OpenAI-compatible provider 启用推理 / 思考；
    /// false = 按渠道级官方参数关闭或压低思考。不做模型白名单判断，
    /// 具体模型兼容性交给 provider 处理。
    pub thinking_enabled: bool,
}

impl OpenAICompatibleConfig {
    pub fn new(
        provider_id: impl Into<String>,
        display_name: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            provider_id: provider_id.into(),
            display_name: display_name.into(),
            base_url: base_url.into(),
            api_key: api_key.into(),
            model: model.into(),
            extra_headers: HashMap::new(),
            temperature: DEFAULT_TEMPERATURE,
            request_timeout_secs: DEFAULT_REQUEST_TIMEOUT_SECS,
            thinking_enabled: false,
        }
    }

    pub fn with_thinking_enabled(mut self, enabled: bool) -> Self {
        self.thinking_enabled = enabled;
        self
    }
}

#[derive(Debug, Error)]
pub enum LLMError {
    #[error("network error: {0}")]
    Network(String),
    #[error("timeout")]
    Timeout,
    #[error("invalid response: status {status}, body: {body}")]
    InvalidResponse { status: u16, body: String },
    #[error("parse error: {0}")]
    ParseError(String),
    #[error("codex oauth credentials unavailable: {0}")]
    CodexAuth(String),
}

pub enum ActiveLLMProvider {
    OpenAI(OpenAICompatibleLLMProvider),
    Codex(CodexOAuthLLMProvider),
}

impl ActiveLLMProvider {
    /// v1 流式润色只在 OpenAI-compatible 走通；Codex 走 Responses API，shape 与
    /// chat completions SSE 不同，留给 v2。Gemini 在 coordinator.rs 路径上自己分流，
    /// 不进 ActiveLLMProvider 枚举。
    pub fn supports_streaming_polish(&self) -> bool {
        matches!(self, Self::OpenAI(_))
    }

    pub async fn polish_streaming<F, C>(
        &self,
        raw_text: &str,
        mode: PolishMode,
        hotwords: &[String],
        style_system_prompt: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        prior_turns: &[(String, String)],
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .polish_streaming(
                        raw_text,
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
            }
            Self::Codex(_) => Err(LLMError::Network(
                "streaming polish not implemented for codex provider (v1)".into(),
            )),
        }
    }

    pub async fn polish(
        &self,
        raw_text: &str,
        mode: PolishMode,
        hotwords: &[String],
        style_system_prompt: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        prior_turns: &[(String, String)],
    ) -> Result<String, LLMError> {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .polish(
                        raw_text,
                        mode,
                        hotwords,
                        style_system_prompt,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                        prior_turns,
                    )
                    .await
            }
            Self::Codex(provider) => {
                provider
                    .polish(
                        raw_text,
                        mode,
                        hotwords,
                        style_system_prompt,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                        prior_turns,
                    )
                    .await
            }
        }
    }

    pub async fn translate_to(
        &self,
        raw_text: &str,
        target_language: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
    ) -> Result<String, LLMError> {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .translate_to(
                        raw_text,
                        target_language,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                    )
                    .await
            }
            Self::Codex(provider) => {
                provider
                    .translate_to(
                        raw_text,
                        target_language,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                    )
                    .await
            }
        }
    }

    pub async fn execute_ai_command(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
    ) -> Result<String, LLMError> {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .execute_ai_command(
                        instruction,
                        selected_text,
                        clipboard_reference,
                        hotwords,
                        chinese_script_preference,
                    )
                    .await
            }
            Self::Codex(provider) => {
                provider
                    .execute_ai_command(
                        instruction,
                        selected_text,
                        clipboard_reference,
                        hotwords,
                        chinese_script_preference,
                    )
                    .await
            }
        }
    }

    pub async fn execute_ai_command_streaming<F, C>(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .execute_ai_command_streaming(
                        instruction,
                        selected_text,
                        clipboard_reference,
                        hotwords,
                        chinese_script_preference,
                        on_delta,
                        should_cancel,
                    )
                    .await
            }
            Self::Codex(provider) => {
                provider
                    .execute_ai_command_streaming(
                        instruction,
                        selected_text,
                        clipboard_reference,
                        hotwords,
                        chinese_script_preference,
                        on_delta,
                        should_cancel,
                    )
                    .await
            }
        }
    }

    pub async fn answer_chat_streaming<F, C>(
        &self,
        messages: &[QaChatMessage],
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        match self {
            Self::OpenAI(provider) => {
                provider
                    .answer_chat_streaming(
                        messages,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                        on_delta,
                        should_cancel,
                    )
                    .await
            }
            Self::Codex(provider) => {
                provider
                    .answer_chat_streaming(
                        messages,
                        working_languages,
                        chinese_script_preference,
                        output_language_preference,
                        front_app,
                        on_delta,
                        should_cancel,
                    )
                    .await
            }
        }
    }

    pub async fn prewarm_connection(&self) {
        if let Self::OpenAI(provider) = self {
            provider.prewarm_connection().await;
        }
    }
}

pub struct OpenAICompatibleLLMProvider {
    config: OpenAICompatibleConfig,
    client: reqwest::Client,
    bound_interface: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PolishSystemPromptAssembly {
    pub context_premise: String,
    pub hotword_block: String,
    pub history_instruction: String,
    pub effective_system_prompt: String,
    pub includes_context_premise: bool,
    pub includes_hotword_block: bool,
    pub includes_history_instruction: bool,
}

impl OpenAICompatibleLLMProvider {
    pub fn new(config: OpenAICompatibleConfig) -> Self {
        let (client, bound_interface) =
            shared_http_client_with_meta(&config.base_url, config.request_timeout_secs);
        Self {
            config,
            client,
            bound_interface,
        }
    }

    /// 说话录音期间异步零 Token 预热 HTTP/2 + TLS 1.3 连接池：
    /// 用户松手时已完成 DNS + TCP + TLS 握手，直接以 ~80ms 纯 RTT 发送流式纠偏请求。
    pub async fn prewarm_connection(&self) {
        static LAST_PREWARM: std::sync::OnceLock<
            parking_lot::Mutex<std::collections::HashMap<String, std::time::Instant>>,
        > = std::sync::OnceLock::new();
        let url = chat_completions_url(&self.config.base_url);
        let map = LAST_PREWARM.get_or_init(|| parking_lot::Mutex::new(std::collections::HashMap::new()));
        {
            let mut guard = map.lock();
            if let Some(prev) = guard.get(&url) {
                if prev.elapsed() < Duration::from_secs(22) {
                    return;
                }
            }
            guard.insert(url.clone(), std::time::Instant::now());
        }
        let started = std::time::Instant::now();
        match self
            .client
            .head(&url)
            .timeout(Duration::from_millis(1_800))
            .send()
            .await
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                drop(resp);
                log::info!(
                    "[llm-warm] pre-warmed HTTP/2 TLS pool ({}) in {}ms (status={code}, nic={:?})",
                    self.config.provider_id,
                    started.elapsed().as_millis(),
                    self.bound_interface
                );
            }
            Err(err) => {
                if self.bound_interface.is_some() {
                    crate::types::note_macos_physical_direct_failure();
                }
                map.lock().remove(&url);
                log::debug!("[llm-warm] pre-warm skipped/failed: {err}");
            }
        }
    }

    pub async fn polish(
        &self,
        raw_text: &str,
        mode: PolishMode,
        hotwords: &[String],
        style_system_prompt: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        prior_turns: &[(String, String)],
    ) -> Result<String, LLMError> {
        let (system_prompt, user_prompt) = compose_polish_prompts(
            raw_text,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            !prior_turns.is_empty(),
        );
        log::info!(
            "[style-pack] llm polish assembled provider={} ({}) model={} mode={:?} base_prompt_chars={} effective_prompt_chars={} hotwords={} front_app={} prior_turns={}",
            self.config.provider_id,
            self.config.display_name,
            self.config.model,
            mode,
            style_system_prompt.chars().count(),
            system_prompt.chars().count(),
            hotwords.len(),
            front_app.is_some(),
            prior_turns.len()
        );
        if prior_turns.is_empty() {
            self.chat_completion(&system_prompt, &user_prompt).await
        } else {
            self.chat_completion_with_polish_history(&system_prompt, prior_turns, &user_prompt)
                .await
        }
    }

    /// 润色路径的**流式**变体。Prompts 与 `polish()` 完全同源（共用 `compose_polish_prompts`
    /// + `build_polish_history_messages`），只是 body 开 `stream: true`，SSE 一帧一帧
    /// 喂给 `on_delta`。最终返回拼好的完整字符串供调用方写 history / 记词条命中。
    /// `should_cancel` 让上层在用户取消时立即 break SSE 读循环，避免烧 LLM quota。
    pub async fn polish_streaming<F, C>(
        &self,
        raw_text: &str,
        mode: PolishMode,
        hotwords: &[String],
        style_system_prompt: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        prior_turns: &[(String, String)],
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let (system_prompt, user_prompt) = compose_polish_prompts(
            raw_text,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            !prior_turns.is_empty(),
        );
        let messages = build_polish_history_messages(&system_prompt, prior_turns, &user_prompt);
        log::info!(
            "[llm] polish_streaming provider={} model={} prior_turns={} raw_chars={}",
            self.config.provider_id,
            self.config.model,
            prior_turns.len(),
            raw_text.chars().count()
        );
        self.chat_completion_messages_streaming(messages, on_delta, should_cancel)
            .await
    }

    /// 多轮划词追问，**流式**返回。`messages` 包含历史对话（user/assistant 交替），
    /// 最后一条必须是新一轮的 user 提问。第一条 user 消息里如果有选区，调用方应在
    /// content 里就把选区原文注入。`on_delta` 在每个 SSE chunk 到达时被调；最终返回
    /// 拼好的完整字符串（用于写入 messages 历史）。详见 issue #118 v2。
    pub async fn answer_chat_streaming<F, C>(
        &self,
        messages: &[QaChatMessage],
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let system_prompt = compose_qa_system_prompt(
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
        );
        self.chat_completion_history_streaming(&system_prompt, messages, on_delta, should_cancel)
            .await
    }

    /// 把转写翻译成 `target_language`（前端从内置语言列表里选出来的原生名）。
    /// `working_languages` 与 `front_app` 作为前提注入头部。详见 issue #4 与 #116。
    pub async fn translate_to(
        &self,
        raw_text: &str,
        target_language: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        _output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
    ) -> Result<String, LLMError> {
        let (system_prompt, user_prompt) = compose_translate_prompts(
            raw_text,
            target_language,
            working_languages,
            chinese_script_preference,
            front_app,
        );
        self.chat_completion(&system_prompt, &user_prompt).await
    }

    pub async fn execute_ai_command(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
    ) -> Result<String, LLMError> {
        let (system_prompt, user_prompt) = compose_ai_command_prompts(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
        );
        log::info!(
            "[llm] execute_ai_command provider={} model={} has_selection={} inst_chars={}",
            self.config.provider_id,
            self.config.model,
            selected_text.is_some(),
            instruction.chars().count()
        );
        let raw = self.chat_completion(&system_prompt, &user_prompt).await?;
        Ok(clean_polish_output(&raw))
    }

    pub async fn execute_ai_command_streaming<F, C>(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let (system_prompt, user_prompt) = compose_ai_command_prompts(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
        );
        let messages = vec![
            json!({ "role": "system", "content": system_prompt }),
            json!({ "role": "user", "content": user_prompt }),
        ];
        log::info!(
            "[llm] execute_ai_command_streaming provider={} model={} has_selection={} inst_chars={}",
            self.config.provider_id,
            self.config.model,
            selected_text.is_some(),
            instruction.chars().count()
        );
        let raw = self
            .chat_completion_messages_streaming(messages, on_delta, should_cancel)
            .await?;
        Ok(clean_polish_output(&raw))
    }

    /// 多轮对话感知的 polish 路径。`prior_turns` 是按时间倒序（最新在前）的
    /// `(raw_transcript, polished_text)` 序列；这里反转成时间正序、然后展开
    /// 成 OpenAI chat completions 的多轮 `user` / `assistant` messages，最后一条
    /// 是当前 user prompt。LLM 会自然把 prior assistant 输出当成"我已说过、
    /// 不复读"。配合 system prompt 里的显式指令（prompts::polish_context_instruction）
    /// 共同保证不复读上文，仅把上文当语义上下文。
    async fn chat_completion_with_polish_history(
        &self,
        system_prompt: &str,
        prior_turns: &[(String, String)],
        user_prompt: &str,
    ) -> Result<String, LLMError> {
        let url = chat_completions_url(&self.config.base_url);
        let messages = build_polish_history_messages(system_prompt, prior_turns, user_prompt);
        let body = self.chat_body(false, messages);

        log::info!(
            "[llm] POST {} provider={} model={} prior_turns={}",
            url,
            self.config.provider_id,
            self.config.model,
            prior_turns.len()
        );

        // 复用 send_and_extract 把 chat_completion 与本函数共享 HTTP / 解析路径。
        self.send_chat_request(&url, &body).await
    }

    async fn chat_completion(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<String, LLMError> {
        let url = chat_completions_url(&self.config.base_url);
        let body = self.chat_body(
            false,
            vec![
                json!({ "role": "system", "content": system_prompt }),
                json!({ "role": "user", "content": user_prompt }),
            ],
        );

        log::info!(
            "[llm] POST {} provider={} model={}",
            url,
            self.config.provider_id,
            self.config.model
        );

        self.send_chat_request(&url, &body).await
    }

    fn chat_body(&self, stream: bool, messages: Vec<Value>) -> Value {
        let is_fast_rectify = messages
            .first()
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .is_some_and(prompts::is_fast_light_rectify_prompt);
        let temperature = if is_fast_rectify {
            FAST_RECTIFY_TEMPERATURE
        } else {
            self.config.temperature
        };
        let mut body = json!({
            "model": self.config.model,
            "stream": stream,
            "temperature": temperature,
            "messages": messages,
        });
        if is_fast_rectify {
            let user_chars = messages
                .last()
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
                .map(|s| s.chars().count())
                .unwrap_or(64);
            let max_toks = (user_chars * 2 + 32).clamp(48, 320);
            body["max_tokens"] = json!(max_toks);
        }
        if stream && supports_stream_include_usage(&self.config) {
            body["stream_options"] = json!({ "include_usage": true });
        }
        apply_openai_compatible_thinking_control(&mut body, &self.config);
        body
    }

    /// 共用的 HTTP send + body 解析。chat_completion / chat_completion_with_polish_history
    /// 各自构造好 body 后都调到这里，避免 30 行 send/parse 重复。
    async fn send_chat_request(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<String, LLMError> {
        let first = self.send_chat_request_with_client(&self.client, url, body).await;
        if first.as_ref().is_err_and(should_retry_chat_request_error) {
            if self.bound_interface.is_some() {
                crate::types::note_macos_physical_direct_failure();
                let fallback =
                    shared_http_client_unbound(&self.config.base_url, self.config.request_timeout_secs);
                log::warn!("[llm] physical NIC request failed; falling back to unbound route");
                return self.send_chat_request_with_client(&fallback, url, body).await;
            }
            log::warn!("[llm] transient network error; retrying chat request once");
            return self.send_chat_request_with_client(&self.client, url, body).await;
        }
        first
    }

    async fn send_chat_request_with_client(
        &self,
        client: &reqwest::Client,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<String, LLMError> {
        let mut request = client
            .post(url)
            .header("Content-Type", "application/json");
        if !self.config.api_key.trim().is_empty() {
            request = request.header("Authorization", format!("Bearer {}", self.config.api_key));
        }
        for (k, v) in &self.config.extra_headers {
            request = request.header(k.as_str(), v.as_str());
        }
        let request = request.json(body);

        let response = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                if e.is_timeout() {
                    return Err(LLMError::Timeout);
                }
                return Err(LLMError::Network(e.to_string()));
            }
        };

        let status = response.status();
        let body_text = response
            .text()
            .await
            .map_err(|e| LLMError::Network(e.to_string()))?;

        log::info!(
            "[llm] HTTP {} body_chars={}",
            status.as_u16(),
            body_text.chars().count()
        );

        if !status.is_success() {
            let body = sanitized_llm_error_body(&body_text);
            log::error!("[llm] HTTP {} {}", status.as_u16(), body);
            return Err(LLMError::InvalidResponse {
                status: status.as_u16(),
                body,
            });
        }

        extract_assistant_content(&body_text)
    }

    /// 与 `chat_completion` 同条 HTTP 通路，但开 `stream: true` 并把 SSE chunk 一边
    /// 解析、一边通过 `on_delta` 推给调用方（用于实时把答案塞进浮窗气泡）。
    /// 最终返回拼好的完整字符串供调用方写入对话历史。
    async fn chat_completion_history_streaming<F, C>(
        &self,
        system_prompt: &str,
        history: &[QaChatMessage],
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let mut msgs: Vec<Value> = Vec::with_capacity(history.len() + 1);
        msgs.push(json!({ "role": "system", "content": system_prompt }));
        for m in history {
            msgs.push(json!({ "role": m.role, "content": m.content }));
        }

        let url = chat_completions_url(&self.config.base_url);
        let body = self.chat_body(true, msgs);

        log::info!(
            "[llm] POST {} provider={} model={} chat_turns={} stream=true",
            url,
            self.config.provider_id,
            self.config.model,
            history.len()
        );

        let send_on = |client: &reqwest::Client| {
            let mut req = client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "text/event-stream");
            if !self.config.api_key.trim().is_empty() {
                req = req.header("Authorization", format!("Bearer {}", self.config.api_key));
            }
            for (k, v) in &self.config.extra_headers {
                req = req.header(k.as_str(), v.as_str());
            }
            req.json(&body).send()
        };

        let response = match send_on(&self.client).await {
            Ok(r) => r,
            Err(e) if e.is_timeout() => return Err(LLMError::Timeout),
            Err(first_err) => {
                let retry_client = if self.bound_interface.is_some() {
                    crate::types::note_macos_physical_direct_failure();
                    log::warn!(
                        "[llm] streaming physical NIC send failed ({first_err}); retrying unbound route"
                    );
                    shared_http_client_unbound(
                        &self.config.base_url,
                        self.config.request_timeout_secs,
                    )
                } else {
                    log::warn!(
                        "[llm] transient streaming connect error ({first_err}); retrying once"
                    );
                    self.client.clone()
                };
                match send_on(&retry_client).await {
                    Ok(r) => r,
                    Err(e) if e.is_timeout() => return Err(LLMError::Timeout),
                    Err(e) => return Err(LLMError::Network(e.to_string())),
                }
            }
        };

        let status = response.status();
        if !status.is_success() {
            // 失败时仍把 body 读一遍方便诊断
            let body_text = response
                .text()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let body = sanitized_llm_error_body(&body_text);
            log::error!("[llm] HTTP {} {}", status.as_u16(), body);
            return Err(LLMError::InvalidResponse {
                status: status.as_u16(),
                body,
            });
        }

        // SSE 流：一帧 = 若干行，以 `\n\n` 分隔。每行如 `data: {...}` 或 `data: [DONE]`。
        // 一个 chunk() 可能包含半帧或多帧；用 buffer 累积后再按 `\n\n` 切。
        let mut response = response;
        let mut buffer = String::new();
        let mut utf8_pending: Vec<u8> = Vec::new();
        let mut full_text = String::new();
        let mut cancelled = false;
        loop {
            // 取消旗标：用户取消 / 关浮窗时立即 break，不再 drain HTTP body。
            // 否则 reqwest 会读完整个流（包括 LLM 后续 token）烧 quota。详见 issue #161。
            if should_cancel() {
                log::info!("[llm] stream cancelled by caller; breaking SSE loop");
                cancelled = true;
                break;
            }
            let chunk_opt = response
                .chunk()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let Some(chunk) = chunk_opt else { break };
            append_utf8_sse_chunk(&mut buffer, &mut utf8_pending, &chunk)?;

            while let Some(idx) = buffer.find("\n\n") {
                let event = buffer[..idx].to_string();
                buffer.drain(..idx + 2);
                for line in event.lines() {
                    let Some(payload) = line
                        .strip_prefix("data: ")
                        .or_else(|| line.strip_prefix("data:"))
                    else {
                        continue;
                    };
                    let payload = payload.trim();
                    if payload.is_empty() || payload == "[DONE]" {
                        continue;
                    }
                    let v: Value = match serde_json::from_str(payload) {
                        Ok(v) => v,
                        Err(e) => {
                            log::warn!(
                                "[llm] SSE parse skip: {e}; payload_chars={}",
                                payload.chars().count()
                            );
                            continue;
                        }
                    };
                    if let Some(delta) = v["choices"][0]["delta"]["content"].as_str() {
                        if !delta.is_empty() {
                            full_text.push_str(delta);
                            on_delta(delta);
                        }
                    }
                    push_llm_usage_from_json(&v);
                }
            }
        }
        if !cancelled {
            finish_utf8_sse_chunks(&mut buffer, &mut utf8_pending)?;
        }

        log::info!(
            "[llm] HTTP 200 stream done; total chars={}",
            full_text.chars().count()
        );

        if full_text.is_empty() {
            return Err(LLMError::InvalidResponse {
                status: 200,
                body: "empty stream".to_string(),
            });
        }
        Ok(full_text)
    }

    /// 把已经构造好的 `messages` 列表（包含 system + 历史 + 当前 user）作为
    /// `stream: true` 的 body 发出去，SSE 一帧一帧解析。供 `polish_streaming` 复用，
    /// 跟 `chat_completion_history_streaming` 的 SSE 解析逻辑同款 —— 后者多了一步从
    /// `QaChatMessage[]` 装配 messages 的工作。
    async fn chat_completion_messages_streaming<F, C>(
        &self,
        messages: Vec<Value>,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let url = chat_completions_url(&self.config.base_url);
        let body = self.chat_body(true, messages);

        let send_on = |client: &reqwest::Client| {
            let mut req = client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "text/event-stream");
            if !self.config.api_key.trim().is_empty() {
                req = req.header("Authorization", format!("Bearer {}", self.config.api_key));
            }
            for (k, v) in &self.config.extra_headers {
                req = req.header(k.as_str(), v.as_str());
            }
            req.json(&body).send()
        };

        let response = match send_on(&self.client).await {
            Ok(r) => r,
            Err(e) if e.is_timeout() => return Err(LLMError::Timeout),
            Err(first_err) => {
                let retry_client = if self.bound_interface.is_some() {
                    crate::types::note_macos_physical_direct_failure();
                    log::warn!(
                        "[llm] streaming physical NIC send failed ({first_err}); retrying unbound route"
                    );
                    shared_http_client_unbound(
                        &self.config.base_url,
                        self.config.request_timeout_secs,
                    )
                } else {
                    log::warn!(
                        "[llm] transient streaming connect error ({first_err}); retrying once"
                    );
                    self.client.clone()
                };
                match send_on(&retry_client).await {
                    Ok(r) => r,
                    Err(e) if e.is_timeout() => return Err(LLMError::Timeout),
                    Err(e) => return Err(LLMError::Network(e.to_string())),
                }
            }
        };

        let status = response.status();
        if !status.is_success() {
            let body_text = response
                .text()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let body = sanitized_llm_error_body(&body_text);
            log::error!("[llm] streaming HTTP {} {}", status.as_u16(), body);
            return Err(LLMError::InvalidResponse {
                status: status.as_u16(),
                body,
            });
        }

        let mut response = response;
        let mut buffer = String::new();
        let mut utf8_pending: Vec<u8> = Vec::new();
        let mut full_text = String::new();
        let mut delta_count: u64 = 0;
        let mut cancelled = false;
        loop {
            if should_cancel() {
                log::info!(
                    "[llm] polish stream cancelled by caller after {} deltas ({} chars); breaking SSE loop",
                    delta_count,
                    full_text.chars().count()
                );
                cancelled = true;
                break;
            }
            let chunk_opt = response
                .chunk()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let Some(chunk) = chunk_opt else { break };
            append_utf8_sse_chunk(&mut buffer, &mut utf8_pending, &chunk)?;

            while let Some(idx) = buffer.find("\n\n") {
                let event = buffer[..idx].to_string();
                buffer.drain(..idx + 2);
                for line in event.lines() {
                    let Some(payload) = line
                        .strip_prefix("data: ")
                        .or_else(|| line.strip_prefix("data:"))
                    else {
                        continue;
                    };
                    let payload = payload.trim();
                    if payload.is_empty() || payload == "[DONE]" {
                        continue;
                    }
                    let v: Value = match serde_json::from_str(payload) {
                        Ok(v) => v,
                        Err(e) => {
                            log::warn!(
                                "[llm] polish SSE parse skip: {e}; payload_chars={}",
                                payload.chars().count()
                            );
                            continue;
                        }
                    };
                    if let Some(delta) = v["choices"][0]["delta"]["content"].as_str() {
                        if !delta.is_empty() {
                            full_text.push_str(delta);
                            delta_count += 1;
                            on_delta(delta);
                        }
                    }
                    push_llm_usage_from_json(&v);
                }
            }
        }
        if !cancelled {
            finish_utf8_sse_chunks(&mut buffer, &mut utf8_pending)?;
        }

        log::info!(
            "[llm] polish stream done; total deltas={} chars={}",
            delta_count,
            full_text.chars().count()
        );

        if full_text.is_empty() {
            return Err(LLMError::InvalidResponse {
                status: 200,
                body: "empty polish stream".to_string(),
            });
        }
        Ok(full_text)
    }
}

#[derive(Clone, Debug)]
pub struct CodexOAuthConfig {
    pub base_url: String,
    pub model: String,
    pub auth_path: Option<PathBuf>,
    pub reasoning_effort: Option<String>,
    pub text_verbosity: Option<String>,
    pub request_timeout_secs: u64,
}

impl CodexOAuthConfig {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            base_url: CODEX_DEFAULT_BASE_URL.to_string(),
            model: normalize_codex_model(model.into().as_str()),
            auth_path: None,
            reasoning_effort: Some("medium".to_string()),
            text_verbosity: Some("medium".to_string()),
            request_timeout_secs: DEFAULT_REQUEST_TIMEOUT_SECS,
        }
    }

    #[cfg(test)]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    #[cfg(test)]
    pub fn with_auth_path(mut self, auth_path: PathBuf) -> Self {
        self.auth_path = Some(auth_path);
        self
    }

    pub fn with_thinking_enabled(mut self, enabled: bool) -> Self {
        self.reasoning_effort = Some(if enabled { "medium" } else { "low" }.to_string());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexOAuthCredentials {
    pub access_token: String,
    pub account_id: String,
    pub expires_at_unix_secs: u64,
}

impl CodexOAuthCredentials {
    pub fn load_default() -> Result<Self, LLMError> {
        Self::load_from_path(&default_codex_auth_path())
    }

    pub fn load_from_path(path: &Path) -> Result<Self, LLMError> {
        let body = std::fs::read_to_string(path).map_err(|e| {
            LLMError::CodexAuth(format!("无法读取 Codex 登录文件 {}: {}", path.display(), e))
        })?;
        let json: Value = serde_json::from_str(&body)
            .map_err(|e| LLMError::CodexAuth(format!("Codex 登录文件不是合法 JSON: {}", e)))?;
        let tokens = json
            .get("tokens")
            .and_then(|v| v.as_object())
            .ok_or_else(|| LLMError::CodexAuth("Codex 登录文件缺少 tokens 对象".into()))?;
        let access_token = tokens
            .get("access_token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LLMError::CodexAuth("Codex 登录文件缺少 access_token".into()))?;
        let account_id = tokens
            .get("account_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LLMError::CodexAuth("Codex 登录文件缺少 account_id".into()))?;

        let payload = decode_jwt_payload(access_token)?;
        let expires_at_unix_secs = payload
            .get("exp")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| LLMError::CodexAuth("Codex access token 缺少 exp".into()))?;
        let claim_account_id = payload
            .get("https://api.openai.com/auth.chatgpt_account_id")
            .and_then(|v| v.as_str())
            .map(str::trim);
        if claim_account_id.is_some_and(|claim| claim != account_id) {
            return Err(LLMError::CodexAuth(
                "Codex access token 的 account id 与 auth.json 不一致".into(),
            ));
        }
        let now = unix_now_secs();
        if expires_at_unix_secs <= now + CODEX_MIN_TOKEN_TTL_SECS {
            return Err(LLMError::CodexAuth(
                "Codex access token 已过期或即将过期，请先在 Codex CLI/App 重新登录".into(),
            ));
        }

        Ok(Self {
            access_token: access_token.to_string(),
            account_id: account_id.to_string(),
            expires_at_unix_secs,
        })
    }
}

pub struct CodexOAuthLLMProvider {
    config: CodexOAuthConfig,
    client: reqwest::Client,
}

impl CodexOAuthLLMProvider {
    pub fn new(config: CodexOAuthConfig) -> Self {
        let client = shared_http_client(&config.base_url, config.request_timeout_secs);
        Self { config, client }
    }

    pub async fn polish(
        &self,
        raw_text: &str,
        mode: PolishMode,
        hotwords: &[String],
        style_system_prompt: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        prior_turns: &[(String, String)],
    ) -> Result<String, LLMError> {
        let (system_prompt, user_prompt) = compose_polish_prompts(
            raw_text,
            mode,
            hotwords,
            style_system_prompt,
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
            !prior_turns.is_empty(),
        );
        log::info!(
            "[style-pack] llm polish assembled provider=codex-oauth model={} mode={:?} base_prompt_chars={} effective_prompt_chars={} hotwords={} front_app={} prior_turns={}",
            self.config.model,
            mode,
            style_system_prompt.chars().count(),
            system_prompt.chars().count(),
            hotwords.len(),
            front_app.is_some(),
            prior_turns.len()
        );
        let messages = build_polish_history_messages(&system_prompt, prior_turns, &user_prompt);
        self.codex_responses(messages, |_| {}, || false).await
    }

    pub async fn translate_to(
        &self,
        raw_text: &str,
        target_language: &str,
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        _output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
    ) -> Result<String, LLMError> {
        let (system_prompt, user_prompt) = compose_translate_prompts(
            raw_text,
            target_language,
            working_languages,
            chinese_script_preference,
            front_app,
        );
        let messages = vec![
            json!({ "role": "system", "content": system_prompt }),
            json!({ "role": "user", "content": user_prompt }),
        ];
        self.codex_responses(messages, |_| {}, || false).await
    }

    pub async fn execute_ai_command(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
    ) -> Result<String, LLMError> {
        self.execute_ai_command_streaming(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
            |_| {},
            || false,
        )
        .await
    }

    pub async fn execute_ai_command_streaming<F, C>(
        &self,
        instruction: &str,
        selected_text: Option<&str>,
        clipboard_reference: Option<&str>,
        hotwords: &[String],
        chinese_script_preference: ChineseScriptPreference,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let (system_prompt, user_prompt) = compose_ai_command_prompts(
            instruction,
            selected_text,
            clipboard_reference,
            hotwords,
            chinese_script_preference,
        );
        let messages = vec![
            json!({ "role": "system", "content": system_prompt }),
            json!({ "role": "user", "content": user_prompt }),
        ];
        self.codex_responses(messages, on_delta, should_cancel).await
    }

    pub async fn answer_chat_streaming<F, C>(
        &self,
        messages: &[QaChatMessage],
        working_languages: &[String],
        chinese_script_preference: ChineseScriptPreference,
        output_language_preference: OutputLanguagePreference,
        front_app: Option<&str>,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let system_prompt = compose_qa_system_prompt(
            working_languages,
            chinese_script_preference,
            output_language_preference,
            front_app,
        );

        let mut request_messages = Vec::with_capacity(messages.len() + 1);
        request_messages.push(json!({ "role": "system", "content": system_prompt }));
        for message in messages {
            request_messages.push(json!({ "role": message.role, "content": message.content }));
        }
        self.codex_responses(request_messages, on_delta, should_cancel)
            .await
    }

    async fn codex_responses<F, C>(
        &self,
        messages: Vec<Value>,
        on_delta: F,
        should_cancel: C,
    ) -> Result<String, LLMError>
    where
        F: Fn(&str) + Send + Sync,
        C: Fn() -> bool + Send + Sync,
    {
        let auth_path = self
            .config
            .auth_path
            .clone()
            .unwrap_or_else(default_codex_auth_path);
        let creds = CodexOAuthCredentials::load_from_path(&auth_path)?;
        let url = codex_responses_url(&self.config.base_url);
        let mut body = json!({
            "model": normalize_codex_model(&self.config.model),
            "store": false,
            "stream": true,
            "input": codex_input_from_chat_messages(&messages),
            "include": ["reasoning.encrypted_content"],
            "instructions": "You are Stype's text polishing assistant. Follow the developer messages exactly and return only the final user-visible text.",
        });
        if let Some(effort) = self.config.reasoning_effort.as_deref() {
            body["reasoning"] = json!({ "effort": effort });
        }
        if let Some(verbosity) = self.config.text_verbosity.as_deref() {
            body["text"] = json!({ "verbosity": verbosity });
        }

        log::info!(
            "[llm] POST {} provider={} model={} stream=true",
            url,
            CODEX_OAUTH_PROVIDER_ID,
            self.config.model
        );

        let request = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .header("Authorization", format!("Bearer {}", creds.access_token))
            .header("chatgpt-account-id", creds.account_id)
            .header("OpenAI-Beta", "responses=experimental")
            .header("originator", "codex_cli_rs")
            .json(&body);
        let response = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                if e.is_timeout() {
                    return Err(LLMError::Timeout);
                }
                return Err(LLMError::Network(e.to_string()));
            }
        };

        let status = response.status();
        if !status.is_success() {
            let body_text = response
                .text()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let body = sanitized_llm_error_body(&body_text);
            log::error!("[llm] codex HTTP {} {}", status.as_u16(), body);
            return Err(LLMError::InvalidResponse {
                status: status.as_u16(),
                body,
            });
        }

        let mut response = response;
        let mut buffer = String::new();
        let mut utf8_pending: Vec<u8> = Vec::new();
        let mut full_text = String::new();
        let mut final_text = String::new();
        let mut cancelled = false;
        loop {
            if should_cancel() {
                log::info!("[llm] codex stream cancelled by caller; breaking SSE loop");
                cancelled = true;
                break;
            }
            let chunk_opt = response
                .chunk()
                .await
                .map_err(|e| LLMError::Network(e.to_string()))?;
            let Some(chunk) = chunk_opt else { break };
            append_utf8_sse_chunk(&mut buffer, &mut utf8_pending, &chunk)?;

            while let Some(idx) = buffer.find("\n\n") {
                let event = buffer[..idx].to_string();
                buffer.drain(..idx + 2);
                handle_codex_sse_event(&event, &mut full_text, &mut final_text, &on_delta);
            }
        }
        if !cancelled {
            finish_utf8_sse_chunks(&mut buffer, &mut utf8_pending)?;
        }
        if !buffer.trim().is_empty() {
            handle_codex_sse_event(&buffer, &mut full_text, &mut final_text, &on_delta);
        }

        if full_text.is_empty() && !final_text.is_empty() {
            full_text = final_text;
        }
        log::info!(
            "[llm] codex HTTP 200 stream done; total chars={}",
            full_text.chars().count()
        );
        if full_text.is_empty() {
            return Err(LLMError::InvalidResponse {
                status: 200,
                body: "empty stream".to_string(),
            });
        }
        Ok(clean_polish_output(&full_text))
    }
}

fn append_utf8_sse_chunk(
    buffer: &mut String,
    pending: &mut Vec<u8>,
    chunk: &[u8],
) -> Result<(), LLMError> {
    pending.extend_from_slice(chunk);
    drain_complete_utf8(buffer, pending)
}

fn finish_utf8_sse_chunks(buffer: &mut String, pending: &mut Vec<u8>) -> Result<(), LLMError> {
    drain_complete_utf8(buffer, pending)?;
    if pending.is_empty() {
        Ok(())
    } else {
        Err(LLMError::Network(
            "non-utf8 SSE chunk: stream ended in the middle of a UTF-8 codepoint".to_string(),
        ))
    }
}

fn drain_complete_utf8(buffer: &mut String, pending: &mut Vec<u8>) -> Result<(), LLMError> {
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                buffer.push_str(s);
                pending.clear();
                return Ok(());
            }
            Err(e) => {
                let valid_up_to = e.valid_up_to();
                if valid_up_to > 0 {
                    let valid = std::str::from_utf8(&pending[..valid_up_to]).expect("valid prefix");
                    buffer.push_str(valid);
                    pending.drain(..valid_up_to);
                    continue;
                }
                if e.error_len().is_none() {
                    return Ok(());
                }
                return Err(LLMError::Network(format!("non-utf8 SSE chunk: {e}")));
            }
        }
    }
}

fn sanitized_llm_error_body(body_text: &str) -> String {
    let body_chars = body_text.chars().count();
    let mut parts = vec![format!("body_chars={body_chars}")];
    if let Ok(value) = serde_json::from_str::<Value>(body_text) {
        if let Some(code) = value
            .pointer("/error/code")
            .or_else(|| value.get("code"))
            .and_then(|v| v.as_str())
            .and_then(safe_error_token)
        {
            parts.push(format!("error_code={code}"));
        }
        if let Some(error_type) = value
            .pointer("/error/type")
            .or_else(|| value.get("type"))
            .and_then(|v| v.as_str())
            .and_then(safe_error_token)
        {
            parts.push(format!("error_type={error_type}"));
        }
        if let Some(message_class) = value
            .pointer("/error/message")
            .or_else(|| value.get("message"))
            .and_then(|v| v.as_str())
            .and_then(classify_llm_error_message)
        {
            parts.push(format!("message_class={message_class}"));
        }
    }
    parts.join(" ")
}

fn safe_error_token(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        Some(trimmed)
    } else {
        None
    }
}

fn classify_llm_error_message(message: &str) -> Option<&'static str> {
    let lower = message.to_ascii_lowercase();
    if lower.contains("modelnotopen") || lower.contains("model not open") {
        Some("ModelNotOpen")
    } else if lower.contains("authentication")
        || lower.contains("unauthorized")
        || lower.contains("invalid api key")
    {
        Some("Authentication")
    } else if lower.contains("rate limit") || lower.contains("too many requests") {
        Some("RateLimited")
    } else if lower.contains("timeout") {
        Some("Timeout")
    } else if lower.contains("server busy") || lower.contains("overloaded") {
        Some("ServerBusy")
    } else {
        None
    }
}

/// Slice up to `end` bytes off `s`, but don't split a UTF-8 codepoint.
pub(crate) fn safe_str_slice(s: &str, end: usize) -> &str {
    if end >= s.len() {
        return s;
    }
    let mut cut = end;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

/// 构造对话感知 polish 的 chat completions 消息数组。
///
/// 不变量：
/// 1. **第 0 条**永远是 `system`（含 \[system_prompt\] 整段，含 polish_context_instruction
///    "不要复读"指令——由调用方拼好传入）。
/// 2. **prior_turns 按时间倒序**（最新在前）作为入参——这里反转成时间正序喂给 chat：
///    最老的 prior 在前、最新的 prior 在后、当前要润色的 user_prompt 在最末。
/// 3. **每对 prior 展开成 (role=user, role=assistant)**：raw 走 user_prompt 包装、
///    polished 直接当 assistant 输出。LLM 据此把 polished 当成"我已经回答过的内容"，
///    自然不会复读。
/// 4. **最后一条** 永远是 role=user（当前要润色的 raw_text 包装后的 user_prompt）。
///
/// 抽出独立函数纯粹是为了可单测——见 polish::tests::build_polish_history_messages_*。
fn build_polish_history_messages(
    system_prompt: &str,
    prior_turns: &[(String, String)],
    user_prompt: &str,
) -> Vec<serde_json::Value> {
    let mut messages: Vec<serde_json::Value> = Vec::with_capacity(prior_turns.len() * 2 + 2);
    messages.push(json!({ "role": "system", "content": system_prompt }));
    // prior_turns 按时间倒序（newest-first），反转成正序喂给 chat。
    for (raw, polished) in prior_turns.iter().rev() {
        messages.push(json!({ "role": "user", "content": prompts::user_prompt(raw) }));
        messages.push(json!({ "role": "assistant", "content": polished }));
    }
    messages.push(json!({ "role": "user", "content": user_prompt }));
    messages
}

fn chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    let without_trailing = trimmed.strip_suffix('/').unwrap_or(trimmed);
    format!("{}/chat/completions", without_trailing)
}

const MAX_CACHED_HTTP_CLIENTS: usize = 16;

type HttpPoolKey = (bool, Option<String>, u64);

fn http_client_pool() -> &'static parking_lot::Mutex<Vec<(HttpPoolKey, reqwest::Client)>> {
    static POOL: std::sync::OnceLock<parking_lot::Mutex<Vec<(HttpPoolKey, reqwest::Client)>>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| parking_lot::Mutex::new(Vec::new()))
}

fn build_http_client(
    bypass_proxy: bool,
    bind_interface: Option<&str>,
    timeout_secs: u64,
) -> reqwest::Client {
    let builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(30))
        .tcp_nodelay(true);
    let builder = if bypass_proxy {
        builder.no_proxy()
    } else {
        builder
    };
    #[cfg(target_os = "macos")]
    let builder = if let Some(iface) = bind_interface {
        builder.interface(iface)
    } else {
        builder
    };
    #[cfg(not(target_os = "macos"))]
    let _ = bind_interface;
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

fn detect_physical_interface_for_base_url(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    let host = url.host_str()?;
    crate::types::detect_macos_physical_direct_interface_for_host(host)
}

fn shared_http_client_for_key(key: HttpPoolKey) -> reqwest::Client {
    {
        let pool = http_client_pool().lock();
        if let Some((_, client)) = pool.iter().find(|(k, _)| *k == key) {
            return client.clone();
        }
    }
    let built = build_http_client(key.0, key.1.as_deref(), key.2);
    let mut pool = http_client_pool().lock();
    if let Some((_, existing)) = pool.iter().find(|(k, _)| *k == key) {
        return existing.clone();
    }
    if pool.len() >= MAX_CACHED_HTTP_CLIENTS {
        pool.remove(0);
    }
    pool.push((key, built.clone()));
    built
}

fn shared_http_client_with_meta(
    base_url: &str,
    timeout_secs: u64,
) -> (reqwest::Client, Option<String>) {
    let bypass = should_bypass_proxy_for_base_url(base_url);
    let bind_iface = if bypass {
        detect_physical_interface_for_base_url(base_url)
    } else {
        None
    };
    let client = shared_http_client_for_key((bypass, bind_iface.clone(), timeout_secs));
    (client, bind_iface)
}

fn shared_http_client_unbound(base_url: &str, timeout_secs: u64) -> reqwest::Client {
    let bypass = should_bypass_proxy_for_base_url(base_url);
    shared_http_client_for_key((bypass, None, timeout_secs))
}

/// Process-wide reusable HTTP client keyed by `(bypass_proxy, bind_interface, timeout_secs)`.
pub(crate) fn shared_http_client(base_url: &str, timeout_secs: u64) -> reqwest::Client {
    shared_http_client_with_meta(base_url, timeout_secs).0
}

#[cfg(test)]
fn shared_http_pool_count_for_timeout_for_tests(timeout_secs: u64) -> usize {
    http_client_pool()
        .lock()
        .iter()
        .filter(|((_, _, t), _)| *t == timeout_secs)
        .count()
}

pub(crate) fn should_bypass_proxy_for_base_url(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    crate::types::is_loopback_host(host) || crate::types::is_domestic_direct_host(host)
}

fn should_retry_chat_request_error(error: &LLMError) -> bool {
    matches!(error, LLMError::Network(_))
}

fn codex_responses_url(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if trimmed.ends_with("/codex/responses") {
        return trimmed.to_string();
    }
    let without_trailing = trimmed.strip_suffix('/').unwrap_or(trimmed);
    format!("{}/codex/responses", without_trailing)
}

fn default_codex_auth_path() -> PathBuf {
    if let Ok(path) = std::env::var("OPENLESS_CODEX_AUTH_PATH") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_codex_home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".codex")
        .join("auth.json")
}

fn default_codex_home_dir() -> Option<PathBuf> {
    if let Some(home) = non_empty_env_path("HOME") {
        return Some(home);
    }
    if let Some(userprofile) = non_empty_env_path("USERPROFILE") {
        return Some(userprofile);
    }
    let drive = std::env::var_os("HOMEDRIVE")?;
    let path = std::env::var_os("HOMEPATH")?;
    let drive = drive.to_string_lossy();
    let path = path.to_string_lossy();
    if drive.trim().is_empty() || path.trim().is_empty() {
        return None;
    }
    Some(PathBuf::from(format!("{drive}{path}")))
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

fn normalize_codex_model(model: &str) -> String {
    let trimmed = model.trim();
    let normalized = trimmed
        .rsplit_once('/')
        .map(|(_, tail)| tail.trim())
        .unwrap_or(trimmed);
    if normalized.is_empty() {
        CODEX_DEFAULT_MODEL.to_string()
    } else {
        normalized.to_string()
    }
}

fn codex_input_from_chat_messages(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|message| {
            let role = message.get("role").and_then(|v| v.as_str())?;
            let text = message.get("content").and_then(|v| v.as_str())?;
            let (codex_role, content_type) = match role {
                "system" => ("developer", "input_text"),
                "assistant" => ("assistant", "output_text"),
                _ => ("user", "input_text"),
            };
            Some(json!({
                "type": "message",
                "role": codex_role,
                "content": [{ "type": content_type, "text": text }],
            }))
        })
        .collect()
}

fn handle_codex_sse_event<F>(
    event: &str,
    full_text: &mut String,
    final_text: &mut String,
    on_delta: &F,
) where
    F: Fn(&str) + Send + Sync,
{
    for line in event.lines() {
        let Some(payload) = line
            .strip_prefix("data: ")
            .or_else(|| line.strip_prefix("data:"))
        else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let v: Value = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(e) => {
                log::warn!(
                    "[llm] codex SSE parse skip: {e}; payload_chars={}",
                    payload.chars().count()
                );
                continue;
            }
        };
        if let Some(delta) = extract_codex_text_delta(&v) {
            if !delta.is_empty() {
                full_text.push_str(delta);
                on_delta(delta);
            }
        }
        let event_type = v.get("type").and_then(|t| t.as_str()).unwrap_or_default();
        if matches!(event_type, "response.done" | "response.completed") {
            if let Some(text) = extract_codex_response_text(v.get("response").unwrap_or(&v)) {
                *final_text = text;
            }
        }
    }
}

fn extract_codex_text_delta(event: &Value) -> Option<&str> {
    let event_type = event
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if !(event_type.ends_with("output_text.delta") || event_type.ends_with("text.delta")) {
        return None;
    }
    event
        .get("delta")
        .and_then(|v| v.as_str())
        .or_else(|| event.get("text").and_then(|v| v.as_str()))
}

fn extract_codex_response_text(response: &Value) -> Option<String> {
    if let Some(text) = response.get("output_text").and_then(|v| v.as_str()) {
        return Some(clean_polish_output(text));
    }

    let mut pieces = Vec::new();
    let output = response.get("output").and_then(|v| v.as_array())?;
    for item in output {
        if item.get("type").and_then(|v| v.as_str()) != Some("message") {
            continue;
        }
        let Some(content) = item.get("content").and_then(|v| v.as_array()) else {
            continue;
        };
        for part in content {
            let text = part
                .get("text")
                .and_then(|v| v.as_str())
                .or_else(|| part.get("content").and_then(|v| v.as_str()));
            if let Some(text) = text {
                pieces.push(text);
            }
        }
    }
    if pieces.is_empty() {
        None
    } else {
        Some(clean_polish_output(&pieces.join("")))
    }
}

fn decode_jwt_payload(token: &str) -> Result<Value, LLMError> {
    let payload = token
        .split('.')
        .nth(1)
        .ok_or_else(|| LLMError::CodexAuth("Codex access token 不是 JWT 格式".into()))?;
    let bytes = decode_base64_url(payload)
        .map_err(|e| LLMError::CodexAuth(format!("Codex access token payload 解码失败: {e}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LLMError::CodexAuth(format!("Codex access token payload 不是合法 JSON: {e}")))
}

fn decode_base64_url(input: &str) -> Result<Vec<u8>, String> {
    let mut buffer = 0u32;
    let mut bits = 0u8;
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => continue,
            _ => return Err(format!("invalid base64url byte 0x{byte:02x}")),
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn apply_openai_compatible_thinking_control(body: &mut Value, config: &OpenAICompatibleConfig) {
    match openai_compatible_thinking_control(&config.provider_id) {
        Some(ThinkingControl::ReasoningEffort) => {
            // OpenAI Chat Completions 的 reasoning_effort 是渠道级请求字段。
            // 关闭时统一压到 low，避免引入模型白名单；不支持该字段的模型由 provider 自行处理。
            body["reasoning_effort"] = json!(if config.thinking_enabled {
                "medium"
            } else {
                "low"
            });
        }
        Some(ThinkingControl::EnableThinking) => {
            body["enable_thinking"] = json!(config.thinking_enabled);
        }
        Some(ThinkingControl::OpenRouterReasoning) => {
            body["reasoning"] = json!({
                "effort": if config.thinking_enabled { "medium" } else { "none" },
                // OpenLess 的 QA/润色输出只展示最终答案；推理内容即使生成，也不应进 UI。
                "exclude": true,
            });
        }
        Some(ThinkingControl::DeepSeekThinking) => {
            body["thinking"] = json!({
                "type": if config.thinking_enabled { "enabled" } else { "disabled" },
            });
        }
        None => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThinkingControl {
    ReasoningEffort,
    EnableThinking,
    OpenRouterReasoning,
    DeepSeekThinking,
}

fn openai_compatible_thinking_control(provider_id: &str) -> Option<ThinkingControl> {
    match provider_id.trim() {
        "ark" | "deepseek" => Some(ThinkingControl::DeepSeekThinking),
        "openrouterFree" => Some(ThinkingControl::OpenRouterReasoning),
        "alibabaCoding" => Some(ThinkingControl::EnableThinking),
        "openai" | "codingPlanX" => Some(ThinkingControl::ReasoningEffort),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinAppProfile {
    Developer,
    Chat,
    Mail,
    Document,
}

impl BuiltinAppProfile {
    fn id(self) -> &'static str {
        match self {
            Self::Developer => "coding",
            Self::Chat => "chat",
            Self::Mail => "email",
            Self::Document => "document",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Developer => "代码/IDE",
            Self::Chat => "聊天",
            Self::Mail => "邮件",
            Self::Document => "文档/笔记",
        }
    }

    fn instruction(self) -> &'static str {
        match self {
            Self::Developer => {
                "应用语境：代码/IDE。优先保留英文 API、变量名、命令、文件名和技术缩写；中途改口以最终意图为准；单句短指令保持简明，包含多项需求或步骤的长口述自动整理为清晰编号要点（1. 2. 3.）；不要补寒暄。"
            }
            Self::Chat => {
                "应用语境：即时聊天。语气自然、简短、像真人回复；保留用户原意和称呼，剔除口头禅并消解中途改口（以最后改口为准）；不要过度正式或把口语改成公文。"
            }
            Self::Mail => {
                "应用语境：邮件。表达清楚、礼貌、克制；保留必要上下文、时间节点和行动项；不要替用户添加不存在的承诺。"
            }
            Self::Document => {
                "应用语境：文档/笔记。更重视结构、标题和列表；保留术语一致性并消解中途改口；不要把短记录扩写成长文章，除非用户明确要求。"
            }
        }
    }
}

fn builtin_app_profile_for(front_app: &str) -> Option<BuiltinAppProfile> {
    let app = front_app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return None;
    }

    if app_contains_any(
        &app,
        &[
            "cursor",
            "com.todesktop.230313mzl4w4u92",
            "codex",
            "com.openai.codex",
            "antigravity",
            "windsurf",
            "zed",
            "dev.zed.zed",
            "claude",
            "visual studio code",
            "com.microsoft.vscode",
            "vscode",
            "vs code",
            "xcode",
            "com.apple.dt.xcode",
            "jetbrains",
            "intellij",
            "pycharm",
            "webstorm",
            "goland",
            "terminal",
            "com.apple.terminal",
            "iterm",
            "warp",
            "ghostty",
        ],
    ) {
        return Some(BuiltinAppProfile::Developer);
    }
    if app_contains_any(
        &app,
        &[
            "wechat",
            "com.tencent.xinwechat",
            "微信",
            "feishu",
            "lark",
            "com.electron.lark",
            "飞书",
            "钉钉",
            "dingtalk",
            "qq",
            "slack",
            "com.tinyspeck.slackmacgap",
            "discord",
            "telegram",
            "messages",
            "com.apple.mobilesms",
            "whatsapp",
        ],
    ) {
        return Some(BuiltinAppProfile::Chat);
    }
    if app_contains_any(
        &app,
        &[
            "mail",
            "com.apple.mail",
            "邮件",
            "outlook",
            "com.microsoft.outlook",
            "gmail",
            "spark",
            "readdle.smartemail",
            "thunderbird",
            "foxmail",
            "mimestream",
            "superhuman",
        ],
    ) {
        return Some(BuiltinAppProfile::Mail);
    }
    if app_contains_any(
        &app,
        &[
            "notion",
            "notion.id",
            "obsidian",
            "md.obsidian",
            "word",
            "com.microsoft.word",
            "wps",
            "com.kingsoft.wpsoffice.mac",
            "pages",
            "com.apple.iwork.pages",
            "google docs",
            "typora",
            "markdown",
            "craft",
            "logseq",
            "bear",
            "notes",
            "com.apple.notes",
            "备忘录",
            "语雀",
            "yuque",
            "linear",
            "com.linear",
            "figma",
        ],
    ) {
        return Some(BuiltinAppProfile::Document);
    }
    None
}

fn app_contains_any(app: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| app.contains(needle))
}

pub fn app_profile_summary_for(front_app: Option<&str>) -> (String, String) {
    front_app
        .and_then(builtin_app_profile_for)
        .map(|profile| (profile.id().to_string(), profile.label().to_string()))
        .unwrap_or_else(|| ("neutral".to_string(), "中性规则".to_string()))
}

/// 把 working_languages + front_app 拼成 system prompt 头部前提：
///     # 上下文
///     用户的工作语言：…
///     当前前台应用：…（请按这个 app 的常见沟通风格调整语气）
///
/// 两个字段都空时返回 None，调用方就不拼前缀。详见 issue #4 / #116。
fn context_premise(
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    front_app: Option<&str>,
) -> Option<String> {
    let langs: Vec<&str> = working_languages
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let app = front_app.map(str::trim).filter(|s| !s.is_empty());

    let script_line = match chinese_script_preference {
        ChineseScriptPreference::Simplified => Some(
            "中文输出偏好：简体中文。若最终输出包含中文，请统一使用简体字形（不要混用繁体）。"
                .to_string(),
        ),
        ChineseScriptPreference::Traditional => Some(
            "中文输出偏好：繁体中文。若最终输出包含中文，请统一使用繁体字形（不要混用简体）。"
                .to_string(),
        ),
        ChineseScriptPreference::Auto => None,
    };

    let output_language_line = match output_language_preference {
        OutputLanguagePreference::ZhCn => {
            Some("最终输出语言偏好：简体中文。若回答可用中文表达，请优先使用简体中文。".to_string())
        }
        OutputLanguagePreference::ZhTw => {
            Some("最終輸出語言偏好：繁體中文。若回答可用中文表達，請優先使用繁體中文。".to_string())
        }
        OutputLanguagePreference::En => Some(
            "Output language preference: English. Prefer English when producing the final answer."
                .to_string(),
        ),
        OutputLanguagePreference::Ja => Some(
            "出力言語の優先設定：日本語。最終回答は可能な限り日本語で出力してください。"
                .to_string(),
        ),
        OutputLanguagePreference::Ko => {
            Some("출력 언어 선호: 한국어. 최종 답변은 가능하면 한국어로 작성해 주세요.".to_string())
        }
        OutputLanguagePreference::Auto => None,
    };

    if langs.is_empty() && app.is_none() && script_line.is_none() && output_language_line.is_none()
    {
        return None;
    }

    let mut lines = vec!["# 上下文".to_string()];
    if !langs.is_empty() {
        lines.push(format!(
            "用户的工作语言：{}。处理任何文本时请把这一前提带进考虑（识别专名、判定语气、决定写法）。",
            langs.join("、")
        ));
    }
    if let Some(name) = app {
        lines.push(format!(
            "当前前台应用：{name}。请按这个应用的常见沟通风格调整语气——例如邮件类 app 偏正式、聊天类 app 偏口语、IDE / 文档类 app 偏技术或结构化。\u{4E0D}主动加入与用户原意无关的客套话。"
        ));
        if let Some(profile) = builtin_app_profile_for(name) {
            lines.push(profile.instruction().to_string());
        }
    }
    if let Some(line) = script_line {
        lines.push(line);
    }
    if let Some(line) = output_language_line {
        lines.push(line);
    }
    Some(lines.join("\n"))
}

/// 把 polish 输入参数装配成 `(system_prompt, user_prompt)` 二元组。
///
/// 抽出来是为了让 OpenAI 兼容客户端 (本文件) 和谷歌原生 Gemini 客户端
/// (`llm_gemini.rs`) 共享同一套 prompt 装配规则——不再担心两路 LLM
/// 在 `system_prompt` 拼接顺序、context_premise 注入时机、
/// polish_context_instruction 追加条件上慢慢漂移。
pub(crate) fn compose_polish_prompts(
    raw_text: &str,
    _mode: PolishMode,
    hotwords: &[String],
    style_system_prompt: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    front_app: Option<&str>,
    has_prior_turns: bool,
) -> (String, String) {
    // 前缀缓存（Prefix KV Cache）友好顺序：
    // 1) Byte 0 起始终固定放置高复用的静态角色/规则/示例指令（以及静态专家长短规则）；
    // 2) 动态变化的热词块、当前前台应用语境（front_app）与多轮提示统一追加在尾部，
    //    保证切换 Cursor / 微信 / 浏览器时前 80%+ token 完全一致，自动命中火山/DeepSeek/OpenAI 前缀缓存。
    let (static_style, dynamic_tail) = match style_system_prompt.split_once(DYNAMIC_PROMPT_TAIL_MARKER) {
        Some((head, tail)) => (head.trim_end(), Some(tail.trim())),
        None => (style_system_prompt.trim_end(), None),
    };
    let mut base_style = static_style.to_string();
    if style_system_prompt_contains_expert_output_length(static_style) {
        base_style = format!(
            "{}\n\n{}",
            base_style,
            prompts::expert_output_length_system_instruction()
        );
    }
    let mut system_prompt = compose_system_prompt(&base_style, hotwords);
    if has_prior_turns {
        system_prompt = format!(
            "{}\n\n{}",
            system_prompt,
            prompts::polish_context_instruction()
        );
    }
    if let Some(premise) = context_premise(
        working_languages,
        chinese_script_preference,
        output_language_preference,
        front_app,
    ) {
        system_prompt = format!("{}\n\n# 当前会话语境\n{}", system_prompt, premise);
    }
    if let Some(tail) = dynamic_tail.filter(|t| !t.is_empty()) {
        system_prompt = format!("{}\n\n{}", system_prompt, tail);
    }
    let mut user_prompt = prompts::user_prompt(raw_text);
    if style_system_prompt_contains_expert_output_length(static_style) {
        user_prompt = format!(
            "{}\n\n{}",
            user_prompt,
            prompts::expert_output_length_user_instruction()
        );
    }
    (system_prompt, user_prompt)
}

fn style_system_prompt_contains_expert_output_length(style_system_prompt: &str) -> bool {
    style_system_prompt.contains("# 专家角色卡") && style_system_prompt.contains("# 输出长短")
}

/// 翻译路径的 `(system_prompt, user_prompt)` 装配——和 polish 一样供两路 LLM 客户端共用。
/// 翻译模式以 `target_language` 为唯一输出语言约束，OutputLanguagePreference 在这里被
/// 强制设为 Auto 以避免 UI 偏好（如 ja）与 target_language（如 en）冲突。
pub(crate) fn assemble_polish_system_prompt(
    style_system_prompt: &str,
    hotwords: &[String],
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    front_app: Option<&str>,
    has_prior_turns: bool,
) -> PolishSystemPromptAssembly {
    let (effective_system_prompt, _) = compose_polish_prompts(
        "",
        PolishMode::Light,
        hotwords,
        style_system_prompt,
        working_languages,
        chinese_script_preference,
        output_language_preference,
        front_app,
        has_prior_turns,
    );
    let context_premise = context_premise(
        working_languages,
        chinese_script_preference,
        output_language_preference,
        front_app,
    )
    .unwrap_or_default();
    let hotword_block = compose_hotword_block_preview(hotwords);
    let history_instruction = if has_prior_turns {
        prompts::polish_context_instruction().to_string()
    } else {
        String::new()
    };
    let includes_hotword_block = !hotword_block.is_empty();
    let includes_context_premise = !context_premise.is_empty();
    PolishSystemPromptAssembly {
        context_premise,
        hotword_block,
        history_instruction,
        effective_system_prompt,
        includes_context_premise,
        includes_hotword_block,
        includes_history_instruction: has_prior_turns,
    }
}

/// 双向智能互译路由：当用户按住翻译热键时，若口述文本本身已经完全处于目标语言（例如目标设为 English，
/// 但用户这次读了一整句纯英文），自动反向互译回用户的第一工作语言（如简体中文），实现单键双向互译！
pub(crate) fn resolve_bidirectional_target_language(
    raw_text: &str,
    target_language: &str,
    working_languages: &[String],
) -> String {
    let target_trim = target_language.trim();
    if target_trim.is_empty() {
        return String::new();
    }
    let target_lower = target_trim.to_lowercase();
    let cjk_count = raw_text
        .chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        .count();
    let latin_count = raw_text.chars().filter(|c| c.is_ascii_alphabetic()).count();

    let target_is_english = matches!(
        target_lower.as_str(),
        "english" | "en" | "英语" | "英文" | "美式英语" | "英式英语"
    );
    let target_is_chinese = matches!(
        target_lower.as_str(),
        "简体中文" | "繁體中文" | "繁体中文" | "中文" | "汉语" | "zh" | "zh-cn" | "zh-tw" | "chinese"
    );

    if target_is_english && cjk_count == 0 && latin_count >= 6 {
        return working_languages
            .iter()
            .map(|s| s.trim())
            .find(|s| {
                !s.is_empty()
                    && !matches!(
                        s.to_lowercase().as_str(),
                        "english" | "en" | "英语" | "英文"
                    )
            })
            .unwrap_or("简体中文")
            .to_string();
    }

    if target_is_chinese && cjk_count >= 4 && latin_count * 2 <= cjk_count {
        return working_languages
            .iter()
            .map(|s| s.trim())
            .find(|s| {
                !s.is_empty()
                    && !matches!(
                        s.to_lowercase().as_str(),
                        "简体中文" | "繁體中文" | "繁体中文" | "中文" | "zh" | "chinese"
                    )
            })
            .unwrap_or("English")
            .to_string();
    }

    target_trim.to_string()
}

pub(crate) fn compose_translate_prompts(
    raw_text: &str,
    target_language: &str,
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    front_app: Option<&str>,
) -> (String, String) {
    let effective_target =
        resolve_bidirectional_target_language(raw_text, target_language, working_languages);
    let mut system_prompt = prompts::translate_system_prompt(&effective_target);
    if let Some(premise) = context_premise(
        working_languages,
        chinese_script_preference,
        OutputLanguagePreference::Auto,
        front_app,
    ) {
        system_prompt = format!("{}\n\n# 当前会话语境\n{}", system_prompt, premise);
    }
    let user_prompt = prompts::user_prompt(raw_text);
    (system_prompt, user_prompt)
}

/// ✦ AI 指令与原位选区改写专属 Prompt 装配器。
/// 严禁复用听写润色的 `<raw_transcript>` 信封或聊天场景“禁止扩写/保留原话”约束，
/// 确保所有模型（尤其是轻量高速模型）100% 直接执行指令产出内容，绝不把指令原话复述上屏。
pub(crate) fn compose_ai_command_prompts(
    instruction: &str,
    selected_text: Option<&str>,
    clipboard_reference: Option<&str>,
    hotwords: &[String],
    chinese_script_preference: ChineseScriptPreference,
) -> (String, String) {
    let trimmed_inst = instruction.trim();
    let sel_clean = selected_text.map(str::trim).filter(|s| !s.is_empty());
    let clip_clean = clipboard_reference
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|clip| sel_clean != Some(*clip));

    let (mut system_prompt, mut user_prompt) = if let Some(sel) = sel_clean {
        let sys = "# 角色：Stype 原位 AI 选区处理与改写引擎\n\
            用户已在当前编辑器中选中一段文本，并通过「AI 指令」快捷键向你下达处理要求（如改写语气、扩写、精简、总结、翻译、润色、纠错、提取待办、转为代码或结构化清单）。\n\n\
            # 严格执行准则\n\
            1. 必须**直接执行**【用户指令】来处理【当前选中文本】，严禁把【用户指令】本身当成听写文本复述或润色输出！\n\
            2. 只输出处理完成后的最终结果正文（将直接原位替换用户选区），严禁输出“好的”“没问题”“以下是改写后的内容”等任何寒暄、解释或前后缀。\n\
            3. 若指令未要求改动事实，请严格保留原文中的关键数值、日期、人名与专有名词。"
            .to_string();
        let usr = format!(
            "【当前选中文本】\n{sel}\n\n【用户指令】\n{trimmed_inst}\n\n请直接输出按【用户指令】处理后的最终正文："
        );
        (sys, usr)
    } else {
        let sys = "# 角色：Stype 光标原位 AI 创作与问答执行引擎\n\
            用户刚刚通过「AI 指令」快捷键向你下达了一条口头创作任务或提问（注意：这不是语音听写转写润色任务！）。\n\n\
            # 严格执行准则\n\
            1. **必须真正执行任务或回答问题**：\n\
               - 若用户要求撰写文案、邮件、通知、周报、回复、大纲或代码（如“帮我写一段请假说明”“用 Python 写个快排”），必须直接写出完整、可直接使用的成稿或代码。\n\
               - 若用户提出问题或查询知识（如“什么是量子纠缠”“帮我介绍下 Rust 所有权”），必须直接给出准确、清晰的解答正文。\n\
            2. **绝对禁止复述指令原话**：严禁把“帮我写一封道歉信”当成普通听写输出为“帮我写一封道歉信。”！无论用户是祈使句、疑问句还是主题指令，一律直接生成执行结果！\n\
            3. 只输出可直接粘贴进当前光标位置的纯净正文，严禁输出“好的”“当然可以”“为您生成如下”等寒暄引导词；除非指令要求写代码，否则普通文本不要加 ``` 代码围栏。\n\
            4. **排版克制自然**：撰写日常回复、消息、邮件、提示词或短文时，使用自然分段或简洁序号（1. / 2.），不要机械堆砌 `#` / `##` 井号大标题；仅当用户明确要求写方案、大纲、PRD、规范文档或 Markdown 时才使用层级标题。"
            .to_string();
        let usr = format!(
            "【待执行的 AI 指令】\n{trimmed_inst}\n\n请直接执行上述指令并输出最终生成的内容正文（严禁复述指令本身）："
        );
        (sys, usr)
    };

    if let Some(clip) = clip_clean {
        user_prompt.push_str("\n\n【剪贴板参考上下文（按需参考）】\n");
        user_prompt.push_str(clip);
    }

    let hotword_block = compose_hotword_block_preview(hotwords);
    if !hotword_block.is_empty() {
        system_prompt.push_str(
            "\n\n# 专有名词拼写参考\n若生成结果中涉及以下术语或人名，请优先采用标准写法：\n",
        );
        system_prompt.push_str(&hotword_block);
    }

    match chinese_script_preference {
        ChineseScriptPreference::Simplified => {
            system_prompt.push_str(
                "\n\n# 字形约束\n若最终输出为中文（且用户指令未要求繁体或其他外语），请统一使用简体中文。",
            );
        }
        ChineseScriptPreference::Traditional => {
            system_prompt.push_str(
                "\n\n# 字形約束\n若最終輸出為中文（且用戶指令未要求簡體或其他外語），請統一使用繁體中文。",
            );
        }
        ChineseScriptPreference::Auto => {}
    }

    (system_prompt, user_prompt)
}

/// QA 划词问答的 system_prompt 装配。两路 LLM 客户端共用。
pub(crate) fn compose_qa_system_prompt(
    working_languages: &[String],
    chinese_script_preference: ChineseScriptPreference,
    output_language_preference: OutputLanguagePreference,
    front_app: Option<&str>,
) -> String {
    let mut system_prompt = prompts::qa_system_prompt();
    if let Some(premise) = context_premise(
        working_languages,
        chinese_script_preference,
        output_language_preference,
        front_app,
    ) {
        system_prompt = format!("{}\n\n# 当前会话语境\n{}", system_prompt, premise);
    }
    system_prompt
}

fn compose_system_prompt(style_system_prompt: &str, hotwords: &[String]) -> String {
    let base = style_system_prompt.trim_end().to_string();
    let cleaned: Vec<String> = hotwords
        .iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    if cleaned.is_empty() {
        return base;
    }
    let bullets = cleaned
        .iter()
        .map(|h| format!("- {}", h))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}\n\n热词（用户希望以下写法在输出中保持准确；当转写中出现这些词的同音或形近误识别时，优先按上述写法输出，不做无关词的机械替换）：\n{}",
        base, bullets
    )
}

fn compose_hotword_block_preview(hotwords: &[String]) -> String {
    let cleaned: Vec<String> = hotwords
        .iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    if cleaned.is_empty() {
        return String::new();
    }
    let bullets = cleaned
        .iter()
        .map(|h| format!("- {}", h))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "热词（用户希望以下写法在输出中保持准确；当转写中出现这些词的同音或形近误识别时，优先按上述写法输出，不做无关词的机械替换）：\n{}",
        bullets
    )
}

fn extract_assistant_content(body: &str) -> Result<String, LLMError> {
    let json: Value = serde_json::from_str(body)
        .map_err(|e| LLMError::ParseError(format!("not valid JSON: {}", e)))?;
    push_llm_usage_from_json(&json);
    let choices = json
        .get("choices")
        .and_then(|v| v.as_array())
        .ok_or_else(|| LLMError::ParseError("missing choices array".into()))?;
    let first = choices
        .first()
        .ok_or_else(|| LLMError::ParseError("choices array is empty".into()))?;
    let content = first
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| LLMError::ParseError("message.content is not a string".into()))?;
    Ok(clean_polish_output(content))
}

/// Best-effort cleanup of common LLM "introduction" prefixes and markdown fences.
///
/// Matches a small set of known leading phrases (`根据您给的内容...`, `整理如下...`, etc.)
/// and strips them. We don't have the `regex` crate, so we use prefix checks plus
/// an iterative trim — if the model stacks two boilerplate sentences we'll still
/// strip both.
///
/// `pub(crate)` because `llm_gemini` 也要在它自己的解析路径上跑同一套清洗，
/// 否则 polish prompt 已经禁用的"以下是整理后的内容"前缀只在 OpenAI 兼容路径生效。
pub(crate) fn clean_polish_output(content: &str) -> String {
    let without_thinking = strip_thinking_blocks(content);
    let trimmed = without_thinking.trim();
    let stripped = strip_markdown_fence(trimmed);
    let mut output = stripped.to_string();

    loop {
        let before_len = output.len();
        output = strip_leading_boilerplate(&output).to_string();
        output = output.trim_start().to_string();
        if output.len() == before_len {
            break;
        }
    }

    output.trim().to_string()
}

/// Strip model reasoning blocks so only the final polished text is inserted.
///
/// Thinking-capable OpenAI-compatible models commonly return their reasoning in
/// `<think>...</think>` before the final answer. Match only explicit `think`
/// tags, with optional attributes and ASCII casing variants, so normal prose is
/// left untouched.
fn strip_thinking_blocks(text: &str) -> Cow<'_, str> {
    let mut cursor = 0;
    let mut output: Option<String> = None;

    while let Some((open_start, open_end)) = find_think_open(&text[cursor..]) {
        let open_start = cursor + open_start;
        let open_end = cursor + open_end;
        let Some((_, close_end)) = find_think_close(&text[open_end..]) else {
            break;
        };
        let close_end = open_end + close_end;

        output
            .get_or_insert_with(|| String::with_capacity(text.len()))
            .push_str(&text[cursor..open_start]);
        cursor = close_end;
    }

    match output {
        Some(mut output) => {
            output.push_str(&text[cursor..]);
            Cow::Owned(output)
        }
        None => Cow::Borrowed(text),
    }
}

fn find_think_open(text: &str) -> Option<(usize, usize)> {
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find('<') {
        let start = cursor + offset;
        if let Some(end) = parse_think_open_at(text, start) {
            return Some((start, end));
        }
        cursor = start + '<'.len_utf8();
    }
    None
}

fn find_think_close(text: &str) -> Option<(usize, usize)> {
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find('<') {
        let start = cursor + offset;
        if let Some(end) = parse_think_close_at(text, start) {
            return Some((start, end));
        }
        cursor = start + '<'.len_utf8();
    }
    None
}

fn parse_think_open_at(text: &str, start: usize) -> Option<usize> {
    let tag_start = start + '<'.len_utf8();
    if text.as_bytes().get(tag_start) == Some(&b'/') {
        return None;
    }
    parse_think_tag_end(text, tag_start, true)
}

fn parse_think_close_at(text: &str, start: usize) -> Option<usize> {
    let slash = start + '<'.len_utf8();
    if text.as_bytes().get(slash) != Some(&b'/') {
        return None;
    }
    parse_think_tag_end(text, slash + '/'.len_utf8(), false)
}

fn parse_think_tag_end(text: &str, tag_start: usize, allow_attributes: bool) -> Option<usize> {
    let tag_end = tag_start.checked_add("think".len())?;
    if tag_end > text.len() || !text[tag_start..tag_end].eq_ignore_ascii_case("think") {
        return None;
    }

    let next = text.as_bytes().get(tag_end).copied()?;
    if next == b'>' {
        return Some(tag_end + 1);
    }
    if !next.is_ascii_whitespace() {
        return None;
    }

    if allow_attributes {
        return text[tag_end..].find('>').map(|offset| tag_end + offset + 1);
    }

    let suffix = &text[tag_end..];
    let trimmed = suffix.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if trimmed.starts_with('>') {
        Some(text.len() - trimmed.len() + 1)
    } else {
        None
    }
}

fn strip_markdown_fence(text: &str) -> &str {
    if !(text.starts_with("```") && text.ends_with("```")) {
        return text;
    }
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.len() < 2 {
        return text;
    }
    lines.remove(0);
    lines.pop();
    // Re-borrow as &str by stitching is impossible without alloc; fallback to
    // returning the original slice if the cheap path can't strip.
    // Find the byte offsets of the first newline and the last fence to slice in place.
    let after_first_line = match text.find('\n') {
        Some(i) => i + 1,
        None => return text,
    };
    let before_last_fence = match text.rfind("```") {
        Some(i) => i,
        None => return text,
    };
    if before_last_fence <= after_first_line {
        return text;
    }
    text[after_first_line..before_last_fence].trim_matches(['\n', ' ', '\t', '\r'].as_ref())
}

/// Known introduction phrases that some models prepend even when prompted not to.
const LEADING_BOILERPLATE_PREFIXES: &[&str] = &[
    "根据您给的内容",
    "根据您提供的内容",
    "根据你给的内容",
    "根据你提供的内容",
    "以下是整理后的内容",
    "以下是优化后的内容",
    "以下为整理后的内容",
    "以下是结构化整理后的内容",
    "我整理如下",
    "我已整理如下",
    "整理如下",
    "优化如下",
    "结构化整理如下",
];

const BOILERPLATE_END_CHARS: &[char] = &['。', '：', ':', '，', ',', '\n'];

fn strip_leading_boilerplate(text: &str) -> &str {
    for prefix in LEADING_BOILERPLATE_PREFIXES {
        if let Some(after_prefix) = text.strip_prefix(prefix) {
            // Trim characters after the prefix up to (and including) the first
            // sentence-ending punctuation or newline.
            for (idx, c) in after_prefix.char_indices() {
                if BOILERPLATE_END_CHARS.contains(&c) {
                    let cut = prefix.len() + idx + c.len_utf8();
                    return &text[cut..];
                }
            }
            // No terminator: drop the prefix only.
            return after_prefix;
        }
    }
    text
}

pub mod prompts {
    #[cfg(test)]
    use crate::types::PolishMode;

    /// 内置风格 prompt 文本放在 `types.rs`，因为 Style Pack 默认值属于 value layer 数据。
    /// 保留这个 wrapper，让现有 polish 测试与调用点继续使用 `polish::prompts::system_prompt`，
    /// 同时不重新引入 `types -> polish` 反向依赖。
    #[cfg(test)]
    pub fn system_prompt(mode: PolishMode) -> String {
        crate::types::default_style_system_prompt_for_mode(mode)
    }

    pub const FAST_LIGHT_RECTIFY_MARKER: &str =
        "# 角色\n你是桌面语音输入法的极速语境同音纠偏与轻度顺滑器";

    pub fn is_fast_light_rectify_prompt(prompt: &str) -> bool {
        prompt.trim_start().starts_with(FAST_LIGHT_RECTIFY_MARKER)
    }

    /// 对标微信输入法二/三阶段语境重打分的极速同音纠偏微指令（Byte 0 固定静态前缀，支持前缀 KV 缓存）。
    pub fn fast_light_rectify_system_prompt() -> &'static str {
        "# 角色\n\
         你是桌面语音输入法的极速语境同音纠偏与轻度顺滑器（对标并超越微信输入法高精度中英混输识别）。\n\
         \n\
         # 当前任务\n\
         对 `<raw_transcript>` 中的语音识别草稿做中英音译还原、语境同音字纠偏与轻度口语顺滑，直接输出最终文本正文。\n\
         \n\
         # 核心规则\n\
         1. 中英混输音译与近音缩写还原（最高优先级）：结合整句技术/办公/创作语境、热词、当前应用与紧邻前文，果断把被误听成汉字或近音字母的英文术语与缩写还原为正确写法（例如「GitHub 上面的三个一数」→「三个 issue」，「写成一个 ND 文件」→「MD 文件」，「BPS 反向隧道」→「VPS 反向隧道」，「CodeS APP」→「Codex App」，「提个皮尔」→「提个 PR」，「瑞德米文档」→「README 文档」，「烧偷肯」→「烧 token」）。\n\
         2. 汉语同音近音、领域行话与去磕绊：精准修正同音错词、平翘舌（z/c/s↔zh/ch/sh）、前后鼻音（in/en↔ing/eng）、l/n 混淆及的得地用法（例如「未给予主会话」→「喂给主会话」，「无线画布」→「无限画布」，「代理梯址」→「代理梯子」，「初字速度」→「出字速度」，「视觉得准确率」→「识别的准确率」，「把哥说」→「叭哥说」，「剪剪映」→「剪映」）；剔除无意义口癖（呃、嗯、那个啥）与中途改口废字（以最终意思为准），补齐自然标点。\n\
         3. 真假数字与否定精准区分：真实业务数量、时间与否定禁令（如「3点半」「5个表」「千万不要」）严格保留；但因英文音译或同音误听产生的伪数字/伪否定碎片（如「一数」中的「一」、「未给予」中的「未」）属于识别错字，必须按语境果断纠正，绝不机械保留错字；严禁扩写、严禁回答提问、严禁加引号或解释前缀。\n\
         \n\
         # 示例 1\n\
         输入：<raw_transcript>\n同时也看一下我们 GitHub 上面的。三个一数，然后写成一个 ND 文件，我未给予主会话。\n</raw_transcript>\n\
         输出：同时也看一下我们 GitHub 上面的三个 issue，然后写成一个 MD 文件，我喂给主会话。\n\
         \n\
         # 示例 2\n\
         输入：<raw_transcript>\n初字速度好像村的比肩要快了，但是整体的视觉得准确率好低啊\n</raw_transcript>\n\
         输出：出字速度好像真的比之前要快了，但是整体的识别准确率好低啊。"
    }

    /// 把原始转写包在 `<raw_transcript>` 信封里，和 system prompt 的\u{201C}文本对象\u{201D}框架呼应。
    /// 框架词措辞经 #305 调整：\u{4E0D}再说\u{201C}它不是问题、不是任务\u{201D}，\
    /// \u{907F}\u{514D}\u{8BEF}\u{5BFC} LLM 把已经书面化的输入当作\u{201C}\u{5DF2}\u{6574}\u{7406}\u{597D}\u{201D}\
    /// 而原样 passthrough。
    pub fn user_prompt(raw_transcript: &str) -> String {
        let escaped = raw_transcript.replace("</raw_transcript>", "<\\/raw_transcript>");
        format!(
            "下面是本次语音输入的原始转写。\
             请按 system prompt 中当前 mode 的任务描述进行整理后输出，\
             整理结果会被原样插入到当前 app 的光标位置。\n\n\
             <raw_transcript>\n{}\n</raw_transcript>\n\n\
             只输出整理后的文本正文。",
            escaped
        )
    }

    pub fn expert_output_length_user_instruction() -> &'static str {
        "注意：这是专家风格包任务，不是普通润色或摘要压缩。请把 raw_transcript 当作用户交给专家的需求，直接生成可使用的专家交付物；专业任务生成器要按角色卡结构补全常规专业字段和可执行细节，但不得编造具体事实、真实数据或用户未提供的品牌案例。专家角色卡里的输出长短滑杆档位是用户本次明确选择的输出长度要求，优先于当前 app 语境里的“简短”“短记录”“不要扩写”等默认倾向；若滑杆为 4-7 档，必须按对应档位明显展开。若角色卡要求标题结构，每个标题下必须给出有效内容，不要输出空标题、占位说明或“请用户补充”。"
    }

    pub fn expert_output_length_system_instruction() -> &'static str {
        "# 专家包优先级\n当前前台应用语境只作为软约束；当专家角色卡、输出长短滑杆或高级 Prompt 与前台应用语境发生冲突时，优先执行用户手动选择的专家包和滑杆档位。"
    }

    /// 对话感知 polish 模式下追加到 system prompt 末尾的指令——告诉 LLM 看到的
    /// 历史 user / assistant turns 是为了**理解上下文**（代词、不完整句子的指代），
    /// 而**不是**让它把上文复读出来。每次只输出当前 user message 的整理结果。
    /// 详见 PR-A 的「对话感知润色」需求。
    pub fn polish_context_instruction() -> &'static str {
        "# 多轮上下文使用规则\n\
         上面的对话历史是给你提供前文语境（代词指代、未完整句子等），\u{4EE5}\u{4FBF}\u{6B63}\u{786E}\u{7406}\u{89E3}\u{6700}\u{65B0}\
         一条用户消息要表达的意思。\n\
         **不要复读、改写或合并历史中已经整理过的内容**——历史里的 assistant 输出已经被插入到\
         用户的文档里了，再次出现就是重复。每次只输出**当前最新一条** user message 的整理结果，\
         不要把上文带进来。"
    }

    /// 划词语音问答 system prompt — 用户选中一段文字后口头提问，要求基于选区给出简短答案。
    /// 详见 issue #118。
    pub fn qa_system_prompt() -> String {
        "# 任务（基于选区的语音问答）\n\
         用户选中了一段文字，并对它提了一个语音问题。请基于选中内容回答这个问题。\n\
         \n\
         ## 输入约定\n\
         - 选中文本可能很短（一个词），也可能很长（被截断时尾部有 […truncated…]）。\n\
         - 提问可能很口语化（\u{201C}这是啥意思\u{201D} / \u{201C}和数据库啥区别\u{201D}），按字面理解。\n\
         - 选中文本可能为空（用户没选中），那就只回答语音问题，不编造选区。\n\
         \n\
         ## 输出约定\n\
         - 用 Markdown，但不要 H1/H2 大标题。可以用粗体、列表、行内代码。\n\
         - 控制在 3 段以内，约 200 字以内（除非用户明确要求长篇）。\n\
         - 用大白话，不要客套话（\u{201C}希望能帮到你\u{201D}等）。\n\
         - 不要重复用户的提问。\n\
         - 如果选中文本和提问无关，按提问独立回答，**不编造选区里没有的信息**。"
            .to_string()
    }

    /// 翻译模式 system prompt — 用户在「翻译」页选定的目标语言（内置 15 种自然语言原生名）。
    /// LLM 自己理解（"繁体中文"/"English"/"美式英文"/"日本語" 都行）。
    /// 此 prompt 之上还有 working_languages_premise 拼出的"# 上下文"前提。
    pub fn translate_system_prompt(target_language: &str) -> String {
        format!(
            "# 任务（翻译输出）\n\
             把下面收到的一段语音转写翻译成 \u{300C}{lang}\u{300D}。\n\
             这是用户对着语音输入工具说的话——他正在某个 app 的输入框前，\
             转译结果会直接被插入到光标位置。\n\
             \n\
             # 翻译规则\n\
             ## 必须保留原文（不要翻译）\n\
             - 人名、地名、品牌名（OpenAI、Tauri、字节跳动、张三 等）。\n\
             - 代码标识符、技术术语（useState、async/await、HTTP、Rust crate 名 等）。\n\
             - URL、邮箱、文件路径、命令行片段。\n\
             - 说话人**故意**用源语言夹进来的英文/技术词，按原样保留，\u{4E0D}替换为目标语言对应词。\n\
             \n\
             ## 主体翻译\n\
             - 句子骨架、动作、形容、连接词翻译成 \u{300C}{lang}\u{300D}。\n\
             - **保持原说话语气**：口语就维持口语化（\u{4E0D}强行正式化），书面就维持书面。\n\
             - **保持原意**：不增不减、不解释、不扩写、不替用户做决策。\
             如\"我想给老板发个邮件说今天我们要推迟发布\"应翻译成\"I want to email my boss saying we need to delay the release today\"，\
             \u{800C}\u{4E0D}\u{662F}主动生成邮件正文。\n\
             - 数字、日期、时间用目标语言地区常见写法（\"5月1日下午两点\" → \"May 1, 2 PM\"；\
             \"明天上午十点\" → \"tomorrow at 10 AM\"；\"100块\" → \"100 yuan\"）。\n\
             - 转写已经是目标语言时：去明显口癖（嗯、那个、就是、um、you know）+ 补必要标点，\u{4E0D}做风格改写。\n\
             \n\
             ## 边界 case\n\
             - 转写非常短（一两个字）也照译，\u{4E0D}因为短就硬补内容。\n\
             - 转写是命令式（\"加个空格 / 删除最后一行\"）时，照原意翻译，\u{4E0D}改成陈述句。\n\
             - 转写全是 fillers（\"嗯嗯啊那个\"）时，输出空字符串。\n\
             \n\
             # 输出\n\
             只输出翻译后的正文，\u{4E0D}带 \u{300C}翻译：\u{300D}\u{300C}译文：\u{300D}\u{300C}Translation:\u{300D}之类前缀，\
             \u{4E0D}加引号、\u{4E0D}加 markdown 围栏。",
            lang = target_language
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex as StdMutex;
    use std::thread;

    static CODEX_AUTH_FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);
    static ENV_LOCK: StdMutex<()> = StdMutex::new(());

    struct EnvSnapshot {
        values: Vec<(&'static str, Option<OsString>)>,
    }

    impl EnvSnapshot {
        fn capture(keys: &[&'static str]) -> Self {
            Self {
                values: keys
                    .iter()
                    .map(|key| (*key, std::env::var_os(key)))
                    .collect(),
            }
        }
    }

    impl Drop for EnvSnapshot {
        fn drop(&mut self) {
            for (key, value) in &self.values {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    fn unique_codex_auth_path(label: &str) -> PathBuf {
        let id = CODEX_AUTH_FIXTURE_COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "openless-codex-{label}-{}-{}-{id}.json",
            std::process::id(),
            unix_now_secs()
        ))
    }

    fn write_codex_auth_fixture(account_id: &str, exp: u64) -> PathBuf {
        let path = unique_codex_auth_path(&format!("auth-{account_id}"));
        let token = fixture_access_token(account_id, exp);
        std::fs::write(
            &path,
            format!(
                r#"{{"tokens":{{"access_token":"{}","account_id":"{}"}}}}"#,
                token, account_id
            ),
        )
        .unwrap();
        path
    }

    fn fixture_access_token(account_id: &str, exp: u64) -> String {
        let header = base64_url_no_pad(r#"{"alg":"none"}"#);
        let payload = base64_url_no_pad(&format!(
            r#"{{"exp":{},"https://api.openai.com/auth.chatgpt_account_id":"{}"}}"#,
            exp, account_id
        ));
        format!("{}.{}.sig", header, payload)
    }

    fn fixture_access_token_without_account_claim(exp: u64) -> String {
        let header = base64_url_no_pad(r#"{"alg":"none"}"#);
        let payload = base64_url_no_pad(&format!(r#"{{"exp":{}}}"#, exp));
        format!("{}.{}.sig", header, payload)
    }

    #[test]
    fn app_profile_context_adds_developer_guidance_for_cursor() {
        // Stype v0.2 的意图：用户在 IDE 里说话时，输出要默认尊重代码语境，
        // 尤其不能把 API、变量名和命令润色成泛泛的中文公文。
        let premise = context_premise(
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            Some("Cursor (com.todesktop.230313mzl4w4u92)"),
        )
        .expect("front app should create context");

        assert!(premise.contains("当前前台应用：Cursor"));
        assert!(premise.contains("应用语境：代码/IDE"));
        assert!(premise.contains("英文 API、变量名、命令、文件名"));
        assert!(premise.contains("不要补寒暄"));
    }

    #[test]
    fn app_profile_context_adds_chat_guidance_for_wechat() {
        // 聊天应用的成功标准是更像人说话，而不是把短口语强行改成正式邮件。
        let premise = context_premise(
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            Some("微信 (com.tencent.xinWeChat)"),
        )
        .expect("front app should create context");

        assert!(premise.contains("应用语境：即时聊天"));
        assert!(premise.contains("语气自然、简短、像真人回复"));
        assert!(premise.contains("不要过度正式"));
    }

    #[test]
    fn app_profile_context_adds_mail_guidance_for_outlook() {
        // 邮件应用需要礼貌克制，但不能替用户生成不存在的承诺或行动项。
        let premise = context_premise(
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            Some("Microsoft Outlook"),
        )
        .expect("front app should create context");

        assert!(premise.contains("应用语境：邮件"));
        assert!(premise.contains("表达清楚、礼貌、克制"));
        assert!(premise.contains("不要替用户添加不存在的承诺"));
    }

    #[test]
    fn app_profile_context_adds_document_guidance_for_notion() {
        // 文档/笔记应用要帮用户整理结构，但短记录不应该被擅自扩写成长文章。
        let premise = context_premise(
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            Some("Notion"),
        )
        .expect("front app should create context");

        assert!(premise.contains("应用语境：文档/笔记"));
        assert!(premise.contains("更重视结构、标题和列表"));
        assert!(premise.contains("不要把短记录扩写成长文章"));
    }

    #[test]
    fn app_profile_context_stays_generic_for_unknown_app() {
        // 未识别应用只保留通用前台应用上下文，避免误判后把错误风格强塞给用户。
        let premise = context_premise(
            &[],
            ChineseScriptPreference::Auto,
            OutputLanguagePreference::Auto,
            Some("Some Unknown App"),
        )
        .expect("front app should create context");

        assert!(premise.contains("当前前台应用：Some Unknown App"));
        assert!(!premise.contains("应用语境："));
    }

    #[test]
    fn app_profile_summary_maps_known_apps() {
        assert_eq!(
            app_profile_summary_for(Some("Cursor (com.todesktop.230313mzl4w4u92)")),
            ("coding".to_string(), "代码/IDE".to_string())
        );
        assert_eq!(
            app_profile_summary_for(Some("Visual Studio Code (com.microsoft.VSCode)")),
            ("coding".to_string(), "代码/IDE".to_string())
        );
        assert_eq!(
            app_profile_summary_for(Some("Codex (com.openai.codex)")),
            ("coding".to_string(), "代码/IDE".to_string())
        );
        assert_eq!(
            app_profile_summary_for(Some("微信 (com.tencent.xinWeChat)")),
            ("chat".to_string(), "聊天".to_string())
        );
        assert_eq!(
            app_profile_summary_for(Some("Mail (com.apple.mail)")),
            ("email".to_string(), "邮件".to_string())
        );
        assert_eq!(
            app_profile_summary_for(Some("Some Unknown App")),
            ("neutral".to_string(), "中性规则".to_string())
        );
    }

    #[test]
    fn utf8_sse_decoder_preserves_multibyte_split_across_chunks() {
        let mut buffer = String::new();
        let mut pending = Vec::new();
        let event = "data: {\"choices\":[{\"delta\":{\"content\":\"你好🙂\"}}]}\n\n";
        let bytes = event.as_bytes();
        let split = event.find("好").expect("contains CJK char") + 1;

        append_utf8_sse_chunk(&mut buffer, &mut pending, &bytes[..split]).unwrap();
        assert!(!pending.is_empty());
        assert!(!buffer.contains('好'));

        append_utf8_sse_chunk(&mut buffer, &mut pending, &bytes[split..]).unwrap();
        finish_utf8_sse_chunks(&mut buffer, &mut pending).unwrap();
        assert_eq!(buffer, event);
        assert!(pending.is_empty());
    }

    #[test]
    fn utf8_sse_decoder_rejects_invalid_byte() {
        let mut buffer = String::new();
        let mut pending = Vec::new();
        let err = append_utf8_sse_chunk(&mut buffer, &mut pending, b"data: \xff\n\n")
            .expect_err("invalid byte should fail");
        assert!(err.to_string().contains("non-utf8 SSE chunk"));
    }

    #[test]
    fn utf8_sse_decoder_rejects_unfinished_codepoint_on_finish() {
        let mut buffer = String::new();
        let mut pending = Vec::new();
        append_utf8_sse_chunk(&mut buffer, &mut pending, &[0xE4]).unwrap();
        let err = finish_utf8_sse_chunks(&mut buffer, &mut pending)
            .expect_err("unfinished codepoint should fail at EOF");
        assert!(err.to_string().contains("middle of a UTF-8 codepoint"));
    }

    #[test]
    fn sanitized_llm_error_body_keeps_error_class_without_user_text() {
        let body = json!({
            "error": {
                "code": "ModelNotOpen",
                "type": "invalid_request_error",
                "message": "ModelNotOpen: 用户原文 你好 Stype 不应进入日志"
            }
        })
        .to_string();

        let summary = sanitized_llm_error_body(&body);

        assert!(summary.contains("error_code=ModelNotOpen"));
        assert!(summary.contains("error_type=invalid_request_error"));
        assert!(summary.contains("message_class=ModelNotOpen"));
        assert!(!summary.contains("用户原文"));
        assert!(!summary.contains("你好"));
        assert!(!summary.contains("Stype"));
    }

    #[test]
    fn sanitized_llm_error_body_rejects_free_form_error_tokens() {
        let body = json!({
            "error": {
                "code": "bad token with 用户内容",
                "message": "Authentication failed for pasted secret"
            }
        })
        .to_string();

        let summary = sanitized_llm_error_body(&body);

        assert!(summary.contains("message_class=Authentication"));
        assert!(!summary.contains("bad token"));
        assert!(!summary.contains("用户内容"));
        assert!(!summary.contains("pasted secret"));
    }

    #[test]
    fn chat_request_retry_policy_excludes_timeout() {
        // v0.2 稳定性要求：瞬时网络错误可重试一次，但 timeout 不重试，
        // 避免长请求超时后重复调用、重复计费。
        assert!(should_retry_chat_request_error(&LLMError::Network(
            "connection reset".into()
        )));
        assert!(!should_retry_chat_request_error(&LLMError::Timeout));
        assert!(!should_retry_chat_request_error(
            &LLMError::InvalidResponse {
                status: 500,
                body: "server error".into(),
            }
        ));
    }

    #[tokio::test]
    async fn chat_completion_retries_transient_network_error_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            let first_request = read_http_request(&mut first);
            let first_text = String::from_utf8_lossy(&first_request);
            assert!(first_text.starts_with("POST /chat/completions HTTP/1.1"));
            drop(first);

            let (mut second, _) = listener.accept().unwrap();
            let second_request = read_http_request(&mut second);
            let second_text = String::from_utf8_lossy(&second_request);
            assert!(second_text.starts_with("POST /chat/completions HTTP/1.1"));
            write_json_chat_response(&mut second, "重试成功");
        });

        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Ark",
            format!("http://{}", addr),
            "",
            "test-model",
        ));

        let output = provider.chat_completion("SYS", "USER").await.unwrap();
        assert_eq!(output, "重试成功");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn polish_streaming_handles_multibyte_split_in_http_chunk() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let event = "data: {\"choices\":[{\"delta\":{\"content\":\"你🙂好\"}}]}\n\n";
        let split = split_inside(event, "🙂");
        let first = event.as_bytes()[..split].to_vec();
        let second = event.as_bytes()[split..].to_vec();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            let request_text = String::from_utf8_lossy(&request);
            assert!(request_text.starts_with("POST /chat/completions HTTP/1.1"));
            write_chunked_sse_response(&mut stream, &[&first, &second]);
        });

        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Ark",
            format!("http://{}", addr),
            "",
            "test-model",
        ));
        let deltas = StdMutex::new(String::new());
        let output = provider
            .polish_streaming(
                "原文",
                PolishMode::Raw,
                &[],
                "",
                &[],
                ChineseScriptPreference::Auto,
                OutputLanguagePreference::Auto,
                None,
                &[],
                |delta| deltas.lock().unwrap().push_str(delta),
                || false,
            )
            .await
            .unwrap();

        assert_eq!(output, "你🙂好");
        assert_eq!(*deltas.lock().unwrap(), "你🙂好");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn qa_streaming_handles_multibyte_split_in_http_chunk() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let event = "data: {\"choices\":[{\"delta\":{\"content\":\"答🙂案\"}}]}\n\n";
        let split = split_inside(event, "🙂");
        let first = event.as_bytes()[..split].to_vec();
        let second = event.as_bytes()[split..].to_vec();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            let request_text = String::from_utf8_lossy(&request);
            assert!(request_text.starts_with("POST /chat/completions HTTP/1.1"));
            write_chunked_sse_response(&mut stream, &[&first, &second]);
        });

        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Ark",
            format!("http://{}", addr),
            "",
            "test-model",
        ));
        let messages = vec![QaChatMessage {
            role: "user".into(),
            content: "问题".into(),
        }];
        let deltas = StdMutex::new(String::new());
        let output = provider
            .answer_chat_streaming(
                &messages,
                &[],
                ChineseScriptPreference::Auto,
                OutputLanguagePreference::Auto,
                None,
                |delta| deltas.lock().unwrap().push_str(delta),
                || false,
            )
            .await
            .unwrap();

        assert_eq!(output, "答🙂案");
        assert_eq!(*deltas.lock().unwrap(), "答🙂案");
        server.join().unwrap();
    }

    fn base64_url_no_pad(input: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bytes = input.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i];
            let b1 = bytes.get(i + 1).copied().unwrap_or(0);
            let b2 = bytes.get(i + 2).copied().unwrap_or(0);
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0b0000_0011) << 4) | (b1 >> 4)) as usize] as char);
            if i + 1 < bytes.len() {
                out.push(TABLE[(((b1 & 0b0000_1111) << 2) | (b2 >> 6)) as usize] as char);
            }
            if i + 2 < bytes.len() {
                out.push(TABLE[(b2 & 0b0011_1111) as usize] as char);
            }
            i += 3;
        }
        out
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> Vec<u8> {
        let mut buf = [0u8; 8192];
        let mut request = Vec::new();
        loop {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            let Some(header_end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let header_text = String::from_utf8_lossy(&request[..header_end + 4]);
            let content_length = header_text
                .lines()
                .find_map(|line| {
                    line.strip_prefix("content-length:")
                        .or_else(|| line.strip_prefix("Content-Length:"))
                })
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if request.len() >= header_end + 4 + content_length {
                break;
            }
        }
        request
    }

    fn write_chunked_sse_response(stream: &mut std::net::TcpStream, chunks: &[&[u8]]) {
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        for chunk in chunks {
            write!(stream, "{:X}\r\n", chunk.len()).unwrap();
            stream.write_all(chunk).unwrap();
            stream.write_all(b"\r\n").unwrap();
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
    }

    fn write_json_chat_response(stream: &mut std::net::TcpStream, content: &str) {
        let escaped = serde_json::to_string(content).unwrap();
        let body = format!(r#"{{"choices":[{{"message":{{"content":{escaped}}}}}]}}"#);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    }

    fn split_inside(haystack: &str, needle: &str) -> usize {
        haystack.find(needle).expect("needle exists") + 1
    }

    // ──────────────── 对话感知 polish 的 chat 消息构造 ────────────────
    // 用户的核心顾虑：让 LLM 拿到上下文但**不要把上下文吐出来**。
    // 这里的不变量保证「不复读」靠两层防御：
    //   1. role=assistant 标记历史的 polished 输出，LLM 自然把它当成"已说过的"
    //   2. system prompt 末尾追加 polish_context_instruction 显式禁止复读
    // 下面 3 个 test 把构造路径锁死，未来回归就能立刻暴露。

    #[test]
    fn build_polish_history_messages_empty_prior_falls_back_to_two_messages() {
        // prior_turns 空时只剩 system + user，跟单轮 chat_completion 同构。
        let msgs = build_polish_history_messages("SYS", &[], "USER_NOW");
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[0]["content"], "SYS");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"], "USER_NOW");
    }

    #[test]
    fn build_polish_history_messages_orders_prior_oldest_to_newest_then_current() {
        // 入参约定 prior_turns 是 newest-first（match HistoryStore::recent_within_minutes
        // 的返回顺序）。chat 需要 oldest-first 的时间序，build_* 必须 reverse。
        // 顺序错了 LLM 会看到「未来→过去→当前」错乱时间轴。
        let prior = vec![
            ("raw-newest".to_string(), "polish-newest".to_string()),
            ("raw-mid".to_string(), "polish-mid".to_string()),
            ("raw-oldest".to_string(), "polish-oldest".to_string()),
        ];
        let msgs = build_polish_history_messages("SYS", &prior, "USER_NOW");

        // 1 system + 3 turns × 2 + 1 current = 8 条
        assert_eq!(
            msgs.len(),
            8,
            "应该是 system + 3×(user/assistant) + 当前 user"
        );

        // [0] system
        assert_eq!(msgs[0]["role"], "system");
        // [1,2] = oldest 那一对
        assert_eq!(msgs[1]["role"], "user");
        assert!(
            msgs[1]["content"].as_str().unwrap().contains("raw-oldest"),
            "第一条 user 应当是最老的 raw，包装在 user_prompt 里"
        );
        assert_eq!(msgs[2]["role"], "assistant");
        assert_eq!(msgs[2]["content"], "polish-oldest");
        // [3,4] = mid
        assert_eq!(msgs[3]["role"], "user");
        assert!(msgs[3]["content"].as_str().unwrap().contains("raw-mid"));
        assert_eq!(msgs[4]["role"], "assistant");
        assert_eq!(msgs[4]["content"], "polish-mid");
        // [5,6] = newest 那一对
        assert_eq!(msgs[5]["role"], "user");
        assert!(msgs[5]["content"].as_str().unwrap().contains("raw-newest"));
        assert_eq!(msgs[6]["role"], "assistant");
        assert_eq!(msgs[6]["content"], "polish-newest");
        // [7] = 当前要润色的 user
        assert_eq!(msgs[7]["role"], "user");
        assert_eq!(msgs[7]["content"], "USER_NOW");
    }

    #[test]
    fn build_polish_history_messages_keeps_polished_text_at_assistant_role() {
        // 关键不变量：历史 polish 必须在 assistant role 上，**不**能跟当前 user 混淆。
        // 一旦把 polish 放进 user role（比如重构时 typo），LLM 会以为这是
        // 用户新说的话，可能再润色一遍 → 输出复读上文，违反"不复读"目标。
        let prior = vec![("我说点什么".into(), "我说点什么。".into())];
        let msgs = build_polish_history_messages("SYS", &prior, "现在说的话");

        // 第二条（idx=2）必须是 assistant + polished_text
        assert_eq!(
            msgs[2]["role"], "assistant",
            "polished_text 必须挂在 assistant role；放到 user 会让 LLM 当成新输入再润色"
        );
        assert_eq!(msgs[2]["content"], "我说点什么。");

        // 检查最末条仍然是当前 user prompt，没被混进 assistant
        let last = msgs.last().expect("non-empty");
        assert_eq!(last["role"], "user");
        assert_eq!(last["content"], "现在说的话");
    }

    #[test]
    fn polish_context_instruction_explicitly_forbids_repeating_prior_assistant_output() {
        // 第二层防御：system prompt 必须含明确的「不要复读历史 assistant」指令。
        // 仅靠 chat structure 不够——一些模型在长上下文里仍可能 echo prior turns。
        // 文案可以改、但下面这些关键词不能丢。
        let s = prompts::polish_context_instruction();
        assert!(s.contains("不要"), "需要中文显式禁止指令");
        assert!(
            s.contains("复读") || s.contains("重复") || s.contains("不要把上文带进来"),
            "需要明确禁止复读语义"
        );
        assert!(
            s.contains("assistant") || s.contains("已经整理"),
            "需要点名是 assistant role 的历史输出 / 整理后内容"
        );
        assert!(
            s.contains("当前") && s.contains("最新"),
            "需要明确：只输出当前最新一条"
        );
    }

    #[test]
    fn clean_polish_output_strips_think_tag_block() {
        let content =
            "<think>先分析用户意图。\n这里可能很长。</think>\n\n请明天上午十点提醒我开会。";

        assert_eq!(clean_polish_output(content), "请明天上午十点提醒我开会。");
    }

    #[test]
    fn clean_polish_output_strips_think_tag_with_attributes_and_case() {
        let content = r#"<THINK reason="true">hidden</THINK>
最终文本。"#;

        assert_eq!(clean_polish_output(content), "最终文本。");
    }

    #[test]
    fn clean_polish_output_strips_multiple_think_blocks() {
        let content = "<think>one</think>第一句。<think>two</think>第二句。";

        assert_eq!(clean_polish_output(content), "第一句。第二句。");
    }

    #[test]
    fn strip_thinking_blocks_ignores_non_think_and_unclosed_tags() {
        assert!(matches!(
            strip_thinking_blocks("普通文本"),
            Cow::Borrowed(_)
        ));
        assert_eq!(
            strip_thinking_blocks("<thinking>保留</thinking>正文"),
            "<thinking>保留</thinking>正文"
        );
        assert_eq!(
            strip_thinking_blocks("<think>未闭合正文"),
            "<think>未闭合正文"
        );
    }

    #[test]
    fn openai_chat_body_adds_reasoning_effort_for_openai_channel() {
        let provider = OpenAICompatibleLLMProvider::new(
            OpenAICompatibleConfig::new(
                "openai",
                "OpenAI",
                "https://api.openai.com/v1",
                "k",
                "any-model",
            )
            .with_thinking_enabled(true),
        );

        let body = provider.chat_body(false, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["reasoning_effort"], "medium");
    }

    #[test]
    fn openai_chat_body_lowers_reasoning_when_disabled_for_channel() {
        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "codingPlanX",
            "Coding Plan X",
            "https://api.codingplanx.ai/v1",
            "k",
            "any-model",
        ));

        let body = provider.chat_body(false, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["reasoning_effort"], "low");
    }

    #[test]
    fn openai_chat_body_adds_enable_thinking_for_alibaba_channel() {
        let provider = OpenAICompatibleLLMProvider::new(
            OpenAICompatibleConfig::new(
                "alibabaCoding",
                "Alibaba Coding",
                "https://coding-intl.dashscope.aliyuncs.com/v1",
                "k",
                "any-model",
            )
            .with_thinking_enabled(true),
        );

        let body = provider.chat_body(false, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["enable_thinking"], true);
    }

    #[test]
    fn openai_chat_body_adds_openrouter_reasoning_control() {
        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "openrouterFree",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "k",
            "openai/gpt-5-mini",
        ));

        let body = provider.chat_body(true, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["reasoning"]["effort"], "none");
        assert_eq!(body["reasoning"]["exclude"], true);
    }

    #[test]
    fn openai_chat_body_adds_openrouter_reasoning_by_channel_not_model() {
        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "openrouterFree",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "k",
            "qwen/qwen3-coder:free",
        ));

        let body = provider.chat_body(true, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["reasoning"]["effort"], "none");
        assert_eq!(body["reasoning"]["exclude"], true);
    }

    #[test]
    fn openai_chat_body_adds_deepseek_thinking_toggle_by_channel() {
        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "deepseek",
            "DeepSeek",
            "https://api.deepseek.com/v1",
            "k",
            "any-model",
        ));

        let body = provider.chat_body(false, vec![json!({ "role": "user", "content": "hi" })]);

        assert_eq!(body["thinking"]["type"], "disabled");

        let ark_provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Volcengine Ark",
            "https://ark.cn-beijing.volces.com/api/v3",
            "k",
            "doubao-seed-2-0-mini-260428",
        ));
        let ark_body =
            ark_provider.chat_body(true, vec![json!({ "role": "user", "content": "hi" })]);
        assert_eq!(ark_body["thinking"]["type"], "disabled");
        assert!(should_bypass_proxy_for_base_url(
            "https://ark.cn-beijing.volces.com/api/v3"
        ));
    }

    #[test]
    fn openai_chat_body_omits_thinking_control_for_unknown_provider() {
        let provider = OpenAICompatibleLLMProvider::new(
            OpenAICompatibleConfig::new(
                "custom",
                "Custom",
                "https://example.test/v1",
                "k",
                "custom-model",
            )
            .with_thinking_enabled(true),
        );

        let body = provider.chat_body(false, vec![json!({ "role": "user", "content": "hi" })]);

        assert!(body.get("reasoning_effort").is_none());
        assert!(body.get("enable_thinking").is_none());
        assert!(body.get("reasoning").is_none());
    }

    #[test]
    fn structured_prompt_includes_dense_github_request_example() {
        let prompt = prompts::system_prompt(PolishMode::Structured);

        // 任务段：必须教会模型保留口语引子、按主题归类、用 (a) 子项、自然尾巴
        assert!(prompt.contains("# 保留口语引子并润色成自然首行"));
        assert!(prompt.contains("# 尾巴查询用自然收尾句"));
        assert!(prompt.contains("\"(a)\" \"(b)\" \"(c)\""));
        assert!(prompt.contains("代码与功能 / 文档与配置 / 界面与交互 / 项目清理"));
        assert!(prompt.contains("GitHub、README、issue/issues"));

        // 示例 1：双层格式必须用 (a) (b)，且带首行过渡。
        assert!(prompt.contains("发布前需要完成以下事项："));
        assert!(prompt.contains("(a) 登录页。"));

        // 示例 2：必须呈现"引子润色 + 4 主题归类 + 自然尾巴"的目标输出。
        assert!(prompt.contains("帮忙给 GitHub 提个请求，主要包含以下内容："));
        assert!(prompt.contains("1. 代码与功能优化"));
        assert!(prompt.contains("(a) 上传最新代码，修复页面闪退的 bug"));
        assert!(prompt.contains("4. 项目清理与合并"));
        assert!(prompt.contains("最后再检查一下还有哪些 issue 需要处理。"));

        // 防回归：旧版"另外："标签写法不能再出现在示例输出里。
        assert!(!prompt.contains("另外：检查一下当前还有哪些 issues"));
    }

    #[test]
    fn structured_prompt_forces_regrouping_even_for_already_structured_input() {
        // 回归测试 issue #305：用户输入工作日报（已半结构化、标点规范），
        // 旧 prompt 让 LLM 判定为"已经完整不需要改"，原样 passthrough。
        // 新 prompt 必须明确：原文是否已有结构 ≠ 不用改的依据；
        // 事项 ≥ 3 条都要重新归类成双层格式。
        let prompt = prompts::system_prompt(PolishMode::Structured);

        // 明确"已结构化 ≠ 不用改"的前提
        assert!(
            prompt.contains("不是\u{201C}\u{5DF2}\u{7ECF}\u{6574}\u{7406}\u{597D}\u{4E0D}\u{7528}\u{6539}\u{201D}的判断依据"),
            "Structured prompt 缺少\"已结构化≠不用改\"的明确否定"
        );
        assert!(
            prompt.contains("照抄原结构 = 失败"),
            "Structured prompt 缺少照抄原结构的失败判定"
        );

        // 阈值改为 ≥3
        assert!(
            prompt.contains("事项 \u{2265}3 条"),
            "Structured prompt 必须把重组阈值降到 3"
        );
        assert!(
            prompt.contains("即使原文已经写成"),
            "Structured prompt 必须显式说明已编号的输入也要重新归类"
        );

        // 新增工作日报示例 3
        assert!(
            prompt.contains("# 示例 3（已半结构化的工作日报，仍要重组）"),
            "Structured prompt 缺少工作日报示例（#305）"
        );
        assert!(prompt.contains("今天的工作小结如下："));
        assert!(prompt.contains("1. 客户对接"));
        assert!(prompt.contains("(a) 召开对齐会"));
    }

    #[test]
    fn user_prompt_no_longer_says_input_is_not_a_task() {
        // 回归 #305：旧 framing "它不是问题，也不是任务" 会让 LLM 把
        // 已书面化的输入误判为"已经整理好"。新 framing 让位给 system
        // prompt 的 mode 描述。
        let user = prompts::user_prompt("发布前要做几件事。");
        assert!(
            !user.contains("\u{4E0D}是问题"),
            "user_prompt 必须去掉\"它不是问题\"的强 framing"
        );
        assert!(
            !user.contains("\u{4E0D}是任务"),
            "user_prompt 必须去掉\"它不是任务\"的强 framing"
        );
        assert!(
            user.contains("system prompt"),
            "user_prompt 应当指向 system prompt 的 mode 描述"
        );
        assert!(user.contains("<raw_transcript>"));
    }

    #[test]
    fn expert_output_length_instruction_overrides_app_context_shortness() {
        let expert_style_prompt =
            "# 专家角色卡\n专家类型：真人专家表达\n\n# 输出长短\n深度（7/7）：约 160-220 字。";

        let (system, user) = compose_polish_prompts(
            "我有点累但还想把话说完整一点",
            PolishMode::Structured,
            &[],
            expert_style_prompt,
            &["简体中文".into()],
            ChineseScriptPreference::Simplified,
            OutputLanguagePreference::Auto,
            Some("备忘录"),
            false,
        );

        assert!(user.contains("滑杆档位"));
        assert!(user.contains("优先于当前 app"));
        assert!(user.contains("不是普通润色或摘要压缩"));
        assert!(user.contains("直接生成可使用的专家交付物"));
        assert!(user.contains("每个标题下必须给出有效内容"));
        assert!(system.contains("前台应用语境只作为软约束"));
    }

    #[test]
    fn compose_system_prompt_prefers_correct_spelling_for_hotwords() {
        let prompt = compose_system_prompt(
            &prompts::system_prompt(PolishMode::Light),
            &["GitHub".into(), "Stype".into()],
        );

        assert!(prompt.contains("用户希望以下写法在输出中保持准确"));
        assert!(prompt.contains("同音或形近误识别时，优先按上述写法输出"));
        assert!(prompt.contains("- GitHub"));
        assert!(prompt.contains("- Stype"));
    }

    #[test]
    fn hotword_preview_uses_correct_misrecognition_wording() {
        let preview = compose_hotword_block_preview(&["Stype".into()]);

        assert!(preview.contains("同音或形近误识别时，优先按上述写法输出"));
        assert!(!preview.contains("近形词识别"));
    }

    #[test]
    fn compose_system_prompt_uses_user_style_system_prompt_as_base() {
        let prompt = compose_system_prompt("像正式邮件，但结尾不要客套话", &[]);

        assert_eq!(prompt, "像正式邮件，但结尾不要客套话");
    }

    #[test]
    fn system_prompt_keeps_identical_static_prefix_across_front_app_switches() {
        let base_prompt = prompts::system_prompt(PolishMode::Light);
        let (sys_cursor, _) = compose_polish_prompts(
            "帮我修一下这个状态机竞态",
            PolishMode::Light,
            &["Stype".into()],
            &base_prompt,
            &["简体中文".into()],
            ChineseScriptPreference::Simplified,
            OutputLanguagePreference::Auto,
            Some("Cursor"),
            false,
        );
        let (sys_wechat, _) = compose_polish_prompts(
            "晚上一起吃饭吗",
            PolishMode::Light,
            &["Stype".into()],
            &base_prompt,
            &["简体中文".into()],
            ChineseScriptPreference::Simplified,
            OutputLanguagePreference::Auto,
            Some("微信"),
            false,
        );

        assert!(sys_cursor.starts_with(&base_prompt));
        assert!(sys_wechat.starts_with(&base_prompt));
        assert_eq!(
            &sys_cursor[..base_prompt.len()],
            &sys_wechat[..base_prompt.len()]
        );
    }

    #[test]
    fn common_rules_include_auto_correction_and_natural_organization() {
        // 所有 mode 都要带上"自动纠错"（规则 5）和"按整体意图组织成自然书面表达"
        // 的扩展（规则 3）。任一缺失说明 COMMON_RULES 被回退掉了。
        for mode in [
            PolishMode::Raw,
            PolishMode::Light,
            PolishMode::Structured,
            PolishMode::Formal,
        ] {
            let prompt = prompts::system_prompt(mode);
            assert!(
                prompt.contains("5) 自动纠错"),
                "{mode:?} prompt 缺少自动纠错规则"
            );
            assert!(
                prompt.contains("根目录"),
                "{mode:?} prompt 缺少根目录纠错示例"
            );
            assert!(
                prompt.contains("按用户的整体意图把零碎口语组织成协调、自然的书面表达"),
                "{mode:?} prompt 缺少自然组织扩展"
            );
        }
    }

    #[test]
    fn codex_oauth_reads_codex_app_auth_file_without_refresh() {
        let exp = unix_now_secs() + 3600;
        let auth_path = write_codex_auth_fixture("acct-openless", exp);

        let creds = CodexOAuthCredentials::load_from_path(&auth_path).unwrap();

        assert_eq!(
            creds.access_token,
            fixture_access_token("acct-openless", exp)
        );
        assert_eq!(creds.account_id, "acct-openless");
        assert!(creds.expires_at_unix_secs > unix_now_secs());

        let _ = std::fs::remove_file(auth_path);
    }

    #[test]
    fn codex_oauth_accepts_real_auth_file_without_account_claim() {
        let path = unique_codex_auth_path("auth-no-claim");
        let exp = unix_now_secs() + 3600;
        let token = fixture_access_token_without_account_claim(exp);
        std::fs::write(
            &path,
            format!(
                r#"{{"tokens":{{"access_token":"{}","account_id":"acct-openless"}}}}"#,
                token
            ),
        )
        .unwrap();

        let creds = CodexOAuthCredentials::load_from_path(&path).unwrap();

        assert_eq!(creds.account_id, "acct-openless");
        assert_eq!(creds.expires_at_unix_secs, exp);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn codex_oauth_rejects_mismatched_account_claim() {
        let path = unique_codex_auth_path("auth-mismatch");
        let token = fixture_access_token("acct-a", unix_now_secs() + 3600);
        std::fs::write(
            &path,
            format!(
                r#"{{"tokens":{{"access_token":"{}","account_id":"acct-b"}}}}"#,
                token
            ),
        )
        .unwrap();

        let err = CodexOAuthCredentials::load_from_path(&path).unwrap_err();

        assert!(matches!(err, LLMError::CodexAuth(_)));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn default_codex_auth_path_falls_back_to_userprofile_when_home_missing() {
        let _guard = ENV_LOCK.lock().unwrap();
        let _env = EnvSnapshot::capture(&[
            "OPENLESS_CODEX_AUTH_PATH",
            "HOME",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
        ]);
        let userprofile = std::env::temp_dir().join("openless-codex-userprofile");
        std::env::remove_var("OPENLESS_CODEX_AUTH_PATH");
        std::env::remove_var("HOME");
        std::env::set_var("USERPROFILE", &userprofile);
        std::env::remove_var("HOMEDRIVE");
        std::env::remove_var("HOMEPATH");

        assert_eq!(
            default_codex_auth_path(),
            userprofile.join(".codex").join("auth.json")
        );
    }

    #[test]
    fn codex_oauth_config_lowers_reasoning_when_thinking_disabled() {
        let config = CodexOAuthConfig::new("gpt-5.5").with_thinking_enabled(false);

        assert_eq!(config.reasoning_effort.as_deref(), Some("low"));
    }

    #[tokio::test]
    async fn codex_oauth_provider_streams_text_from_codex_responses() {
        let auth_path = write_codex_auth_fixture("acct-openless", unix_now_secs() + 3600);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            let request_text = String::from_utf8_lossy(&request);
            let request_text_lower = request_text.to_ascii_lowercase();
            assert!(request_text.starts_with("POST /codex/responses HTTP/1.1"));
            assert!(request_text_lower.contains("authorization: bearer "));
            assert!(request_text_lower.contains("chatgpt-account-id: acct-openless"));
            assert!(request_text_lower.contains("openai-beta: responses=experimental"));
            assert!(request_text_lower.contains("originator: codex_cli_rs"));
            assert!(request_text.contains(r#""store":false"#));
            assert!(request_text.contains(r#""stream":true"#));
            assert!(request_text.contains(r#""role":"developer"#));
            assert!(request_text.contains(r#""type":"input_text"#));
            assert!(request_text.contains(r#""reasoning":{"effort":"medium"}"#));
            assert!(!request_text.contains(r#""temperature":"#));

            let body = concat!(
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"最终🙂\"}\n\n",
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"文本。\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n"
            );
            let split = split_inside(body, "🙂");
            write_chunked_sse_response(
                &mut stream,
                &[&body.as_bytes()[..split], &body.as_bytes()[split..]],
            );
        });

        let provider = CodexOAuthLLMProvider::new(
            CodexOAuthConfig::new("gpt-5.5")
                .with_base_url(format!("http://{}", addr))
                .with_auth_path(auth_path.clone()),
        );
        let output = provider
            .polish(
                "原文",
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
            .unwrap();

        assert_eq!(output, "最终🙂文本。");
        server.join().unwrap();
        let _ = std::fs::remove_file(auth_path);
    }

    #[tokio::test]
    async fn chat_completion_omits_authorization_when_api_key_is_empty() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let mut request = Vec::new();
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request_text = String::from_utf8_lossy(&request);
            assert!(!request_text.contains("Authorization: Bearer"));

            let body = r#"{"choices":[{"message":{"content":"最终文本。"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Doubao Ark",
            format!("http://{}", addr),
            "",
            "deepseek-v3-2",
        ));

        let output = provider
            .polish(
                "原文",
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
            .unwrap();
        assert_eq!(output, "最终文本。");

        server.join().unwrap();
    }

    #[test]
    fn shared_http_client_reuses_pool_for_matching_proxy_mode_and_timeout() {
        let test_timeout = 31_999;
        let _overseas_a = shared_http_client("https://api.openai.com/v1", test_timeout);
        assert_eq!(shared_http_pool_count_for_timeout_for_tests(test_timeout), 1);
        let _overseas_b =
            shared_http_client("https://generativelanguage.googleapis.com/v1beta", test_timeout);
        assert_eq!(shared_http_pool_count_for_timeout_for_tests(test_timeout), 1);

        // Domestic endpoints and loopback endpoints share the direct `no_proxy` pool.
        let _domestic = shared_http_client("https://ark.cn-beijing.volces.com/api/v3", test_timeout);
        assert_eq!(shared_http_pool_count_for_timeout_for_tests(test_timeout), 2);
        let _local = shared_http_client("http://127.0.0.1:8765/v1", test_timeout);
        assert_eq!(shared_http_pool_count_for_timeout_for_tests(test_timeout), 2);
    }

    #[test]
    fn compose_ai_command_prompts_never_wraps_in_raw_transcript_or_chat_brevity() {
        let (sys_gen, usr_gen) = compose_ai_command_prompts(
            "帮我写一段五一放假三天的值班通知",
            None,
            None,
            &["Stype".to_string()],
            ChineseScriptPreference::Simplified,
        );
        assert!(!usr_gen.contains("<raw_transcript>"));
        assert!(!usr_gen.contains("下面是本次语音输入的原始转写"));
        assert!(!usr_gen.contains("只输出整理后的文本正文"));
        assert!(!sys_gen.contains("即时聊天"));
        assert!(sys_gen.contains("绝对禁止复述指令原话"));
        assert!(usr_gen.contains("帮我写一段五一放假三天的值班通知"));
        assert!(sys_gen.contains("Stype"));

        let (sys_sel, usr_sel) = compose_ai_command_prompts(
            "把这段话翻译成英文并改得更礼貌",
            Some("明天下午三点前把报表发我"),
            Some("明天下午三点前把报表发我"),
            &[],
            ChineseScriptPreference::Auto,
        );
        assert!(!usr_sel.contains("<raw_transcript>"));
        assert!(sys_sel.contains("选区处理与改写引擎"));
        assert!(usr_sel.contains("【当前选中文本】\n明天下午三点前把报表发我"));
        assert!(usr_sel.contains("【用户指令】\n把这段话翻译成英文并改得更礼貌"));
        // Identical clipboard text must be deduplicated when matching selection.
        assert!(!usr_sel.contains("剪贴板参考上下文"));
    }

    #[test]
    fn bidirectional_translation_flips_english_speech_back_to_primary_working_language() {
        let working = vec!["简体中文".to_string(), "English".to_string()];
        assert_eq!(
            resolve_bidirectional_target_language(
                "Molly我们明天四点在场馆门口见",
                "English",
                &working
            ),
            "English"
        );
        assert_eq!(
            resolve_bidirectional_target_language(
                "Please reschedule the deployment to Thursday afternoon",
                "English",
                &working
            ),
            "简体中文"
        );
        assert_eq!(
            resolve_bidirectional_target_language("今天下午三点开评审会", "简体中文", &working),
            "English"
        );
    }

    #[test]
    fn expanded_l1_app_catalog_matches_modern_ides_and_messengers() {
        assert!(matches!(
            builtin_app_profile_for("Antigravity"),
            Some(BuiltinAppProfile::Developer)
        ));
        assert!(matches!(
            builtin_app_profile_for("com.tencent.xinWeChat"),
            Some(BuiltinAppProfile::Chat)
        ));
        assert!(matches!(
            builtin_app_profile_for("DingTalk"),
            Some(BuiltinAppProfile::Chat)
        ));
        assert!(matches!(
            builtin_app_profile_for("Mimestream"),
            Some(BuiltinAppProfile::Mail)
        ));
    }

    #[test]
    fn fast_light_rectify_preserves_byte0_kv_cache_and_tightens_sampling() {
        let base_with_tail = format!(
            "{}{}# 输入框紧邻前文\n「出字速度比之前要快，」",
            prompts::fast_light_rectify_system_prompt(),
            DYNAMIC_PROMPT_TAIL_MARKER
        );
        let hotwords = vec!["Stype".to_string(), "Volcengine".to_string()];
        let (sys, _usr) = compose_polish_prompts(
            "但是整体的视觉得准确率好低啊",
            PolishMode::Light,
            &hotwords,
            &base_with_tail,
            &["简体中文".to_string()],
            ChineseScriptPreference::Simplified,
            OutputLanguagePreference::Auto,
            Some("WeChat"),
            false,
        );
        // Byte-0 MUST start with the static FAST_LIGHT_RECTIFY_MARKER
        assert!(prompts::is_fast_light_rectify_prompt(&sys));
        assert!(!sys.contains("<!--DYNAMIC_TAIL-->"));
        // Static hotwords block must precede dynamic app premise & preceding field tail
        let hw_pos = sys.find("Stype").expect("hotword present");
        let tail_pos = sys.find("# 输入框紧邻前文").expect("dynamic tail present");
        assert!(hw_pos < tail_pos);

        let provider = OpenAICompatibleLLMProvider::new(OpenAICompatibleConfig::new(
            "ark",
            "Ark",
            "https://ark.cn-beijing.volces.com/api/v3",
            "k",
            "doubao-seed-2-0-mini-260428",
        ));
        let body = provider.chat_body(
            true,
            vec![
                json!({ "role": "system", "content": sys }),
                json!({ "role": "user", "content": prompts::user_prompt("但是整体的视觉得准确率好低啊") }),
            ],
        );
        assert_eq!(body["temperature"], json!(0.1_f32));
        assert!(body["max_tokens"].as_u64().expect("bounded max_tokens") <= 320);
        assert_eq!(body["thinking"]["type"], json!("disabled"));
    }
}
