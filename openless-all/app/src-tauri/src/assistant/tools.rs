use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use arboard::Clipboard;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::assistant::memory::{AssistantMemoryStore, MemoryToolInput};
use crate::assistant::skills::AssistantSkillStore;
use crate::insertion::TextInserter;
use crate::polish::shared_http_client;
use crate::types::{InsertStatus, UserPreferences};

const DELEGATE_TO_AGENT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const DELEGATE_TO_AGENT_STDOUT_TAIL_CHARS: usize = 3000;
const RUN_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const SEND_TO_MACHINE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_WEB_FETCH_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct AssistantRuntime {
    pub confirm_broker: ConfirmBroker,
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
}

impl AssistantRuntime {
    pub fn new() -> Self {
        Self {
            confirm_broker: ConfirmBroker::new(),
            cancel_flag: Mutex::new(None),
        }
    }

    pub fn set_cancel_flag(&self, flag: Option<Arc<AtomicBool>>) {
        *self.cancel_flag.lock() = flag;
    }

    pub fn cancel_current(&self) {
        if let Some(flag) = self.cancel_flag.lock().as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

#[derive(Clone, Default)]
pub struct ConfirmBroker {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
}

impl ConfirmBroker {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn request(&self, app: &AppHandle, summary: String) -> bool {
        let id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id.clone(), tx);
        let _ = app.emit(
            "assistant:confirm",
            json!({
                "id": id,
                "summary": summary,
                "timeoutSeconds": 60,
            }),
        );
        let allowed = tokio::time::timeout(Duration::from_secs(60), rx)
            .await
            .ok()
            .and_then(|result| result.ok())
            .unwrap_or(false);
        self.pending.lock().remove(&id);
        allowed
    }

    pub fn reply(&self, id: &str, allow: bool) -> bool {
        self.pending
            .lock()
            .remove(id)
            .map(|tx| tx.send(allow).is_ok())
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolExecutionResult {
    pub ok: bool,
    pub content: String,
}

pub struct ToolContext<'a> {
    pub app: &'a AppHandle,
    pub session_id: String,
    pub prefs: &'a UserPreferences,
    pub memory: &'a AssistantMemoryStore,
    pub skills: &'a AssistantSkillStore,
    pub confirm: &'a ConfirmBroker,
}

pub struct ToolRegistry {
    schemas: Vec<Value>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            schemas: tool_schemas(),
        }
    }

    pub fn schemas(&self) -> Value {
        Value::Array(self.schemas.clone())
    }

    pub fn schemas_without(&self, excluded_names: &[&str]) -> Value {
        Value::Array(
            self.schemas
                .iter()
                .filter(|schema| {
                    let name = schema
                        .get("function")
                        .and_then(|function| function.get("name"))
                        .and_then(|name| name.as_str())
                        .unwrap_or_default();
                    !excluded_names.iter().any(|excluded| *excluded == name)
                })
                .cloned()
                .collect(),
        )
    }

    pub async fn execute(
        &self,
        name: &str,
        args: &Value,
        ctx: &ToolContext<'_>,
    ) -> ToolExecutionResult {
        match self.execute_inner(name, args, ctx).await {
            Ok(content) => ToolExecutionResult { ok: true, content },
            Err(error) => ToolExecutionResult {
                ok: false,
                content: error.to_string(),
            },
        }
    }

    async fn execute_inner(
        &self,
        name: &str,
        args: &Value,
        ctx: &ToolContext<'_>,
    ) -> Result<String> {
        match name {
            "open_url" => open_url(required_str(args, "url")?),
            "open_app" => open_app(required_str(args, "name")?),
            "web_search" => web_search(required_str(args, "query")?).await,
            "web_fetch" => web_fetch(required_str(args, "url")?).await,
            "read_clipboard" => read_clipboard(),
            "set_clipboard" => set_clipboard(required_str(args, "text")?),
            "insert_text" => insert_text(required_str(args, "text")?, ctx.prefs),
            "take_screenshot" => take_screenshot(),
            "list_dir" => list_dir(required_str(args, "path")?),
            "read_file" => read_file(required_str(args, "path")?),
            "write_file" => write_file(args),
            "send_to_machine" => send_to_machine(args, ctx).await,
            "run_command" => run_command(args, ctx).await,
            "delegate_to_agent" => delegate_to_agent(args, ctx).await,
            "memory" => memory_tool(args, ctx),
            "skills_list" => {
                let list = ctx.skills.list()?;
                Ok(serde_json::to_string(&list)?)
            }
            "skill_view" => {
                let skill = ctx.skills.view(required_str(args, "name")?)?;
                Ok(skill.body)
            }
            other => Err(anyhow!("unknown tool: {other}")),
        }
    }
}

