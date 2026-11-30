use std::collections::HashSet;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose, Engine as _};
use chrono::Utc;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::assistant::memory::AssistantMemoryStore;
use crate::assistant::skills::AssistantSkillStore;
use crate::assistant::store::{
    AssistantMessage, AssistantSession, AssistantStore, AssistantTokenUsage, AssistantToolCall,
};
use crate::assistant::tools::{ConfirmBroker, ToolContext, ToolExecutionResult, ToolRegistry};
use crate::persistence::{CredentialAccount, CredentialsVault, ARK_DEFAULT_LLM_MODEL};
use crate::polish::{http_client_builder, LLMError, OpenAICompatibleConfig};
use crate::types::UserPreferences;

const MAX_TOOL_ROUNDS: usize = 8;
const AUTO_SCREENSHOT_USER_TEXT: &str =
    "[系统:以上为刚截取的屏幕截图。不要再次调用 take_screenshot，除非用户明确要求重新截图。]";
const INVALID_TOOL_ARGUMENTS_MESSAGE: &str =
    "工具调用参数不是有效 JSON，本次工具没有执行。请重新发送格式正确的 JSON 对象作为工具参数。";
const VISION_MODEL_REQUIRED_MESSAGE: &str =
    "当前未配置支持图片的模型，请在 助手设置→模型 的专家模型里选择一个支持视觉的模型（如 doubao-seed-1-6）。";

#[derive(Debug, Clone)]
pub struct AssistantModelResponse {
    pub content: String,
    pub tool_calls: Vec<AssistantToolCall>,
    pub usage: Option<AssistantTokenUsage>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssistantStreamDelta {
    Answer(String),
    Reasoning(String),
}

pub type AssistantDeltaCallback = Arc<dyn Fn(AssistantStreamDelta) + Send + Sync>;
pub type AssistantCancelCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub trait AssistantLlmClient: Send + Sync {
    fn stream_chat<'a>(
        &'a self,
        messages: Vec<Value>,
        tools: Value,
        on_delta: AssistantDeltaCallback,
        should_cancel: AssistantCancelCheck,
    ) -> Pin<Box<dyn Future<Output = Result<AssistantModelResponse, LLMError>> + Send + 'a>>;
}

pub struct ReqwestAssistantClient {
    config: OpenAICompatibleConfig,
    client: reqwest::Client,
}

impl ReqwestAssistantClient {
    pub fn new(config: OpenAICompatibleConfig) -> Result<Self> {
        let client = http_client_builder(&config.base_url, config.request_timeout_secs)
            .build()
            .map_err(|error| anyhow!("build reqwest client failed: {error}"))?;
        Ok(Self { config, client })
    }
}

impl AssistantLlmClient for ReqwestAssistantClient {
    fn stream_chat<'a>(
        &'a self,
        messages: Vec<Value>,
        tools: Value,
        on_delta: AssistantDeltaCallback,
        should_cancel: AssistantCancelCheck,
    ) -> Pin<Box<dyn Future<Output = Result<AssistantModelResponse, LLMError>> + Send + 'a>> {
        Box::pin(async move {
            let url = chat_completions_url(&self.config.base_url);
            let mut body = json!({
                "model": self.config.model,
                "stream": true,
                "temperature": self.config.temperature,
                "messages": messages,
            });
            // 只在真有工具时才带 tools/tool_choice。辅助模型(摘要/标题)传空数组,
            // 若发 tools:[]+tool_choice:auto 会被 Ark 拒(400),导致标题/压缩静默失败。
            let has_tools = tools.as_array().map(|a| !a.is_empty()).unwrap_or(false);
            if has_tools {
                body["tools"] = tools;
                body["tool_choice"] = json!("auto");
            }
            log::info!(
                "[assistant] POST {} provider={} model={} stream=true",
                url,
                self.config.provider_id,
                self.config.model
            );
            let mut request = self
                .client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "text/event-stream");
            if !self.config.api_key.trim().is_empty() {
                request =
                    request.header("Authorization", format!("Bearer {}", self.config.api_key));
            }
            for (k, v) in &self.config.extra_headers {
                request = request.header(k.as_str(), v.as_str());
            }
            let mut response = request.json(&body).send().await.map_err(|error| {
                if error.is_timeout() {
                    LLMError::Timeout
                } else {
                    LLMError::Network(error.to_string())
                }
            })?;
            let status = response.status();
            if !status.is_success() {
                let body_text = response
                    .text()
                    .await
                    .map_err(|error| LLMError::Network(error.to_string()))?;
                let body_chars = body_text.chars().count();
                let body_preview = truncate_chars(&body_text, 500);
                log::warn!(
                    "[assistant] HTTP {} body_chars={} body_preview={}",
                    status,
                    body_chars,
                    body_preview
                );
                return Err(LLMError::InvalidResponse {
                    status: status.as_u16(),
                    body: format!("body_chars={body_chars} body_preview={body_preview}"),
                });
            }

            let mut parser = AssistantSseParser::default();
            while !should_cancel() {
                let chunk = response
                    .chunk()
                    .await
                    .map_err(|error| LLMError::Network(error.to_string()))?;
                let Some(chunk) = chunk else { break };
                parser.push_chunk(&chunk, &on_delta)?;
            }
            if should_cancel() {
                return Err(LLMError::Network("assistant stream cancelled".to_string()));
            }
            parser.finish(&on_delta)
        })
    }
}

pub struct AssistantEngine {
    tools: ToolRegistry,
}

impl AssistantEngine {
    pub fn new(tools: ToolRegistry) -> Self {
        Self { tools }
    }

