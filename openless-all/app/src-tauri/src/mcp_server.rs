//! Built-in Stype 2.0 Developer Voice MCP Server (`openless --mcp-server`).
//!
//! Exposes a zero-daemon, newline-delimited JSON-RPC 2.0 MCP server over `stdin`/`stdout`
//! so Claude Code, Cursor, Codex, and Antigravity can query recent voice dictations,
//! search FTS5 voice history, inspect Stype status, and speak concise voice prompts
//! without conflicting with the running menu-bar `Stype.app` single-instance lock.

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::types::{DictationSession, UserPreferences};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

/// Runs the blocking MCP JSON-RPC loop over standard input/output.
pub fn run_stdio_server(data_dir: &Path) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line_result in stdin.lock().lines() {
        let line = line_result?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp_json) = handle_jsonrpc_line(trimmed, data_dir) {
            writeln!(out, "{resp_json}")?;
            out.flush()?;
        }
    }
    Ok(())
}

pub fn handle_jsonrpc_line(line: &str, data_dir: &Path) -> Option<String> {
    let parsed: Result<JsonRpcRequest, _> = serde_json::from_str(line);
    let req = match parsed {
        Ok(req) => req,
        Err(err) => {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(JsonRpcError {
                    code: -32700,
                    message: format!("Parse error: {err}"),
                }),
            };
            return serde_json::to_string(&resp).ok();
        }
    };

    // Per JSON-RPC 2.0, notifications (requests without `id`) never emit a response.
    let _ = req.jsonrpc.as_deref();
    let id = req.id?;

    let response = match dispatch_method(&req.method, &req.params, data_dir) {
        Ok(result) => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        },
        Err((code, message)) => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError { code, message }),
        },
    };

    serde_json::to_string(&response).ok()
}

fn dispatch_method(
    method: &str,
    params: &Value,
    data_dir: &Path,
) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "stype-voice",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": [
                {
                    "name": "stype_status",
                    "description": "Inspect Stype 2.0 voice engine configuration, Privacy Air-Gap state, and SQLite WAL storage stats.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {}
                    }
                },
                {
                    "name": "stype_get_recent_dictations",
                    "description": "Read the developer's most recent voice dictations (sanitized) for coding context.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "limit": {
                                "type": "integer",
                                "description": "Number of recent dictations to return (1..30, default 5)."
                            },
                            "appFilter": {
                                "type": "string",
                                "description": "Optional target app name substring filter (e.g. 'Cursor', 'Terminal')."
                            }
                        }
                    }
                },
                {
                    "name": "stype_search_dictations",
                    "description": "Search the developer's local voice dictation history using SQLite FTS5.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": {
                                "type": "string",
                                "description": "Search query keywords."
                            },
                            "limit": {
                                "type": "integer",
                                "description": "Maximum matches to return (1..30, default 10)."
                            }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "stype_speak_prompt",
                    "description": "Speak a short status update or question aloud to the developer via local OS TTS.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "text": {
                                "type": "string",
                                "description": "Concise text to speak aloud (max 240 chars)."
                            }
                        },
                        "required": ["text"]
                    }
                }
            ]
        })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "Missing tool name".to_string()))?;
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let payload = call_tool(name, &args, data_dir)?;
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": text
                    }
                ],
                "isError": false
            }))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    }
}

fn call_tool(name: &str, args: &Value, data_dir: &Path) -> Result<Value, (i64, String)> {
    match name {
        "stype_status" => {
            let prefs = read_prefs(data_dir);
            let db_path = data_dir.join("stype_v2.db");
            let health = if db_path.exists() {
                stype_storage::StypeDatabase::open_at(&db_path)
                    .ok()
                    .and_then(|db| db.health_stats().ok())
            } else {
                None
            };
            Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "activeAsrProvider": prefs.active_asr_provider,
                "activeLlmProvider": prefs.active_llm_provider,
                "activeStylePackId": prefs.active_style_pack_id,
                "inlineMetaCommandsEnabled": prefs.inline_meta_commands_enabled,
                "semanticTruthLockEnabled": prefs.semantic_truth_lock_enabled,
                "audioVaultEnabled": prefs.audio_vault_enabled,
                "warmStreamHoldSecs": prefs.warm_stream_hold_secs,
                "privacyAirGap": {
                    "enabled": prefs.privacy_air_gap.enabled,
                    "protectedAppCount": prefs.privacy_air_gap.protected_app_patterns.len(),
                },
                "sqliteHealth": health,
            }))
        }
        "stype_get_recent_dictations" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 30) as usize;
            let app_filter = args
                .get("appFilter")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());

            let sessions = read_recent_sessions(data_dir);
            let items: Vec<Value> = sessions
                .into_iter()
                .filter(|s| {
                    if let Some(ref f) = app_filter {
                        let name = s.app_name.as_deref().unwrap_or_default().to_ascii_lowercase();
                        let bundle = s
                            .app_bundle_id
                            .as_deref()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        name.contains(f) || bundle.contains(f)
                    } else {
                        true
                    }
                })
                .take(limit)
                .map(redact_session_summary)
                .collect();
            Ok(json!({
                "count": items.len(),
                "items": items,
            }))
        }
        "stype_search_dictations" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if query.is_empty() {
                return Err((-32602, "query must not be empty".into()));
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 30) as usize;
            let db_path = data_dir.join("stype_v2.db");
            let sessions: Vec<DictationSession> = if db_path.exists() {
                stype_storage::StypeDatabase::open_at(&db_path)
                    .and_then(|db| db.search_history_payloads(query, limit))
                    .ok()
                    .map(|blobs| {
                        blobs
                            .into_iter()
                            .filter_map(|raw| serde_json::from_str::<DictationSession>(&raw).ok())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                let needle = query.to_lowercase();
                read_recent_sessions(data_dir)
                    .into_iter()
                    .filter(|s| {
                        s.final_text.to_lowercase().contains(&needle)
                            || s.raw_transcript.to_lowercase().contains(&needle)
                    })
                    .take(limit)
                    .collect()
            };
            let items: Vec<Value> = sessions.into_iter().map(redact_session_summary).collect();
            Ok(json!({
                "query": query,
                "count": items.len(),
                "items": items,
            }))
        }
        "stype_speak_prompt" => {
            let raw_text = args
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if raw_text.is_empty() {
                return Err((-32602, "text must not be empty".into()));
            }
            let safe_text: String = raw_text.chars().take(240).collect();
            let spoken = speak_via_os_tts(&safe_text);
            Ok(json!({
                "spoken": spoken,
                "chars": safe_text.chars().count(),
            }))
        }
        _ => Err((-32602, format!("Unknown tool: {name}"))),
    }
}