fn tool_schemas() -> Vec<Value> {
    vec![
        schema(
            "open_url",
            "打开 http/https URL",
            json!({"url": {"type": "string"}}),
            vec!["url"],
        ),
        schema(
            "open_app",
            "打开本机应用",
            json!({"name": {"type": "string"}}),
            vec!["name"],
        ),
        schema("read_clipboard", "读取剪贴板文本", json!({}), vec![]),
        schema(
            "web_search",
            "联网搜索实时信息，返回前 5 条结果的标题、摘要和链接",
            json!({"query": {"type": "string"}}),
            vec!["query"],
        ),
        schema(
            "web_fetch",
            "读取网页正文文本，适合打开搜索结果进一步核实",
            json!({"url": {"type": "string"}}),
            vec!["url"],
        ),
        schema(
            "set_clipboard",
            "写入剪贴板文本",
            json!({"text": {"type": "string"}}),
            vec!["text"],
        ),
        schema(
            "insert_text",
            "把文本插入当前光标",
            json!({"text": {"type": "string"}}),
            vec!["text"],
        ),
        schema(
            "take_screenshot",
            "截取主屏并返回临时 PNG 路径",
            json!({}),
            vec![],
        ),
        schema(
            "list_dir",
            "列出家目录内非敏感目录",
            json!({"path": {"type": "string"}}),
            vec!["path"],
        ),
        schema(
            "read_file",
            "读取家目录内非敏感文件",
            json!({"path": {"type": "string"}}),
            vec!["path"],
        ),
        schema(
            "write_file",
            "写入文件到安全目录(Desktop、Documents/StypeOutput、Downloads)，默认不覆盖已有文件",
            json!({
                "path": {"type": "string"},
                "content": {"type": "string"},
                "overwrite": {"type": "boolean"}
            }),
            vec!["path", "content"],
        ),
        schema(
            "send_to_machine",
            "通过 scp -r 发送文件到 ~/.ssh/config Host",
            json!({"host": {"type": "string"}, "source": {"type": "string"}, "dest": {"type": "string"}}),
            vec!["host", "source", "dest"],
        ),
        schema(
            "run_command",
            "执行本机 shell 命令",
            json!({"command": {"type": "string"}}),
            vec!["command"],
        ),
        schema(
            "delegate_to_agent",
            "委托本机 codex agent(能写代码/改文件/多步任务)",
            json!({"prompt": {"type": "string"}}),
            vec!["prompt"],
        ),
        schema(
            "memory",
            "增删改 MEMORY.md 或 USER.md",
            json!({
                "target": {"type": "string", "enum": ["memory", "user"]},
                "action": {"type": "string", "enum": ["add", "replace", "remove"]},
                "text": {"type": "string"},
                "matchText": {"type": "string"}
            }),
            vec!["target", "action"],
        ),
        schema(
            "skills_list",
            "列出已启用 skill 名称和描述",
            json!({}),
            vec![],
        ),
        schema(
            "skill_view",
            "读取单个 skill 全文",
            json!({"name": {"type": "string"}}),
            vec!["name"],
        ),
    ]
}

fn schema(name: &str, description: &str, properties: Value, required: Vec<&str>) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": required,
            }
        }
    })
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| anyhow!("missing argument: {key}"))
}

/// 容忍无协议头的 URL(模型/用户常传 "github.com"):自动补 https://,更人性化。
fn normalize_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

fn open_url(url: &str) -> Result<String> {
    let normalized = normalize_url(url);
    let parsed = url::Url::parse(&normalized).context("URL 无效")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(anyhow!("只允许打开 http/https URL"));
    }
    open_target(&normalized)?;
    Ok(format!("已打开 {normalized}"))
}

fn open_app(name: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .args(["-a", name])
            .status()
            .with_context(|| format!("打开应用失败: {name}"))?;
        Ok(format!("已打开应用 {name}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        open_target(name)?;
        Ok(format!("已请求打开应用 {name}"))
    }
}

fn open_target(target: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(target).status();
    #[cfg(target_os = "windows")]
    let status = Command::new("cmd")
        .args(["/C", "start", "", target])
        .status();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = Command::new("xdg-open").arg(target).status();
    let status = status.context("启动 open 命令失败")?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!("open 命令失败: exit={:?}", status.code()))
    }
}

fn read_clipboard() -> Result<String> {
    let text = Clipboard::new()?.get_text()?;
    Ok(text)
}

async fn web_search(query: &str) -> Result<String> {
    let client = shared_http_client("https://www.sogou.com", 10);
    let mut search_url =
        url::Url::parse("https://www.sogou.com/web").context("搜索请求 URL 初始化失败")?;
    search_url.query_pairs_mut().append_pair("query", query);
    let response = client
        .get(search_url)
        .header("User-Agent", "Mozilla/5.0")
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .send()
        .await
        .map_err(search_request_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("搜索失败:HTTP {}", status.as_u16()));
    }
    let html = response
        .text()
        .await
        .map_err(|error| anyhow!("搜索失败:读取响应失败:{error}"))?;
    let html_len = html.len();
    let results = parse_sogou_html(&html);
    if results.is_empty() {
        return Ok(format!(
            "搜索完成，但未解析到结果(HTTP {},内容长度 {} 字节)。",
            status.as_u16(),
            html_len
        ));
    }
    Ok(format_search_results(&results))
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 0b0100_0000)
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(std::net::IpAddr::V4(mapped_v4));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg0 & 0xfe00) == 0xfc00
                || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

fn validate_public_fetch_url(parsed: &url::Url) -> Result<()> {
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(anyhow!("只支持读取 http/https URL"));
    }
    let host_str = parsed
        .host_str()
        .map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .ok_or_else(|| anyhow!("URL 缺少有效主机名"))?;
    if host_str == "localhost"
        || host_str.ends_with(".localhost")
        || host_str.ends_with(".local")
        || host_str.ends_with(".internal")
    {
        return Err(anyhow!("安全策略拒绝读取本机或内网地址: {host_str}"));
    }
    if let Ok(ip) = host_str.parse::<std::net::IpAddr>() {
        if is_disallowed_ip(ip) {
            return Err(anyhow!("安全策略拒绝读取本机或私有网络 IP: {ip}"));
        }
    }
    Ok(())
}