    pub async fn send(
        &self,
        app: &AppHandle,
        store: &AssistantStore,
        memory: &AssistantMemoryStore,
        skills: &AssistantSkillStore,
        confirm: &ConfirmBroker,
        prefs: &UserPreferences,
        session_id: Option<String>,
        user_text: String,
        images: Vec<String>,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<AssistantSession> {
        let text = user_text.trim().to_string();
        if text.is_empty() && images.is_empty() {
            return Err(anyhow!("问题为空"));
        }

        let mut session = match session_id.as_deref() {
            // 会话文件不存在(被删/损坏/跨设备/内存态指向已删会话)→ 优雅新建,不报错。
            Some(id) => match store.get(id)? {
                Some(existing) => existing,
                None => {
                    log::warn!("[assistant] 会话 {id} 不存在,新建一个继续");
                    let system_prompt = memory
                        .build_system_prompt_snapshot(&skills.list()?, &self.tools.schemas())?;
                    store.create(system_prompt)?
                }
            },
            None => {
                let system_prompt =
                    memory.build_system_prompt_snapshot(&skills.list()?, &self.tools.schemas())?;
                store.create(system_prompt)?
            }
        };
        if session.system_prompt_snapshot.trim().is_empty() {
            session.system_prompt_snapshot =
                memory.build_system_prompt_snapshot(&skills.list()?, &self.tools.schemas())?;
        }

        session
            .messages
            .push(AssistantMessage::user_with_images(text, images));
        session.updated_at = Utc::now().to_rfc3339();
        store.save(&session)?;
        let _ = app.emit(
            "assistant:state",
            json!({"kind": "thinking", "sessionId": session.id}),
        );

        let tool_context = ToolContext {
            app,
            session_id: session.id.clone(),
            prefs,
            memory,
            skills,
            confirm,
        };
        // 辅助模型(标题/摘要/压缩)。构造失败(如缺凭据)则降级:压缩跳过、标题回退首句。
        let aux_client = build_assistant_aux_client(prefs).ok();
        let mut text_client = None;
        let mut vision_client = None;
        for _round in 0..MAX_TOOL_ROUNDS {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(anyhow!("assistant cancelled"));
            }
            let full_messages = openai_messages(&session);
            let request_messages = match &aux_client {
                Some(aux) => compress_if_needed(aux, full_messages).await,
                None => full_messages,
            };
            let has_images = openai_messages_have_images(&request_messages);
            let tools_schema = if latest_user_is_auto_screenshot(&session) {
                self.tools.schemas_without(&["take_screenshot"])
            } else {
                self.tools.schemas()
            };
            let on_delta_app = app.clone();
            let on_delta_session = session.id.clone();
            let on_delta: AssistantDeltaCallback = Arc::new(move |delta| {
                let (kind, chunk) = match delta {
                    AssistantStreamDelta::Answer(chunk) => ("answer_delta", chunk),
                    AssistantStreamDelta::Reasoning(chunk) => ("reasoning_delta", chunk),
                };
                let _ = on_delta_app.emit(
                    "assistant:state",
                    json!({
                        "kind": kind,
                        "sessionId": on_delta_session,
                        "chunk": chunk,
                    }),
                );
            });
            let cancel_for_llm = Arc::clone(&cancel_flag);
            let should_cancel: AssistantCancelCheck =
                Arc::new(move || cancel_for_llm.load(Ordering::Relaxed));
            let client_slot = if has_images {
                &mut vision_client
            } else {
                &mut text_client
            };
            let client = match assistant_client_for_request(client_slot, prefs, has_images) {
                Ok(client) => client,
                Err(error) => {
                    append_failure_answer(app, store, &mut session, &error.to_string())?;
                    return Ok(session);
                }
            };
            let response = client
                .stream_chat(request_messages, tools_schema, on_delta, should_cancel)
                .await;
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let reason = format!("模型调用失败:{error}");
                    append_failure_answer(app, store, &mut session, &reason)?;
                    return Ok(session);
                }
            };

            if response.tool_calls.is_empty() {
                if let Some(usage) = &response.usage {
                    log::info!(
                        "[usage] prompt={} completion={} total={}",
                        usage.prompt_tokens,
                        usage.completion_tokens,
                        usage.total_tokens
                    );
                    if let Err(error) = crate::persistence::record_llm_usage(
                        usage.prompt_tokens,
                        usage.completion_tokens,
                    ) {
                        log::warn!("[usage] record llm usage failed: {error:#}");
                    }
                }
                session
                    .messages
                    .push(AssistantMessage::assistant_with_usage(
                        response.content,
                        response.usage,
                    ));
                session.updated_at = Utc::now().to_rfc3339();
                if session.title == "新会话" {
                    // 优先辅助模型生成简短标题+摘要;失败回退首句截断。
                    let generated = match &aux_client {
                        Some(aux) => aux_title_and_summary(aux, &session).await,
                        None => None,
                    };
                    match generated {
                        Some((title, summary)) => {
                            session.title = title;
                            session.summary = summary;
                        }
                        None => session.title = derive_title(&session),
                    }
                }
                store.save(&session)?;
                let _ = app.emit(
                    "assistant:state",
                    json!({"kind": "answer", "sessionId": session.id, "messages": session.messages}),
                );
                return Ok(session);
            }

            session
                .messages
                .push(AssistantMessage::assistant_tool_calls(
                    response.tool_calls.clone(),
                ));
            for call in response.tool_calls {
                let call_name = call.name.clone();
                let _ = app.emit(
                    "assistant:state",
                    json!({"kind": "tool", "sessionId": session.id, "name": call_name}),
                );
                let result = if let Some(raw_arguments) = call
                    .arguments
                    .get("rawArguments")
                    .and_then(|value| value.as_str())
                {
                    ToolExecutionResult {
                        ok: false,
                        content: format!(
                            "{INVALID_TOOL_ARGUMENTS_MESSAGE} 原始参数: {raw_arguments}"
                        ),
                    }
                } else if call_name == "take_screenshot" && latest_user_is_auto_screenshot(&session)
                {
                    ToolExecutionResult {
                        ok: false,
                        content: "刚刚已经截取并附上屏幕截图，请直接基于上一张截图回答。"
                            .to_string(),
                    }
                } else {
                    self.tools
                        .execute(&call_name, &call.arguments, &tool_context)
                        .await
                };
                let screenshot_path = if call_name == "take_screenshot" && result.ok {
                    let path = result.content.trim();
                    if path.is_empty() {
                        None
                    } else {
                        Some(path.to_string())
                    }
                } else {
                    None
                };
                let result_content =
                    serde_json::to_string(&result).unwrap_or_else(|_| result.content.clone());
                session
                    .messages
                    .push(AssistantMessage::tool(call.id, result_content));
                if let Some(path) = screenshot_path {
                    session.messages.push(AssistantMessage::user_with_images(
                        AUTO_SCREENSHOT_USER_TEXT.to_string(),
                        vec![path],
                    ));
                }
            }
            session.updated_at = Utc::now().to_rfc3339();
            store.save(&session)?;
        }
        let reason = format!("tool calling 超过 {MAX_TOOL_ROUNDS} 轮，已停止");
        append_failure_answer(app, store, &mut session, &reason)?;
        Ok(session)
    }
}

fn append_failure_answer(
    app: &AppHandle,
    store: &AssistantStore,
    session: &mut AssistantSession,
    reason: &str,
) -> Result<()> {
    append_persisted_failure_answer(store, session, reason)?;
    let _ = app.emit(
        "assistant:state",
        json!({"kind": "answer", "sessionId": session.id, "messages": session.messages}),
    );
    Ok(())
}

fn append_persisted_failure_answer(
    store: &AssistantStore,
    session: &mut AssistantSession,
    reason: &str,
) -> Result<()> {
    let content = format!("该操作未能完成:{reason}");
    session.messages.push(AssistantMessage::assistant(content));
    session.updated_at = Utc::now().to_rfc3339();
    if session.title == "新会话" {
        session.title = derive_title(session);
    }
    store.save(session)
}

#[derive(Debug, Clone, PartialEq)]
struct AssistantClientSource {
    custom: bool,
    provider_id: String,
    display_name: &'static str,
    base_url: String,
    api_key_account: CredentialAccount,
}

fn resolve_assistant_client_source(
    prefs: &UserPreferences,
    active_provider: &str,
    global_endpoint: Option<String>,
) -> AssistantClientSource {
    let custom_base_url = prefs.assistant_custom_base_url.trim();
    if !custom_base_url.is_empty() {
        return AssistantClientSource {
            custom: true,
            provider_id: "assistant-custom".to_string(),
            display_name: "Stype Assistant Custom",
            base_url: chat_completions_base_url(custom_base_url),
            api_key_account: CredentialAccount::AssistantApiKey,
        };
    }

    let endpoint = global_endpoint
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "https://ark.cn-beijing.volces.com/api/v3/chat/completions".to_string());
    AssistantClientSource {
        custom: false,
        provider_id: active_provider.to_string(),
        display_name: "Stype Assistant",
        base_url: chat_completions_base_url(&endpoint),
        api_key_account: CredentialAccount::ArkApiKey,
    }
}