fn read_prefs(data_dir: &Path) -> UserPreferences {
    let path = data_dir.join("preferences.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<UserPreferences>(&raw).ok())
        .unwrap_or_default()
}

fn read_recent_sessions(data_dir: &Path) -> Vec<DictationSession> {
    let db_path = data_dir.join("stype_v2.db");
    if db_path.exists() {
        if let Ok(db) = stype_storage::StypeDatabase::open_at(&db_path) {
            if let Ok(blobs) = db.search_history_payloads("", 50) {
                let parsed: Vec<DictationSession> = blobs
                    .into_iter()
                    .filter_map(|raw| serde_json::from_str::<DictationSession>(&raw).ok())
                    .collect();
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
    }
    let json_path = data_dir.join("history.json");
    fs::read_to_string(json_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<DictationSession>>(&raw).ok())
        .unwrap_or_default()
}

fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for token in input.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        let lower = token.to_ascii_lowercase();
        if (lower.starts_with("sk-")
            || lower.starts_with("ghp_")
            || lower.starts_with("github_pat_")
            || lower.starts_with("ak-")
            || lower.starts_with("xoxb-"))
            && token.len() >= 16
        {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(token);
        }
    }
    if input.contains(' ') {
        out
    } else if out.is_empty() {
        input.to_string()
    } else {
        out
    }
}

fn redact_session_summary(session: DictationSession) -> Value {
    json!({
        "id": session.id,
        "createdAt": session.created_at,
        "appName": session.app_name,
        "mode": session.mode,
        "finalText": redact_secrets(&session.final_text),
        "rawTranscript": redact_secrets(&session.raw_transcript),
    })
}

fn speak_via_os_tts(text: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/say")
            .arg(text)
            .spawn()
            .is_ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_data_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "stype_mcp_test_{}_{}",
            name,
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn initialize_and_notifications_follow_mcp_jsonrpc_spec() {
        let dir = make_temp_data_dir("init");
        let init_resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            &dir,
        )
        .expect("initialize returns response");
        let val: Value = serde_json::from_str(&init_resp).unwrap();
        assert_eq!(val["result"]["serverInfo"]["name"], "stype-voice");
        assert_eq!(val["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let notif_resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &dir,
        );
        assert!(notif_resp.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_list_and_recent_dictations_redact_tokens() {
        let dir = make_temp_data_dir("tools");
        let sample_history = json!([
            {
                "id": "11111111-1111-1111-1111-111111111111",
                "createdAt": "2026-12-01T10:00:00Z",
                "rawTranscript": "我的 key 是 sk-1234567890abcdefghijklmnop",
                "finalText": "请检查 key sk-1234567890abcdefghijklmnop 的权限",
                "mode": "structured",
                "appBundleId": "com.todesktop.230313mzl4w4u92",
                "appName": "Cursor",
                "insertStatus": "inserted",
                "errorCode": null,
                "durationMs": 1200,
                "dictionaryEntryCount": 0
            }
        ]);
        fs::write(dir.join("history.json"), sample_history.to_string()).unwrap();

        let list_resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            &dir,
        )
        .unwrap();
        let list_val: Value = serde_json::from_str(&list_resp).unwrap();
        assert_eq!(list_val["result"]["tools"].as_array().unwrap().len(), 4);

        let call_resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"stype_get_recent_dictations","arguments":{"limit":3,"appFilter":"cursor"}}}"#,
            &dir,
        )
        .unwrap();
        let call_val: Value = serde_json::from_str(&call_resp).unwrap();
        let content_text = call_val["result"]["content"][0]["text"].as_str().unwrap();
        assert!(content_text.contains("[REDACTED]"));
        assert!(!content_text.contains("sk-1234567890abcdefghijklmnop"));

        let _ = fs::remove_dir_all(&dir);
    }
}