fn strip_tag_blocks_case_insensitive(input: &str, tag_name: &str) -> String {
    let open_pat = format!("<{tag_name}");
    let close_pat = format!("</{tag_name}>");
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let lower = input.to_ascii_lowercase();
    while let Some(rel_start) = lower[cursor..].find(&open_pat) {
        let abs_start = cursor + rel_start;
        let after_name = abs_start + open_pat.len();
        let valid_boundary = lower
            .as_bytes()
            .get(after_name)
            .is_none_or(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
        if !valid_boundary {
            out.push_str(&input[cursor..after_name]);
            cursor = after_name;
            continue;
        }
        out.push_str(&input[cursor..abs_start]);
        if let Some(rel_end) = lower[after_name..].find(&close_pat) {
            cursor = after_name + rel_end + close_pat.len();
        } else {
            return out;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

fn extract_readable_web_content(content_type: Option<&str>, body: &str) -> String {
    let ct = content_type.unwrap_or_default().to_ascii_lowercase();
    if ct.contains("application/json") || ct.contains("text/plain") || ct.contains("text/markdown")
    {
        return body.trim().to_string();
    }

    let mut cleaned = strip_tag_blocks_case_insensitive(body, "script");
    cleaned = strip_tag_blocks_case_insensitive(&cleaned, "style");
    cleaned = strip_tag_blocks_case_insensitive(&cleaned, "noscript");
    cleaned = strip_tag_blocks_case_insensitive(&cleaned, "svg");

    let mut text = String::with_capacity(cleaned.len());
    let mut cursor = 0usize;
    while cursor < cleaned.len() {
        let rest = &cleaned[cursor..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                cursor += end + 3;
                continue;
            }
            break;
        }
        if let Some(rel_lt) = rest.find('<') {
            text.push_str(&rest[..rel_lt]);
            let tag_slice = &rest[rel_lt..];
            if let Some(rel_gt) = tag_slice.find('>') {
                let tag_lower = tag_slice[..=rel_gt].to_ascii_lowercase();
                if [
                    "<br", "</p>", "</div>", "</li>", "</tr>", "</h1>", "</h2>", "</h3>", "</h4>",
                    "</h5>", "</h6>", "</article>", "</section>", "</header>", "</footer>",
                    "</blockquote>", "</pre>",
                ]
                .iter()
                .any(|marker| tag_lower.starts_with(marker))
                {
                    text.push('\n');
                } else {
                    text.push(' ');
                }
                cursor += rel_lt + rel_gt + 1;
            } else {
                break;
            }
        } else {
            text.push_str(rest);
            break;
        }
    }

    let decoded = decode_html_entities(&text);
    let mut lines = Vec::new();
    let mut prev_blank = true;
    for raw_line in decoded.lines() {
        let line = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if !prev_blank {
                lines.push(String::new());
                prev_blank = true;
            }
        } else {
            lines.push(line);
            prev_blank = false;
        }
    }
    lines.join("\n").trim().to_string()
}

async fn web_fetch(url: &str) -> Result<String> {
    let parsed = url::Url::parse(url).context("URL 无效")?;
    validate_public_fetch_url(&parsed)?;
    let client = shared_http_client(parsed.as_str(), 12);
    let mut response = client
        .get(parsed.as_str())
        .header("User-Agent", "Stype Assistant/1.3 (+https://stype.sopc.club)")
        .header(
            "Accept",
            "text/markdown, text/html;q=0.9, text/plain;q=0.8, application/json;q=0.7",
        )
        .send()
        .await
        .map_err(fetch_request_error)?;
    validate_public_fetch_url(response.url())?;
    if !response.status().is_success() {
        return Err(anyhow!("网页读取失败:HTTP {}", response.status().as_u16()));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| anyhow!("网页读取失败:读取响应失败:{error}"))?
    {
        let remaining = MAX_WEB_FETCH_BYTES.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if bytes.len() >= MAX_WEB_FETCH_BYTES {
            break;
        }
    }
    let raw_body = String::from_utf8_lossy(&bytes);
    let readable = extract_readable_web_content(content_type.as_deref(), &raw_body);
    Ok(truncate_chars(&readable, 4000))
}

fn search_request_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        anyhow!("搜索失败:网络超时")
    } else {
        anyhow!("搜索失败:网络错误:{error}")
    }
}