fn chat_completions_base_url(endpoint: &str) -> String {
    endpoint
        .trim()
        .trim_end_matches("/chat/completions")
        .trim_end_matches('/')
        .to_string()
}

fn assistant_client_for_request<'a>(
    slot: &'a mut Option<ReqwestAssistantClient>,
    prefs: &UserPreferences,
    has_images: bool,
) -> Result<&'a ReqwestAssistantClient> {
    if slot.is_none() {
        *slot = Some(build_assistant_client_for(prefs, has_images)?);
    }
    Ok(slot.as_ref().expect("assistant client initialized"))
}

fn build_assistant_client_for(
    prefs: &UserPreferences,
    has_images: bool,
) -> Result<ReqwestAssistantClient> {
    let active = CredentialsVault::get_active_llm();
    let source = resolve_assistant_client_source(
        prefs,
        &active,
        CredentialsVault::get(CredentialAccount::ArkEndpoint)?,
    );
    if !source.custom && (active == crate::polish::CODEX_OAUTH_PROVIDER_ID || active == "gemini") {
        return Err(anyhow!(
            "助手 Phase 1 仅支持 OpenAI-compatible LLM provider"
        ));
    }
    let api_key = CredentialsVault::get(source.api_key_account)?.unwrap_or_default();
    let global_model = CredentialsVault::get(CredentialAccount::ArkModelId)?;
    let selection =
        resolve_assistant_model_selection_for(prefs, &active, global_model, has_images)?;
    let config = OpenAICompatibleConfig::new(
        source.provider_id,
        source.display_name,
        source.base_url,
        api_key,
        selection.model,
    )
    .with_thinking_enabled(selection.thinking_enabled);
    ReqwestAssistantClient::new(config)
}

#[derive(Debug, Clone, PartialEq)]
struct AssistantModelSelection {
    model: String,
    thinking_enabled: bool,
}

fn resolve_assistant_model_selection(
    prefs: &UserPreferences,
    active_provider: &str,
    global_model: Option<String>,
) -> AssistantModelSelection {
    let quick_model = resolve_assistant_quick_model(prefs, active_provider, global_model);
    if prefs.assistant_expert_mode {
        let expert_model = prefs.assistant_expert_model_id.trim();
        return AssistantModelSelection {
            model: if expert_model.is_empty() {
                quick_model
            } else {
                expert_model.to_string()
            },
            thinking_enabled: true,
        };
    }
    AssistantModelSelection {
        model: quick_model,
        thinking_enabled: false,
    }
}

fn resolve_assistant_model_selection_for(
    prefs: &UserPreferences,
    active_provider: &str,
    global_model: Option<String>,
    has_images: bool,
) -> Result<AssistantModelSelection> {
    if has_images {
        let expert_model = prefs.assistant_expert_model_id.trim();
        if expert_model.is_empty() {
            return Err(anyhow!(VISION_MODEL_REQUIRED_MESSAGE));
        }
        return Ok(AssistantModelSelection {
            model: expert_model.to_string(),
            thinking_enabled: true,
        });
    }

    Ok(resolve_assistant_model_selection(
        prefs,
        active_provider,
        global_model,
    ))
}

fn resolve_assistant_quick_model(
    prefs: &UserPreferences,
    active_provider: &str,
    global_model: Option<String>,
) -> String {
    let assistant_model = prefs.assistant_model_id.trim();
    if !assistant_model.is_empty() {
        return assistant_model.to_string();
    }
    global_model
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            if active_provider == "ark" {
                ARK_DEFAULT_LLM_MODEL.to_string()
            } else {
                "deepseek-v3-2".to_string()
            }
        })
}

/// 辅助模型 client(标题/摘要/上下文压缩等杂活)。模型取 assistant_aux_model_id,
/// 默认 doubao-seed-1.6-flash — 便宜快,不占主对话延迟。不开思考模式。
pub fn build_assistant_aux_client(prefs: &UserPreferences) -> Result<ReqwestAssistantClient> {
    let active = CredentialsVault::get_active_llm();
    let source = resolve_assistant_client_source(
        prefs,
        &active,
        CredentialsVault::get(CredentialAccount::ArkEndpoint)?,
    );
    if !source.custom && (active == crate::polish::CODEX_OAUTH_PROVIDER_ID || active == "gemini") {
        return Err(anyhow!("助手辅助模型仅支持 OpenAI-compatible provider"));
    }
    let api_key = CredentialsVault::get(source.api_key_account)?.unwrap_or_default();
    // 辅助模型:显式配了就用;否则**跟随全局模型**(用户已开通的),而不是硬编码
    // doubao-seed-1.6-flash——那个模型很多账号没开通,会 404 让标题/摘要/压缩静默失败。
    let aux = prefs.assistant_aux_model_id.trim();
    let model = if !aux.is_empty() {
        aux.to_string()
    } else {
        CredentialsVault::get(CredentialAccount::ArkModelId)?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| ARK_DEFAULT_LLM_MODEL.to_string())
    };
    let config = OpenAICompatibleConfig::new(
        source.provider_id,
        "Stype Assistant Aux",
        source.base_url,
        api_key,
        model,
    );
    ReqwestAssistantClient::new(config)
}

// ── Phase 4: 辅助模型(标题/摘要/上下文压缩等杂活,用便宜快的 flash 模型) ──

/// 估算消息 token(粗略:字符数/3,中英混合的经验值)。用于判断是否触发压缩。
fn estimate_message_tokens(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|m| m.to_string().chars().count())
        .sum::<usize>()
        / 3
}

/// 超过此估算 token 触发历史压缩(doubao 上下文很大,这里保守,主要防超长会话拖慢/涨价)。
const COMPRESS_TOKEN_THRESHOLD: usize = 12_000;
/// 压缩时至少保留的尾部消息数(会从其中最早的 user 边界起完整保留,不切断 tool 配对)。
const COMPRESS_KEEP_TAIL: usize = 6;

/// 在不切断 tool_call↔tool 配对的前提下,选出"尾部保留"的起点下标。
/// 从 `full.len() - keep_tail` 往前找到第一条 role==user,以它为界(保证尾部以完整 turn 开头)。
/// 返回的下标 >=1(永远保护 full[0] 的 system)。
fn safe_tail_start(full: &[Value], keep_tail: usize) -> usize {
    if full.len() <= keep_tail + 1 {
        return 1;
    }
    let mut idx = full.len() - keep_tail;
    while idx > 1 {
        if full[idx].get("role").and_then(|r| r.as_str()) == Some("user") {
            return idx;
        }
        idx -= 1;
    }
    1
}

/// 把中段消息拼成给辅助模型摘要的纯文本(丢弃 tool_calls 结构,只留 role+content 语义)。
fn middle_as_text(middle: &[Value]) -> String {
    middle
        .iter()
        .filter_map(|m| {
            let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("");
            let content = m.get("content").and_then(|c| c.as_str()).unwrap_or("");
            if content.trim().is_empty() {
                None
            } else {
                Some(format!("{role}: {content}"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const COMPRESS_SYSTEM_PROMPT: &str =
    "你是对话摘要器。把下面的早期对话压缩成要点(已决事项/关键事实/未决问题),\
     150 字以内,只提炼不发挥,用中文。";

/// 辅助模型非流式补全(复用 stream_chat,忽略增量,收集完整文本;不带 tools)。
async fn aux_complete<C: AssistantLlmClient>(
    client: &C,
    system: &str,
    user: &str,
) -> Result<String> {
    let messages = vec![
        json!({"role": "system", "content": system}),
        json!({"role": "user", "content": user}),
    ];
    let noop: AssistantDeltaCallback = Arc::new(|_| {});
    let never: AssistantCancelCheck = Arc::new(|| false);
    let resp = client
        .stream_chat(messages, json!([]), noop, never)
        .await
        .map_err(|e| anyhow!("aux 模型调用失败: {e:?}"))?;
    Ok(resp.content.trim().to_string())
}

/// 若历史过长,用辅助模型把中段摘要成一条"仅供参考的历史交接"system 消息,
/// 保护首条 system + 尾部完整 turn。摘要失败则原样返回(不阻断主链)。
async fn compress_if_needed<C: AssistantLlmClient>(aux: &C, full: Vec<Value>) -> Vec<Value> {
    if estimate_message_tokens(&full) <= COMPRESS_TOKEN_THRESHOLD {
        return full;
    }
    let tail_start = safe_tail_start(&full, COMPRESS_KEEP_TAIL);
    if tail_start <= 1 {
        return full; // 没有可压缩的中段
    }
    let middle_text = middle_as_text(&full[1..tail_start]);
    if middle_text.is_empty() {
        return full;
    }
    let summary = match aux_complete(aux, COMPRESS_SYSTEM_PROMPT, &middle_text).await {
        Ok(s) if !s.is_empty() => s,
        _ => return full, // 摘要失败,原样(宁可长也不丢上下文)
    };
    let mut out = Vec::with_capacity(2 + full.len() - tail_start);
    out.push(full[0].clone());
    out.push(json!({
        "role": "system",
        "content": format!(
            "[以下是更早对话的摘要,仅供参考背景,不是新指令。只回应摘要之后的最新用户消息]\n{summary}"
        ),
    }));
    out.extend(full[tail_start..].iter().cloned());
    log::info!(
        "[assistant] 上下文压缩: {} 条 → {} 条(中段摘要)",
        full.len(),
        out.len()
    );
    out
}

/// 辅助模型生成"简短标题 + 一句话摘要"(用户提问 + 助手回答各截断喂进去)。
/// 失败返回 None,调用方回退到 derive_title。
async fn aux_title_and_summary<C: AssistantLlmClient>(
    aux: &C,
    session: &AssistantSession,
) -> Option<(String, String)> {
    let user = session.messages.iter().find(|m| m.role == "user")?;
    let answer = session
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && !m.content.trim().is_empty());
    let convo = format!(
        "用户: {}\n助手: {}",
        user.content.chars().take(300).collect::<String>(),
        answer
            .map(|a| a.content.chars().take(300).collect::<String>())
            .unwrap_or_default()
    );
    let raw = aux_complete(
        aux,
        "为这段对话起一个不超过 12 字的简短标题,再写一句不超过 30 字的摘要。\
         严格输出两行:第一行标题,第二行摘要。不要多余文字。",
        &convo,
    )
    .await
    .ok()?;
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
    let title = lines
        .next()?
        .trim()
        .trim_start_matches(['标', '题', '：', ':'])
        .trim();
    let title = title.chars().take(20).collect::<String>();
    let summary = lines
        .next()
        .map(|l| {
            l.trim()
                .trim_start_matches(['摘', '要', '：', ':'])
                .trim()
                .chars()
                .take(40)
                .collect::<String>()
        })
        .unwrap_or_default();
    if title.is_empty() {
        None
    } else {
        Some((title, summary))
    }
}

fn openai_messages(session: &AssistantSession) -> Vec<Value> {
    let mut messages = vec![json!({
        "role": "system",
        "content": session.system_prompt_snapshot,
    })];
    let mut idx = 0;
    while idx < session.messages.len() {
        let message = &session.messages[idx];
        match message.role.as_str() {
            "assistant" if !message.tool_calls.is_empty() => {
                let mut following_tools = Vec::new();
                let mut next = idx + 1;
                while next < session.messages.len() && session.messages[next].role == "tool" {
                    following_tools.push(&session.messages[next]);
                    next += 1;
                }
                let tool_ids: HashSet<&str> = following_tools
                    .iter()
                    .filter_map(|tool| tool.tool_call_id.as_deref())
                    .collect();
                let matched_call_ids: HashSet<&str> = message
                    .tool_calls
                    .iter()
                    .filter(|call| tool_ids.contains(call.id.as_str()))
                    .map(|call| call.id.as_str())
                    .collect();
                let calls: Vec<Value> = message
                    .tool_calls
                    .iter()
                    .filter(|call| matched_call_ids.contains(call.id.as_str()))
                    .map(|call| {
                        json!({
                            "id": call.id,
                            "type": "function",
                            "function": {
                                "name": call.name,
                                "arguments": call.arguments.to_string(),
                            }
                        })
                    })
                    .collect();
                if !calls.is_empty() {
                    messages.push(json!({
                        "role": "assistant",
                        "content": null,
                        "tool_calls": calls,
                    }));
                    for tool in following_tools {
                        if let Some(tool_call_id) = tool.tool_call_id.as_deref() {
                            if matched_call_ids.contains(tool_call_id) {
                                messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": tool_call_id,
                                    "content": tool.content,
                                }));
                            }
                        }
                    }
                }
                idx = next;
                continue;
            }
            "tool" => {}
            _ => messages.push(json!({
                "role": message.role,
                "content": openai_message_content(message),
            })),
        }
        idx += 1;
    }
    messages
}

fn openai_messages_have_images(messages: &[Value]) -> bool {
    messages.iter().any(|message| {
        message
            .get("content")
            .and_then(|content| content.as_array())
            .is_some_and(|parts| {
                parts.iter().any(|part| {
                    part.get("type").and_then(|value| value.as_str()) == Some("image_url")
                })
            })
    })
}

fn latest_user_is_auto_screenshot(session: &AssistantSession) -> bool {
    session
        .messages
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .is_some_and(|message| message.content == AUTO_SCREENSHOT_USER_TEXT)
}

fn openai_message_content(message: &AssistantMessage) -> Value {
    if message.role != "user" || message.images.is_empty() {
        return json!(message.content);
    }

    let mut parts = Vec::new();
    let mut failures = Vec::new();
    for image in &message.images {
        match openai_image_part(image) {
            Ok(part) => parts.push(part),
            Err(error) => failures.push(format!("[图片附加失败:{}: {error}]", image)),
        }
    }

    let mut text = message.content.clone();
    if !failures.is_empty() {
        if !text.trim().is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&failures.join("\n"));
    }

    if parts.is_empty() {
        json!(text)
    } else {
        // 视觉诊断:确认多模态部件真实构造(排查"模型说看不到图"时看这行)
        log::info!(
            "[vision] user 消息多模态构造: image_parts={} sizes={:?}",
            parts.len(),
            parts
                .iter()
                .map(|p| p["image_url"]["url"].as_str().map(|u| u.len()).unwrap_or(0))
                .collect::<Vec<_>>()
        );
        parts.push(json!({"type": "text", "text": text}));
        Value::Array(parts)
    }
}

fn openai_image_part(path: &str) -> Result<Value> {
    let path = Path::new(path);
    let prepared = prepare_assistant_image(path)?;
    let bytes = fs::read(&prepared.path).map_err(|error| anyhow!("读取失败:{error}"))?;
    let encoded = general_purpose::STANDARD.encode(bytes);
    Ok(json!({
        "type": "image_url",
        "image_url": {
            "url": format!("data:{};base64,{encoded}", prepared.mime)
        }
    }))
}

#[derive(Debug, Clone, PartialEq)]
struct PreparedAssistantImage {
    path: PathBuf,
    mime: &'static str,
}

fn prepare_assistant_image(path: &Path) -> Result<PreparedAssistantImage> {
    prepare_assistant_image_with(path, compress_assistant_image_with_sips)
}

fn prepare_assistant_image_with<F>(path: &Path, compress: F) -> Result<PreparedAssistantImage>
where
    F: FnOnce(&Path) -> Result<PathBuf>,
{
    image_mime_for_path(path).ok_or_else(|| anyhow!("不支持的图片格式"))?;
    let meta = fs::metadata(path).map_err(|error| anyhow!("读取失败:{error}"))?;
    if !meta.is_file() {
        return Err(anyhow!("不是文件"));
    }

    let compressed = compress(path)?;
    let compressed_meta =
        fs::metadata(&compressed).map_err(|error| anyhow!("读取压缩图失败:{error}"))?;
    if !compressed_meta.is_file() {
        return Err(anyhow!("图片压缩失败:sips 未生成输出文件"));
    }
    Ok(PreparedAssistantImage {
        path: compressed,
        mime: "image/jpeg",
    })
}

fn compress_assistant_image_with_sips(path: &Path) -> Result<PathBuf> {
    let out = std::env::temp_dir().join(format!("openless-vision-{}.jpg", Uuid::new_v4()));
    let output = Command::new("sips")
        .args([
            "-Z",
            "1600",
            "-s",
            "format",
            "jpeg",
            "-s",
            "formatOptions",
            "80",
        ])
        .arg(path)
        .arg("--out")
        .arg(&out)
        .output()
        .map_err(|error| anyhow!("图片压缩失败:sips 启动失败:{error}"))?;
    if !output.status.success() {
        let stderr = truncate_chars(&String::from_utf8_lossy(&output.stderr), 300);
        let stdout = truncate_chars(&String::from_utf8_lossy(&output.stdout), 300);
        return Err(anyhow!(
            "图片压缩失败:sips 退出码 {:?}, stderr={}, stdout={}",
            output.status.code(),
            stderr,
            stdout
        ));
    }
    Ok(out)
}

fn image_mime_for_path(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("image/png"),
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("webp") => Some("image/webp"),
        Some("gif") => Some("image/gif"),
        _ => None,
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

fn derive_title(session: &AssistantSession) -> String {
    session
        .messages
        .iter()
        .find(|message| message.role == "user")
        .map(|message| message.content.chars().take(24).collect::<String>())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "新会话".to_string())
}

fn chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    let without_trailing = trimmed.strip_suffix('/').unwrap_or(trimmed);
    format!("{without_trailing}/chat/completions")
}