fn fetch_request_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        anyhow!("网页读取失败:网络超时")
    } else {
        anyhow!("网页读取失败:网络错误:{error}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchResult {
    title: String,
    snippet: String,
    url: String,
}

fn parse_sogou_html(html: &str) -> Vec<SearchResult> {
    let mut results = Vec::new();
    let mut rest = html;

    while let Some(class_pos) = rest.find("vrwrap") {
        let Some(div_start_rel) = rest[..class_pos].rfind("<div") else {
            rest = &rest[class_pos + "vrwrap".len()..];
            continue;
        };
        let after_div = &rest[div_start_rel..];
        let block_end = after_div
            .find("<!-- z -->")
            .map(|idx| idx + "<!-- z -->".len())
            .unwrap_or(after_div.len());
        let block = &after_div[..block_end];
        rest = &after_div[block_end..];

        let Some((title, href, h3_end)) = extract_sogou_title_link(block) else {
            continue;
        };
        let snippet = extract_sogou_snippet(block, h3_end);
        if !title.is_empty() && !href.is_empty() {
            results.push(SearchResult {
                title,
                snippet,
                url: normalize_sogou_href(href),
            });
        }
        if results.len() >= 5 {
            break;
        }
    }
    results
}

fn extract_sogou_title_link(block: &str) -> Option<(String, String, usize)> {
    let h3_start = block.find("<h3")?;
    let h3 = &block[h3_start..];
    let h3_tag_end = h3.find('>')?;
    let h3_end = h3.find("</h3>")?;
    let h3_body = &h3[h3_tag_end + 1..h3_end];
    let a_start = h3_body.find("<a")?;
    let a = &h3_body[a_start..];
    let a_tag_end = a.find('>')?;
    let a_tag = &a[..a_tag_end];
    let href = extract_attr(a_tag, "href")?;
    let a_body = &a[a_tag_end + 1..a.find("</a>")?];
    Some((
        clean_html_text(a_body),
        href,
        h3_start + h3_end + "</h3>".len(),
    ))
}

fn extract_sogou_snippet(block: &str, h3_end: usize) -> String {
    let after_title = block.get(h3_end..).unwrap_or(block);
    if let Some(snippet) =
        extract_first_element_with_class(after_title, &["star-wiki", "space-txt", "ft"])
    {
        return snippet;
    }
    extract_first_paragraph(after_title).unwrap_or_default()
}

fn extract_first_element_with_class(input: &str, class_needles: &[&str]) -> Option<String> {
    let mut rest = input;
    while let Some(tag_start) = rest.find('<') {
        rest = &rest[tag_start..];
        let tag_end = rest.find('>')?;
        let tag = &rest[..tag_end];
        let Some(tag_name) = extract_tag_name(tag) else {
            rest = &rest[tag_end + 1..];
            continue;
        };
        if !matches!(tag_name.as_str(), "div" | "p") {
            rest = &rest[tag_end + 1..];
            continue;
        }
        let class = extract_attr(tag, "class").unwrap_or_default();
        if class_needles.iter().any(|needle| class.contains(needle)) {
            let body_start = tag_end + 1;
            let close_tag = format!("</{tag_name}>");
            if let Some(close_start) = rest[body_start..].find(&close_tag) {
                let snippet = clean_html_text(&rest[body_start..body_start + close_start]);
                if !snippet.is_empty() {
                    return Some(snippet);
                }
            }
        }
        rest = &rest[tag_end + 1..];
    }
    None
}

fn extract_tag_name(tag: &str) -> Option<String> {
    let tag = tag.strip_prefix('<')?.trim_start();
    if tag.starts_with('/') || tag.starts_with('!') {
        return None;
    }
    let end = tag
        .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
        .unwrap_or(tag.len());
    if end == 0 {
        None
    } else {
        Some(tag[..end].to_ascii_lowercase())
    }
}

fn extract_first_paragraph(input: &str) -> Option<String> {
    let mut rest = input;
    while let Some(p_start) = rest.find("<p") {
        let p = &rest[p_start..];
        let p_tag_end = p.find('>')?;
        let p_body = &p[p_tag_end + 1..p.find("</p>")?];
        let snippet = clean_html_text(p_body);
        if !snippet.is_empty() {
            return Some(snippet);
        }
        rest = &p[p_tag_end + 1..];
    }
    None
}

fn format_search_results(results: &[SearchResult]) -> String {
    results
        .iter()
        .enumerate()
        .map(|(idx, result)| {
            let snippet = if result.snippet.is_empty() {
                "（无摘要）".to_string()
            } else {
                result.snippet.clone()
            };
            format!(
                "{}. {}\n摘要: {}\n链接: {}",
                idx + 1,
                result.title,
                snippet,
                result.url
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let start = tag.find(&needle)? + needle.len();
    let value = tag[start..].trim_start();
    let quote = value.chars().next()?;
    if quote == '"' || quote == '\'' {
        let value = &value[quote.len_utf8()..];
        let end = value.find(quote)?;
        Some(decode_html_entities(&value[..end]))
    } else {
        let end = value
            .find(|ch: char| ch.is_whitespace() || ch == '>')
            .unwrap_or(value.len());
        Some(decode_html_entities(&value[..end]))
    }
}

fn normalize_sogou_href(href: String) -> String {
    if href.starts_with("//") {
        format!("https:{href}")
    } else if href.starts_with('/') {
        format!("https://www.sogou.com{href}")
    } else if href.starts_with('?') {
        format!("https://www.sogou.com/web{href}")
    } else {
        href
    }
}

fn clean_html_text(input: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let entity = &rest[start..];
        let Some(end) = entity.find(';') else {
            out.push_str(entity);
            return out;
        };
        let name = &entity[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "#39" | "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            _ if name.starts_with("#x") || name.starts_with("#X") => {
                u32::from_str_radix(&name[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push_str(&entity[..end + 1]);
        }
        rest = &entity[end + 1..];
    }
    out.push_str(rest);
    out
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut out: String = input.chars().take(max_chars).collect();
    if input.chars().count() > max_chars {
        out.push_str("\n\n[已截断]");
    }
    out
}

fn set_clipboard(text: &str) -> Result<String> {
    Clipboard::new()?.set_text(text.to_string())?;
    Ok("剪贴板已更新".to_string())
}

fn insert_text(text: &str, prefs: &UserPreferences) -> Result<String> {
    let status = TextInserter::new().insert(
        text,
        prefs.restore_clipboard_after_paste,
        prefs.paste_shortcut,
    );
    match status {
        InsertStatus::Failed => Err(anyhow!("插入失败")),
        other => Ok(format!("插入状态: {other:?}")),
    }
}

fn take_screenshot() -> Result<String> {
    crate::screenshot::capture_screen_to_file()
        .map(|path| path.display().to_string())
        .ok_or_else(|| anyhow!("截图失败，可能缺少屏幕录制权限"))
}

fn list_dir(path: &str) -> Result<String> {
    let path = resolve_safe_home_path(path)?;
    if !path.is_dir() {
        return Err(anyhow!("不是目录: {}", path.display()));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&path)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        let suffix = if meta.is_dir() { "/" } else { "" };
        entries.push(format!("{}{}", entry.file_name().to_string_lossy(), suffix));
    }
    entries.sort();
    Ok(entries.join("\n"))
}

fn read_file(path: &str) -> Result<String> {
    let path = resolve_safe_home_path(path)?;
    if !path.is_file() {
        return Err(anyhow!("不是文件: {}", path.display()));
    }
    let bytes = fs::read(&path)?;
    if bytes.len() > 256 * 1024 {
        return Err(anyhow!("文件超过 256KB，拒绝读取"));
    }
    String::from_utf8(bytes).map_err(|_| anyhow!("只支持 UTF-8 文本文件"))
}

fn write_file(args: &Value) -> Result<String> {
    let path = required_str(args, "path")?;
    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing argument: content"))?;
    let overwrite = args
        .get("overwrite")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let target = resolve_safe_write_path(path, overwrite)?;
    fs::write(&target, content).with_context(|| format!("写入失败: {}", target.display()))?;
    let canonical = target
        .canonicalize()
        .with_context(|| format!("写入后路径不可用: {}", target.display()))?;
    Ok(format!("已写入文件: {}", canonical.display()))
}

async fn send_to_machine(args: &Value, ctx: &ToolContext<'_>) -> Result<String> {
    let host = required_str(args, "host")?;
    let source = required_str(args, "source")?;
    let dest = required_str(args, "dest")?;
    let hosts = parse_ssh_config_hosts(&default_ssh_config_path());
    if !hosts.iter().any(|candidate| candidate == host) {
        return Err(anyhow!("Host 不在 ~/.ssh/config 中: {host}"));
    }
    let source_path = resolve_safe_home_path(source)?;
    let summary = format!("发送 {} 到 {host}:{dest}", source_path.display());
    if !ctx.confirm.request(ctx.app, summary).await {
        return Err(anyhow!("用户未确认发送文件"));
    }
    let mut scp = tokio::process::Command::new("scp");
    scp.arg("-r")
        .arg(&source_path)
        .arg(format!("{host}:{dest}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(SEND_TO_MACHINE_TIMEOUT, scp.output())
        .await
        .map_err(|_| {
            anyhow!(
                "scp 执行超时(超过 {} 秒)",
                SEND_TO_MACHINE_TIMEOUT.as_secs()
            )
        })?
        .context("scp 启动失败")?;
    if output.status.success() {
        Ok("文件发送完成".to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(anyhow!(
            "scp 失败: exit={:?} {}",
            output.status.code(),
            stderr.trim()
        ))
    }
}

async fn run_command(args: &Value, ctx: &ToolContext<'_>) -> Result<String> {
    let command = required_str(args, "command")?;
    let allowed = enabled_allowed_commands(ctx.skills)?;
    if !is_command_allowed(command, &allowed) {
        let summary = format!("执行命令: {command}");
        if !ctx.confirm.request(ctx.app, summary).await {
            return Err(anyhow!("用户未确认执行命令"));
        }
    }
    run_shell_command_with_timeout(command, RUN_COMMAND_TIMEOUT).await
}

async fn run_shell_command_with_timeout(
    command: &str,
    timeout_duration: Duration,
) -> Result<String> {
    #[cfg(target_os = "windows")]
    let mut child = {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(command);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut child = {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-lc").arg(command);
        c
    };
    child
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(timeout_duration, child.output())
        .await
        .map_err(|_| anyhow!("命令执行超时(超过 {} 秒)", timeout_duration.as_secs()))?
        .context("命令启动失败")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!(
        "exit={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        stdout.trim(),
        stderr.trim()
    );
    if output.status.success() {
        Ok(combined)
    } else {
        Err(anyhow!(combined))
    }
}

async fn delegate_to_agent(args: &Value, ctx: &ToolContext<'_>) -> Result<String> {
    let prompt = required_str(args, "prompt")?;
    if !ctx
        .confirm
        .request(ctx.app, format!("委托 codex agent: {prompt}"))
        .await
    {
        return Err(anyhow!("用户未确认委托 agent"));
    }
    let _ = ctx.app.emit(
        "assistant:state",
        json!({
            "kind": "tool",
            "sessionId": ctx.session_id,
            "name": "delegate_to_agent",
            "content": "正在委托 codex 执行，可能需要几分钟…"
        }),
    );
    let desktop = home_dir()?.join("Desktop");
    let args = vec![
        "exec".to_string(),
        "--skip-git-repo-check".to_string(),
        "-C".to_string(),
        desktop.display().to_string(),
        prompt.to_string(),
    ];
    run_delegate_command("codex", &args, DELEGATE_TO_AGENT_TIMEOUT).await
}

async fn run_delegate_command(
    program: &str,
    args: &[String],
    timeout_duration: Duration,
) -> Result<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(timeout_duration, command.output())
        .await
        .map_err(|_| anyhow!("{program} 执行超时(超过 {} 秒)", timeout_duration.as_secs()))?
        .with_context(|| format!("{program} 启动失败"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        return Err(anyhow!(
            "{program} 执行失败: exit={:?}\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            tail_chars(stdout.trim(), DELEGATE_TO_AGENT_STDOUT_TAIL_CHARS),
            tail_chars(stderr.trim(), DELEGATE_TO_AGENT_STDOUT_TAIL_CHARS)
        ));
    }
    let stdout_tail = tail_chars(stdout.trim(), DELEGATE_TO_AGENT_STDOUT_TAIL_CHARS);
    if stdout_tail.is_empty() {
        Ok(format!("{program} 已完成，但没有 stdout 输出"))
    } else {
        Ok(stdout_tail)
    }
}

fn tail_chars(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars().rev().take(max_chars).collect::<Vec<_>>();
    chars.reverse();
    chars.into_iter().collect()
}

fn memory_tool(args: &Value, ctx: &ToolContext<'_>) -> Result<String> {
    let input: MemoryToolInput = serde_json::from_value(args.clone())?;
    let next = ctx.memory.apply(input)?;
    Ok(next)
}

fn enabled_allowed_commands(skills: &AssistantSkillStore) -> Result<Vec<String>> {
    Ok(skills
        .list_all()?
        .into_iter()
        .filter(|skill| skill.enabled)
        .flat_map(|skill| skill.allowed_commands)
        .collect())
}

fn resolve_safe_home_path(path: &str) -> Result<PathBuf> {
    let home = home_dir()?;
    let raw = expand_home(path, &home);
    let canonical = raw
        .canonicalize()
        .with_context(|| format!("路径不可用: {}", raw.display()))?;
    if !canonical.starts_with(&home) {
        return Err(anyhow!("只允许访问用户家目录内路径"));
    }
    if contains_sensitive_component(&canonical) {
        return Err(anyhow!("拒绝访问敏感路径"));
    }
    Ok(canonical)
}

fn resolve_safe_write_path(path: &str, overwrite: bool) -> Result<PathBuf> {
    let home = home_dir()?;
    resolve_safe_write_path_with_home(path, overwrite, &home)
}

fn resolve_safe_write_path_with_home(path: &str, overwrite: bool, home: &Path) -> Result<PathBuf> {
    let raw = expand_home(path, &home);
    let parent = raw.parent().ok_or_else(|| anyhow!("写入路径缺少父目录"))?;
    let filename = raw
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| anyhow!("写入路径缺少文件名"))?;
    if filename
        .to_string_lossy()
        .contains(std::path::MAIN_SEPARATOR)
    {
        return Err(anyhow!("写入路径无效"));
    }

    let allowed_roots = safe_write_roots(home)?;
    let canonical_parent = parent
        .canonicalize()
        .with_context(|| format!("写入目录不可用: {}", parent.display()))?;
    if !allowed_roots
        .iter()
        .any(|root| canonical_parent.starts_with(root))
    {
        return Err(anyhow!(
            "只允许写入 ~/Desktop、~/Documents/StypeOutput、~/Downloads"
        ));
    }

    let target = canonical_parent.join(filename);
    if target.exists() {
        if !overwrite {
            return Err(anyhow!("文件已存在，请换一个文件名: {}", target.display()));
        }
        let canonical_target = target
            .canonicalize()
            .with_context(|| format!("写入路径不可用: {}", target.display()))?;
        if !allowed_roots
            .iter()
            .any(|root| canonical_target.starts_with(root))
        {
            return Err(anyhow!("拒绝覆盖安全目录外的文件"));
        }
    }
    Ok(target)
}

fn safe_write_roots(home: &Path) -> Result<Vec<PathBuf>> {
    let stype_output = home.join("Documents").join("StypeOutput");
    fs::create_dir_all(&stype_output)
        .with_context(|| format!("创建输出目录失败: {}", stype_output.display()))?;
    [home.join("Desktop"), stype_output, home.join("Downloads")]
        .into_iter()
        .map(|path| {
            path.canonicalize()
                .with_context(|| format!("安全目录不可用: {}", path.display()))
        })
        .collect()
}

fn expand_home(path: &str, home: &Path) -> PathBuf {
    let trimmed = path.trim();
    if trimmed == "~" {
        home.to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(trimmed)
    }
}

fn home_dir() -> Result<PathBuf> {
    let key = if cfg!(target_os = "windows") {
        "USERPROFILE"
    } else {
        "HOME"
    };
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| anyhow!("{key} not set"))
}

fn contains_sensitive_component(path: &Path) -> bool {
    let sensitive = [
        ".ssh",
        ".aws",
        ".config/gcloud",
        ".gnupg",
        ".kube",
        ".docker",
        ".1password",
    ];
    let text = path.to_string_lossy();
    sensitive
        .iter()
        .any(|item| text.contains(&format!("/{item}/")) || text.ends_with(&format!("/{item}")))
        || path.components().any(|component| match component {
            Component::Normal(name) => name.to_string_lossy().starts_with(".ssh"),
            _ => false,
        })
}

fn default_ssh_config_path() -> PathBuf {
    home_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".ssh")
        .join("config")
}

pub fn parse_ssh_config_hosts(path: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut hosts = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if !lower.starts_with("host ") {
            continue;
        }
        for host in line[4..].split_whitespace() {
            if host.contains('*') || host.contains('?') || host == "*" {
                continue;
            }
            hosts.push(host.to_string());
        }
    }
    hosts.sort();
    hosts.dedup();
    hosts
}

pub fn is_command_allowed(command: &str, allowed_commands: &[String]) -> bool {
    let Ok(command_words) = shell_words(command) else {
        return false;
    };
    if command_words.is_empty() || contains_control_operator(&command_words) {
        return false;
    }
    allowed_commands.iter().any(|allowed| {
        let Ok(allowed_words) = shell_words(allowed) else {
            return false;
        };
        !allowed_words.is_empty()
            && command_words.len() >= allowed_words.len()
            && allowed_words
                .iter()
                .zip(command_words.iter())
                .all(|(allowed, actual)| allowed == actual)
    })
}

fn contains_control_operator(words: &[String]) -> bool {
    words.iter().any(|word| {
        matches!(
            word.as_str(),
            ";" | "&&" | "||" | "|" | ">" | ">>" | "<" | "<<" | "&"
        )
    })
}

fn shell_words(command: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut chars = command.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == '\\' && q == '"' {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            ';' | '|' | '&' | '<' | '>' => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                let mut op = ch.to_string();
                if matches!(ch, '|' | '&' | '<' | '>')
                    && chars.peek().is_some_and(|next| *next == ch)
                {
                    op.push(chars.next().expect("peeked"));
                }
                words.push(op);
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            _ => current.push(ch),
        }
    }
    if quote.is_some() {
        return Err(anyhow!("命令引号未闭合"));
    }
    if !current.is_empty() {
        words.push(current);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_home(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "openless-assistant-write-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Desktop")).unwrap();
        fs::create_dir_all(root.join("Documents")).unwrap();
        fs::create_dir_all(root.join("Downloads")).unwrap();
        root
    }

    #[test]
    fn normalize_url_adds_https_when_scheme_missing() {
        // 模型/用户常传裸域名,应自动补 https:// 而非判无效。
        assert_eq!(normalize_url("github.com"), "https://github.com");
        assert_eq!(
            normalize_url("  example.org/path "),
            "https://example.org/path"
        );
        // 已带协议头的保持不变。
        assert_eq!(normalize_url("http://x.com"), "http://x.com");
        assert_eq!(normalize_url("https://y.com"), "https://y.com");
    }

    #[test]
    fn run_command_allowlist_uses_shell_words_and_rejects_operator_bypass() {
        let allowed = vec!["mchat send".to_string(), "mchat unread".to_string()];
        assert!(is_command_allowed(
            "mchat send alice 'hello world'",
            &allowed
        ));
        assert!(is_command_allowed("mchat unread", &allowed));
        assert!(!is_command_allowed(
            "mchat send alice hi; rm -rf /",
            &allowed
        ));
        assert!(!is_command_allowed(
            "mchat send alice hi && rm -rf /",
            &allowed
        ));
        assert!(!is_command_allowed("mchat", &allowed));
    }

    #[test]
    fn write_file_allows_only_safe_output_dirs() {
        let home = write_test_home("allow");

        let target =
            resolve_safe_write_path_with_home("~/Documents/StypeOutput/report.md", false, &home)
                .unwrap();
        fs::write(&target, "ok").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "ok");
        assert!(target.starts_with(
            home.join("Documents")
                .join("StypeOutput")
                .canonicalize()
                .unwrap()
        ));
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn write_file_rejects_parent_escape_from_safe_dir() {
        let home = write_test_home("escape");

        let error = resolve_safe_write_path_with_home("~/Desktop/../outside.md", false, &home)
            .unwrap_err()
            .to_string();

        assert!(
            error.contains("只允许写入"),
            "逃逸路径必须被拦截，实际错误: {error}"
        );
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn write_file_does_not_overwrite_existing_file_by_default() {
        let home = write_test_home("no-overwrite");
        let existing = home.join("Downloads").join("exists.txt");
        fs::write(&existing, "old").unwrap();

        let error = resolve_safe_write_path_with_home("~/Downloads/exists.txt", false, &home)
            .unwrap_err()
            .to_string();

        assert!(error.contains("文件已存在"));
        assert_eq!(fs::read_to_string(existing).unwrap(), "old");
        let _ = fs::remove_dir_all(home);
    }

    #[cfg(unix)]
    #[test]
    fn write_file_rejects_symlink_escape() {
        let home = write_test_home("symlink");
        let outside = std::env::temp_dir().join(format!(
            "openless-assistant-write-outside-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, home.join("Desktop").join("linked")).unwrap();

        let error = resolve_safe_write_path_with_home("~/Desktop/linked/escape.txt", false, &home)
            .unwrap_err()
            .to_string();

        assert!(error.contains("只允许写入"));
        let _ = fs::remove_dir_all(home);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn sogou_html_parser_extracts_real_result_blocks() {
        let html = include_str!("../../testdata/sogou-sample.html");

        let results = parse_sogou_html(html);

        assert_eq!(results.len(), 3);
        assert!(results[0].title.contains("足球赛程"));
        assert!(results[0].title.contains("今日足球比赛"));
        assert!(results[0].snippet.contains("2026年07月06日"));
        assert!(results[0].snippet.contains("哈萨克女超"));
        assert_eq!(
            results[0].url,
            "https://www.sogou.com/link?url=hedJjaC291OwJs2XAgTUOhQkI6o8frtZUnT41FXH_84."
        );
        assert!(results[1].title.contains("今日足球赛事"));
        assert!(results[1].title.contains("哔哩哔哩_bilibili"));
        assert!(results[1].snippet.contains("葡萄牙vs西班牙"));
        assert!(results[1]
            .url
            .starts_with("https://www.sogou.com/link?url="));
        assert!(results[2].title.contains("赛事"));
        assert!(results[2].title.contains("今日足球赛事"));
        assert!(results[2].snippet.contains("今日"));
        assert!(results[2].snippet.contains("共4场"));
        assert!(results[2]
            .url
            .starts_with("http://mp.weixin.qq.com/s?src=3&"));
    }

    #[test]
    fn sogou_html_parser_limits_to_top_five_results() {
        let html = r#"
            <div class="vrwrap"><h3 class="pt-title"><a href="/link?url=1">一</a></h3><p>摘要一</p></div><!-- z -->
            <div class="vrwrap"><h3 class="vr-title"><a href="/link?url=2">二</a></h3><p>摘要二</p></div><!-- z -->
            <div class="vrwrap"><h3 class="vr-title"><a href="/link?url=3">三</a></h3><p>摘要三</p></div><!-- z -->
            <div class="vrwrap"><h3 class="vr-title"><a href="/link?url=4">四</a></h3><p>摘要四</p></div><!-- z -->
            <div class="vrwrap"><h3 class="vr-title"><a href="/link?url=5">五</a></h3><p>摘要五</p></div><!-- z -->
            <div class="vrwrap"><h3 class="vr-title"><a href="/link?url=6">六</a></h3><p>摘要六</p></div><!-- z -->
        "#;

        let results = parse_sogou_html(html);

        assert_eq!(results.len(), 5);
        assert_eq!(results[0].title, "一");
        assert_eq!(results[4].title, "五");
        assert_eq!(results[4].url, "https://www.sogou.com/link?url=5");
    }

    #[test]
    fn truncate_chars_marks_fetch_result_when_limited() {
        let text = truncate_chars("abcdef", 4);
        assert_eq!(text, "abcd\n\n[已截断]");
    }

    #[tokio::test]
    async fn delegate_command_captures_stdout_tail() {
        let (program, args) = delegate_echo_command("delegate-ok");

        let output = run_delegate_command(program, &args, Duration::from_secs(2))
            .await
            .unwrap();

        assert_eq!(output, "delegate-ok");
    }

    #[tokio::test]
    async fn delegate_command_reports_timeout_without_waiting_full_duration() {
        let (program, args) = delegate_sleep_command();

        let error = run_delegate_command(program, &args, Duration::from_millis(20))
            .await
            .unwrap_err()
            .to_string();

        assert!(error.contains("执行超时"));
    }

    #[cfg(not(target_os = "windows"))]
    fn delegate_echo_command(text: &str) -> (&'static str, Vec<String>) {
        (
            "sh",
            vec!["-c".into(), format!("printf %s {}", shell_quote(text))],
        )
    }

    #[cfg(target_os = "windows")]
    fn delegate_echo_command(text: &str) -> (&'static str, Vec<String>) {
        ("cmd", vec!["/C".into(), format!("echo|set /p={text}")])
    }

    #[cfg(not(target_os = "windows"))]
    fn delegate_sleep_command() -> (&'static str, Vec<String>) {
        ("sh", vec!["-c".into(), "sleep 1".into()])
    }

    #[cfg(target_os = "windows")]
    fn delegate_sleep_command() -> (&'static str, Vec<String>) {
        ("cmd", vec!["/C".into(), "ping -n 2 127.0.0.1 >NUL".into()])
    }

    #[cfg(not(target_os = "windows"))]
    fn shell_quote(text: &str) -> String {
        format!("'{}'", text.replace('\'', "'\\''"))
    }

    #[test]
    fn ssh_config_host_parser_ignores_wildcards_and_comments() {
        let path = std::env::temp_dir().join(format!(
            "openless-assistant-ssh-config-{}",
            std::process::id()
        ));
        fs::write(
            &path,
            r#"
# Host ignored
Host my-vps sopc.club
  HostName example.com
Host *
  ServerAliveInterval 60
Host test-*
"#,
        )
        .unwrap();
        assert_eq!(
            parse_ssh_config_hosts(&path),
            vec!["my-vps".to_string(), "sopc.club".to_string()]
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn public_fetch_url_validator_blocks_loopback_private_and_metadata_hosts() {
        for blocked in [
            "http://localhost:8080/secret",
            "http://127.0.0.1:1420/",
            "http://169.254.169.254/latest/meta-data/",
            "https://192.168.1.10/admin",
            "https://10.0.0.5/internal",
            "https://[::1]:3000/",
            "https://nas.local/api",
        ] {
            let parsed = url::Url::parse(blocked).unwrap();
            assert!(
                validate_public_fetch_url(&parsed).is_err(),
                "expected {blocked} to be rejected"
            );
        }

        let allowed = url::Url::parse("https://stype.sopc.club/docs/index.html").unwrap();
        assert!(validate_public_fetch_url(&allowed).is_ok());
    }

    #[test]
    fn readable_web_content_strips_scripts_styles_and_preserves_paragraphs() {
        let html = r#"
            <html>
              <head>
                <style>body { color: red; }</style>
                <script type="text/javascript">window.secret = "leak";</script>
              </head>
              <body>
                <h1>Stype &amp; 语音输入</h1>
                <p>第一段正文 <b>加粗</b> 内容。</p>
                <p>第二段正文。</p>
              </body>
            </html>
        "#;
        let extracted = extract_readable_web_content(Some("text/html; charset=utf-8"), html);
        assert!(!extracted.contains("window.secret"));
        assert!(!extracted.contains("color: red"));
        assert!(extracted.contains("Stype & 语音输入"));
        assert!(extracted.contains("第一段正文 加粗 内容。"));
        assert!(extracted.contains("第二段正文。"));
    }

    #[tokio::test]
    async fn shell_command_with_timeout_aborts_hanging_subprocess() {
        #[cfg(target_os = "windows")]
        let cmd = "ping -n 3 127.0.0.1 >NUL";
        #[cfg(not(target_os = "windows"))]
        let cmd = "sleep 2";

        let err = run_shell_command_with_timeout(cmd, Duration::from_millis(30))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("命令执行超时"));
    }
}