#[derive(Default)]
struct AssistantSseParser {
    buffer: String,
    pending: Vec<u8>,
    content: String,
    tool_calls: Vec<ToolCallDelta>,
    usage: Option<AssistantTokenUsage>,
}

#[derive(Debug, Clone, Default)]
struct ToolCallDelta {
    id: String,
    name: String,
    arguments: String,
}

fn parse_tool_arguments(arguments: &str) -> Value {
    let trimmed = arguments.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        if let Value::String(inner) = &value {
            if let Ok(unwrapped) = serde_json::from_str::<Value>(inner.trim()) {
                return unwrapped;
            }
        }
        return value;
    }
    if let Ok(inner) = serde_json::from_str::<String>(trimmed) {
        if let Ok(unwrapped) = serde_json::from_str::<Value>(inner.trim()) {
            return unwrapped;
        }
    }
    json!({
        "rawArguments": arguments,
        "argumentParseError": INVALID_TOOL_ARGUMENTS_MESSAGE,
    })
}

impl AssistantSseParser {
    fn push_chunk(
        &mut self,
        chunk: &[u8],
        on_delta: &AssistantDeltaCallback,
    ) -> Result<(), LLMError> {
        self.pending.extend_from_slice(chunk);
        drain_complete_utf8(&mut self.buffer, &mut self.pending)?;
        while let Some(idx) = self.buffer.find("\n\n") {
            let event = self.buffer[..idx].to_string();
            self.buffer.drain(..idx + 2);
            self.handle_event(&event, on_delta);
        }
        Ok(())
    }

    fn finish(
        mut self,
        on_delta: &AssistantDeltaCallback,
    ) -> Result<AssistantModelResponse, LLMError> {
        drain_complete_utf8(&mut self.buffer, &mut self.pending)?;
        if !self.pending.is_empty() {
            return Err(LLMError::Network(
                "non-utf8 SSE chunk: stream ended in the middle of a UTF-8 codepoint".to_string(),
            ));
        }
        if !self.buffer.trim().is_empty() {
            let event = self.buffer.clone();
            self.handle_event(&event, on_delta);
        }
        Ok(AssistantModelResponse {
            content: self.content,
            tool_calls: self
                .tool_calls
                .into_iter()
                .filter_map(|call| {
                    if call.name.trim().is_empty() {
                        return None;
                    }
                    let arguments = parse_tool_arguments(&call.arguments);
                    Some(AssistantToolCall {
                        id: if call.id.is_empty() {
                            Uuid::new_v4().to_string()
                        } else {
                            call.id
                        },
                        name: call.name,
                        arguments,
                    })
                })
                .collect(),
            usage: self.usage,
        })
    }

    fn handle_event(&mut self, event: &str, on_delta: &AssistantDeltaCallback) {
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
            let Ok(value) = serde_json::from_str::<Value>(payload) else {
                log::warn!(
                    "[assistant] SSE parse skip payload_chars={}",
                    payload.chars().count()
                );
                continue;
            };
            if let Some(usage) = parse_assistant_token_usage(value.get("usage")) {
                self.usage = Some(usage);
            }
            let delta = &value["choices"][0]["delta"];
            if let Some(content) = delta.get("content").and_then(|value| value.as_str()) {
                if !content.is_empty() {
                    self.content.push_str(content);
                    on_delta(AssistantStreamDelta::Answer(content.to_string()));
                }
            }
            if let Some(reasoning) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(|value| value.as_str())
            {
                if !reasoning.is_empty() {
                    on_delta(AssistantStreamDelta::Reasoning(reasoning.to_string()));
                }
            }
            if let Some(calls) = delta.get("tool_calls").and_then(|value| value.as_array()) {
                for call in calls {
                    self.merge_tool_call_delta(call);
                }
            }
        }
    }

    fn merge_tool_call_delta(&mut self, value: &Value) {
        let index = value
            .get("index")
            .and_then(|value| value.as_u64())
            .unwrap_or(0) as usize;
        while self.tool_calls.len() <= index {
            self.tool_calls.push(ToolCallDelta::default());
        }
        let target = &mut self.tool_calls[index];
        if let Some(id) = value.get("id").and_then(|value| value.as_str()) {
            target.id = id.to_string();
        }
        let function = &value["function"];
        if let Some(name) = function.get("name").and_then(|value| value.as_str()) {
            target.name.push_str(name);
        }
        if let Some(arguments) = function.get("arguments").and_then(|value| value.as_str()) {
            target.arguments.push_str(arguments);
        }
    }
}

fn parse_assistant_token_usage(value: Option<&Value>) -> Option<AssistantTokenUsage> {
    let value = value?;
    let prompt_tokens = value.get("prompt_tokens")?.as_u64()?;
    let completion_tokens = value.get("completion_tokens")?.as_u64()?;
    let total_tokens = value
        .get("total_tokens")
        .and_then(|value| value.as_u64())
        .unwrap_or(prompt_tokens + completion_tokens);
    Some(AssistantTokenUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
    })
}

fn drain_complete_utf8(buffer: &mut String, pending: &mut Vec<u8>) -> Result<(), LLMError> {
    loop {
        match std::str::from_utf8(pending) {
            Ok(value) => {
                buffer.push_str(value);
                pending.clear();
                return Ok(());
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if valid_up_to > 0 {
                    let valid = std::str::from_utf8(&pending[..valid_up_to]).expect("valid utf8");
                    buffer.push_str(valid);
                    pending.drain(..valid_up_to);
                    continue;
                }
                if error.error_len().is_none() {
                    return Ok(());
                }
                return Err(LLMError::Network(format!("non-utf8 SSE chunk: {error}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use parking_lot::Mutex;

    fn parse_chunks(chunks: &[&[u8]]) -> AssistantModelResponse {
        let seen = Arc::new(Mutex::new(String::new()));
        let seen_for_cb = Arc::clone(&seen);
        let callback: AssistantDeltaCallback = Arc::new(move |delta| {
            if let AssistantStreamDelta::Answer(chunk) = delta {
                seen_for_cb.lock().push_str(&chunk);
            }
        });
        let mut parser = AssistantSseParser::default();
        for chunk in chunks {
            parser.push_chunk(chunk, &callback).unwrap();
        }
        let response = parser.finish(&callback).unwrap();
        assert_eq!(*seen.lock(), response.content);
        response
    }

    fn parse_stream_deltas(chunks: &[&[u8]]) -> Vec<AssistantStreamDelta> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_for_cb = Arc::clone(&seen);
        let callback: AssistantDeltaCallback = Arc::new(move |delta| {
            seen_for_cb.lock().push(delta);
        });
        let mut parser = AssistantSseParser::default();
        for chunk in chunks {
            parser.push_chunk(chunk, &callback).unwrap();
        }
        let _ = parser.finish(&callback).unwrap();
        let deltas = seen.lock().clone();
        deltas
    }

    fn parse_tool_call_arguments(arguments: &str) -> Value {
        let event = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "id": "call_args",
                            "type": "function",
                            "function": {
                                "name": "run_command",
                                "arguments": arguments,
                            }
                        }]
                    }
                }]
            })
        );
        let response = parse_chunks(&[event.as_bytes()]);
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].name, "run_command");
        response.tool_calls[0].arguments.clone()
    }

    fn temp_image(name: &str, ext: &str, bytes: &[u8]) -> String {
        let path = std::env::temp_dir().join(format!(
            "openless-assistant-image-{name}-{}.{}",
            std::process::id(),
            ext
        ));
        fs::write(&path, bytes).unwrap();
        path.display().to_string()
    }

    fn tiny_png_bytes() -> Vec<u8> {
        general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
            .unwrap()
    }

    #[test]
    fn assistant_image_prepare_compresses_large_fake_file() {
        let image = temp_image("large", "png", &vec![b'x'; 1_500_001]);
        let compressed = temp_image("large-compressed", "jpg", b"compressed-jpeg");

        let prepared = prepare_assistant_image_with(Path::new(&image), |src| {
            assert_eq!(src, Path::new(&image));
            Ok(PathBuf::from(&compressed))
        })
        .unwrap();

        assert_eq!(
            prepared,
            PreparedAssistantImage {
                path: PathBuf::from(&compressed),
                mime: "image/jpeg",
            }
        );
        let _ = fs::remove_file(image);
        let _ = fs::remove_file(compressed);
    }

    #[test]
    fn assistant_image_prepare_normalizes_small_image_to_jpeg() {
        let image = temp_image("small", "png", b"small-image");
        let compressed = temp_image("small-compressed", "jpg", b"compressed-jpeg");

        let prepared = prepare_assistant_image_with(Path::new(&image), |src| {
            assert_eq!(src, Path::new(&image));
            Ok(PathBuf::from(&compressed))
        })
        .unwrap();

        assert_eq!(
            prepared,
            PreparedAssistantImage {
                path: PathBuf::from(&compressed),
                mime: "image/jpeg",
            }
        );
        let _ = fs::remove_file(image);
        let _ = fs::remove_file(compressed);
    }

    #[test]
    fn assistant_image_prepare_compresses_large_edge_fake_file() {
        let image = temp_image("large-edge", "jpg", b"small-bytes");
        let compressed = temp_image("large-edge-compressed", "jpg", b"compressed-jpeg");

        let prepared =
            prepare_assistant_image_with(Path::new(&image), |_| Ok(PathBuf::from(&compressed)))
                .unwrap();

        assert_eq!(prepared.path, PathBuf::from(&compressed));
        assert_eq!(prepared.mime, "image/jpeg");
        let _ = fs::remove_file(image);
        let _ = fs::remove_file(compressed);
    }

    #[test]
    fn assistant_expert_mode_uses_expert_model_and_enables_thinking() {
        let prefs = UserPreferences {
            assistant_model_id: "fast-model".into(),
            assistant_expert_model_id: "smart-model".into(),
            assistant_expert_mode: true,
            ..UserPreferences::default()
        };

        let selection =
            resolve_assistant_model_selection(&prefs, "ark", Some("global-model".into()));

        assert_eq!(
            selection,
            AssistantModelSelection {
                model: "smart-model".into(),
                thinking_enabled: true,
            }
        );
    }

    #[test]
    fn assistant_image_request_uses_expert_model_even_in_quick_mode() {
        let prefs = UserPreferences {
            assistant_model_id: "fast-model".into(),
            assistant_expert_model_id: "vision-model".into(),
            assistant_expert_mode: false,
            ..UserPreferences::default()
        };

        let selection =
            resolve_assistant_model_selection_for(&prefs, "ark", Some("global-model".into()), true)
                .unwrap();

        assert_eq!(
            selection,
            AssistantModelSelection {
                model: "vision-model".into(),
                thinking_enabled: true,
            }
        );
    }

    #[test]
    fn assistant_image_request_requires_configured_expert_model() {
        let prefs = UserPreferences {
            assistant_model_id: "fast-model".into(),
            assistant_expert_model_id: "   ".into(),
            assistant_expert_mode: false,
            ..UserPreferences::default()
        };

        let error =
            resolve_assistant_model_selection_for(&prefs, "ark", Some("global-model".into()), true)
                .unwrap_err();

        assert_eq!(error.to_string(), VISION_MODEL_REQUIRED_MESSAGE);
    }

    #[test]
    fn assistant_text_request_keeps_existing_quick_model_selection() {
        let prefs = UserPreferences {
            assistant_model_id: "fast-model".into(),
            assistant_expert_model_id: "vision-model".into(),
            assistant_expert_mode: false,
            llm_thinking_enabled: true,
            ..UserPreferences::default()
        };

        let original =
            resolve_assistant_model_selection(&prefs, "ark", Some("global-model".into()));
        let selection = resolve_assistant_model_selection_for(
            &prefs,
            "ark",
            Some("global-model".into()),
            false,
        )
        .unwrap();

        assert_eq!(selection, original);
        assert_eq!(
            selection,
            AssistantModelSelection {
                model: "fast-model".into(),
                thinking_enabled: false,
            }
        );
    }

    #[test]
    fn assistant_custom_source_uses_assistant_key_and_normalized_base_url() {
        let prefs = UserPreferences {
            assistant_custom_base_url: "https://api.openai.com/v1/chat/completions".into(),
            ..UserPreferences::default()
        };

        let source = resolve_assistant_client_source(
            &prefs,
            "ark",
            Some("https://ark.cn-beijing.volces.com/api/v3/chat/completions".into()),
        );

        assert_eq!(
            source,
            AssistantClientSource {
                custom: true,
                provider_id: "assistant-custom".into(),
                display_name: "Stype Assistant Custom",
                base_url: "https://api.openai.com/v1".into(),
                api_key_account: CredentialAccount::AssistantApiKey,
            }
        );
    }

    #[test]
    fn assistant_empty_custom_source_keeps_global_chain() {
        let prefs = UserPreferences {
            assistant_custom_base_url: "  ".into(),
            ..UserPreferences::default()
        };

        let source = resolve_assistant_client_source(
            &prefs,
            "ark",
            Some("https://ark.cn-beijing.volces.com/api/v3/chat/completions".into()),
        );

        assert_eq!(
            source,
            AssistantClientSource {
                custom: false,
                provider_id: "ark".into(),
                display_name: "Stype Assistant",
                base_url: "https://ark.cn-beijing.volces.com/api/v3".into(),
                api_key_account: CredentialAccount::ArkApiKey,
            }
        );
    }

    #[test]
    fn assistant_expert_mode_without_expert_model_follows_quick_model_chain() {
        let prefs = UserPreferences {
            assistant_model_id: String::new(),
            assistant_expert_model_id: "   ".into(),
            assistant_expert_mode: true,
            ..UserPreferences::default()
        };

        let selection =
            resolve_assistant_model_selection(&prefs, "ark", Some("global-model".into()));

        assert_eq!(
            selection,
            AssistantModelSelection {
                model: "global-model".into(),
                thinking_enabled: true,
            }
        );
    }

    #[test]
    fn assistant_quick_mode_uses_quick_model_chain_and_disables_thinking() {
        let prefs = UserPreferences {
            assistant_model_id: "fast-model".into(),
            assistant_expert_model_id: "smart-model".into(),
            assistant_expert_mode: false,
            llm_thinking_enabled: true,
            ..UserPreferences::default()
        };

        let selection =
            resolve_assistant_model_selection(&prefs, "ark", Some("global-model".into()));

        assert_eq!(
            selection,
            AssistantModelSelection {
                model: "fast-model".into(),
                thinking_enabled: false,
            }
        );
    }

    #[test]
    fn estimate_tokens_scales_with_content() {
        let small = vec![json!({"role": "user", "content": "hi"})];
        let big = vec![json!({"role": "user", "content": "x".repeat(3000)})];
        assert!(estimate_message_tokens(&small) < estimate_message_tokens(&big));
        // 3000 字符约 1000 token(÷3),量级合理。
        assert!(estimate_message_tokens(&big) >= 900);
    }

    #[test]
    fn sse_parser_emits_reasoning_separately_from_answer() {
        let event =
            r#"data: {"choices":[{"delta":{"reasoning_content":"先看需求","content":"结论"}}]}"#;
        let deltas = parse_stream_deltas(&[event.as_bytes(), b"\n\n"]);

        assert_eq!(
            deltas,
            vec![
                AssistantStreamDelta::Answer("结论".to_string()),
                AssistantStreamDelta::Reasoning("先看需求".to_string()),
            ]
        );
    }

    #[test]
    fn safe_tail_start_cuts_on_user_boundary_and_protects_system() {
        // system, user, assistant(tool_calls), tool, assistant, user, assistant
        let full = vec![
            json!({"role": "system", "content": "s"}),
            json!({"role": "user", "content": "q1"}),
            json!({"role": "assistant", "content": null, "tool_calls": []}),
            json!({"role": "tool", "content": "r"}),
            json!({"role": "assistant", "content": "a1"}),
            json!({"role": "user", "content": "q2"}),
            json!({"role": "assistant", "content": "a2"}),
        ];
        // keep_tail=3 → 从下标 4 往前找 user → 下标 5(q2),尾部以 user 开头不切断 tool 配对。
        let start = safe_tail_start(&full, 3);
        assert_eq!(full[start].get("role").unwrap(), "user");
        assert!(start >= 1, "永远保护 system(full[0])");
    }

    #[test]
    fn safe_tail_start_short_history_returns_one() {
        let full = vec![
            json!({"role": "system", "content": "s"}),
            json!({"role": "user", "content": "q"}),
        ];
        assert_eq!(safe_tail_start(&full, 6), 1);
    }

    #[test]
    fn middle_as_text_drops_empty_and_keeps_role_content() {
        let middle = vec![
            json!({"role": "user", "content": "问题"}),
            json!({"role": "assistant", "content": null}),
            json!({"role": "assistant", "content": "回答"}),
        ];
        let text = middle_as_text(&middle);
        assert!(text.contains("user: 问题"));
        assert!(text.contains("assistant: 回答"));
        assert!(!text.contains("null"));
    }

    #[test]
    fn failed_tool_history_can_be_closed_with_persisted_assistant_answer() {
        let root = std::env::temp_dir().join(format!(
            "openless-assistant-engine-failure-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let store = AssistantStore::new_at(root.clone()).unwrap();
        let mut session = store.create("system snapshot".to_string()).unwrap();
        session
            .messages
            .push(AssistantMessage::user("执行一个会失败的工具".to_string()));
        session
            .messages
            .push(AssistantMessage::assistant_tool_calls(vec![
                AssistantToolCall {
                    id: "call_failed".to_string(),
                    name: "missing_tool".to_string(),
                    arguments: json!({}),
                },
            ]));
        session.messages.push(AssistantMessage::tool(
            "call_failed".to_string(),
            r#"{"ok":false,"content":"unknown tool: missing_tool"}"#.to_string(),
        ));
        store.save(&session).unwrap();

        append_persisted_failure_answer(&store, &mut session, "模型调用失败:network error: boom")
            .unwrap();

        let loaded = store.get(&session.id).unwrap().unwrap();
        let last = loaded.messages.last().unwrap();
        assert_eq!(last.role, "assistant");
        assert!(last.content.contains("该操作未能完成"));
        assert!(last.content.contains("boom"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn openai_messages_keeps_text_content_for_user_without_images() {
        let mut session = AssistantSession::new("system snapshot".to_string());
        session
            .messages
            .push(AssistantMessage::user("只问文字".to_string()));

        let messages = openai_messages(&session);

        assert_eq!(messages[1]["role"], "user");
        assert_eq!(messages[1]["content"], "只问文字");
    }

    #[test]
    fn openai_messages_builds_image_only_multimodal_content() {
        let image = temp_image("only", "png", &tiny_png_bytes());
        let mut session = AssistantSession::new("system snapshot".to_string());
        session.messages.push(AssistantMessage::user_with_images(
            String::new(),
            vec![image.clone()],
        ));

        let messages = openai_messages(&session);
        let content = messages[1]["content"].as_array().unwrap();

        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "image_url");
        assert!(content[0]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert_eq!(content[1], json!({"type": "text", "text": ""}));
        let _ = fs::remove_file(image);
    }

    #[test]
    fn openai_messages_have_images_detects_multimodal_request() {
        let image = temp_image("detect", "png", &tiny_png_bytes());
        let mut session = AssistantSession::new("system snapshot".to_string());
        session.messages.push(AssistantMessage::user_with_images(
            "看图".to_string(),
            vec![image.clone()],
        ));

        let messages = openai_messages(&session);

        assert!(openai_messages_have_images(&messages));
        let _ = fs::remove_file(image);
    }

    #[test]
    fn openai_messages_builds_mixed_image_and_text_content() {
        let image = temp_image("mixed", "png", &tiny_png_bytes());
        let mut session = AssistantSession::new("system snapshot".to_string());
        session.messages.push(AssistantMessage::user_with_images(
            "请看这张图".to_string(),
            vec![image.clone()],
        ));

        let messages = openai_messages(&session);
        let content = messages[1]["content"].as_array().unwrap();

        assert!(content[0]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert_eq!(content[1], json!({"type": "text", "text": "请看这张图"}));
        let _ = fs::remove_file(image);
    }

    #[test]
    fn openai_messages_skips_failed_image_and_keeps_failure_in_text() {
        let mut session = AssistantSession::new("system snapshot".to_string());
        session.messages.push(AssistantMessage::user_with_images(
            "分析附件".to_string(),
            vec!["/not-found/missing.png".to_string()],
        ));

        let messages = openai_messages(&session);
        let content = messages[1]["content"].as_str().unwrap();

        assert!(content.contains("分析附件"));
        assert!(content.contains("图片附加失败"));
    }

    #[test]
    fn auto_screenshot_user_message_is_detected_as_latest_user_turn() {
        let mut session = AssistantSession::new("system snapshot".to_string());
        session
            .messages
            .push(AssistantMessage::user("请截图".to_string()));
        assert!(!latest_user_is_auto_screenshot(&session));

        session.messages.push(AssistantMessage::user_with_images(
            AUTO_SCREENSHOT_USER_TEXT.to_string(),
            vec!["/tmp/shot.png".to_string()],
        ));

        assert!(latest_user_is_auto_screenshot(&session));
    }

    #[test]
    fn openai_messages_filters_orphan_tool_messages() {
        let mut session = AssistantSession::new("system snapshot".to_string());
        session
            .messages
            .push(AssistantMessage::user("查一下".to_string()));
        session
            .messages
            .push(AssistantMessage::assistant_tool_calls(vec![
                AssistantToolCall {
                    id: "call_ok".to_string(),
                    name: "web_search".to_string(),
                    arguments: json!({"query": "today"}),
                },
            ]));
        session.messages.push(AssistantMessage::tool(
            "call_ok".to_string(),
            r#"{"ok":true,"content":"result"}"#.to_string(),
        ));
        session.messages.push(AssistantMessage::tool(
            "orphan".to_string(),
            r#"{"ok":false,"content":"old broken tool"}"#.to_string(),
        ));
        session
            .messages
            .push(AssistantMessage::assistant("已完成".to_string()));

        let messages = openai_messages(&session);

        let tool_messages: Vec<&Value> = messages
            .iter()
            .filter(|message| message["role"] == "tool")
            .collect();
        assert_eq!(tool_messages.len(), 1);
        assert_eq!(tool_messages[0]["tool_call_id"], "call_ok");
        assert!(!messages
            .iter()
            .any(|message| { message["role"] == "tool" && message["tool_call_id"] == "orphan" }));
    }

    #[test]
    fn sse_parser_reassembles_split_tool_call_frames() {
        let first = br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"pa"}}]}}]}"#;
        let second = br#"

data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"~/a.txt\"}"}}]}}]}

data: [DONE]

"#;
        let response = parse_chunks(&[first, second]);
        assert!(response.content.is_empty());
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].id, "call_1");
        assert_eq!(response.tool_calls[0].name, "read_file");
        assert_eq!(response.tool_calls[0].arguments["path"], "~/a.txt");
    }

    #[test]
    fn sse_parser_captures_usage_from_final_chunk() {
        let response = parse_chunks(&[br#"data: {"choices":[{"delta":{"content":"ok"}}]}

data: {"choices":[{"delta":{}}],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15}}

data: [DONE]

"#]);

        assert_eq!(response.content, "ok");
        assert_eq!(
            response.usage,
            Some(AssistantTokenUsage {
                prompt_tokens: 12,
                completion_tokens: 3,
                total_tokens: 15,
            })
        );
    }

    #[test]
    fn sse_parser_parses_tool_arguments_with_leading_whitespace() {
        let arguments = parse_tool_call_arguments(r#" {"command":"echo hi"}"#);
        assert_eq!(arguments["command"], "echo hi");
        assert!(arguments.get("rawArguments").is_none());
    }

    #[test]
    fn sse_parser_parses_tool_arguments_with_trailing_whitespace() {
        let arguments = parse_tool_call_arguments(r#"{"command":"echo hi"} "#);
        assert_eq!(arguments["command"], "echo hi");
        assert!(arguments.get("rawArguments").is_none());
    }

    #[test]
    fn sse_parser_parses_well_formed_tool_arguments() {
        let arguments = parse_tool_call_arguments(r#"{"command":"echo hi"}"#);
        assert_eq!(arguments["command"], "echo hi");
        assert!(arguments.get("rawArguments").is_none());
    }

    #[test]
    fn sse_parser_streams_text_and_handles_utf8_split() {
        let chunk1 = "data: {\"choices\":[{\"delta\":{\"content\":\"你".as_bytes();
        let chunk2 = "好\"}}]}\n\ndata: [DONE]\n\n".as_bytes();
        let response = parse_chunks(&[chunk1, chunk2]);
        assert_eq!(response.content, "你好");
        assert!(response.tool_calls.is_empty());
    }
}
