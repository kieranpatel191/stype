//! Local persistence: history JSON, user preferences JSON, vocab JSON, and
//! platform-backed credentials vault.
//!
//! Storage roots:
//! - macOS:   `~/Library/Application Support/OpenLess`
//! - Windows: `%APPDATA%\OpenLess`
//! - Linux:   `$XDG_DATA_HOME/OpenLess` or `~/.local/share/OpenLess`
//!
//! Credential storage policy: provider credentials are stored in the OS
//! credential vault (macOS Keychain, Windows Credential Manager, Linux keyring).
//! A legacy plaintext JSON file is read once as a migration source and removed
//! after a successful vault write; new writes never persist plaintext secrets.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::types::{
    builtin_style_pack_id, builtin_style_packs, default_active_style_pack_id,
    default_scene_recognition_rules, normalize_expert_output_length_level, CorrectionRule,
    CustomStylePrompts, DictationSession, DictionaryEntry, ExpertProfile, ExpertProfileKind,
    PolishMode, SceneRecognitionRule, SceneRecognitionRuleMode, Snippet, SnippetMatch,
    StyleMemoryProfile, StyleMemoryScopedSummary, StylePack, StylePackExample, StylePackKind,
    TermPriority, UserPreferences, VocabPresetStore, BUILTIN_STYLE_PACK_EXPERT_BRAND_OPS_ID,
    BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID, BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID,
    BUILTIN_STYLE_PACK_EXPERT_PRODUCT_PRD_ID, BUILTIN_STYLE_PACK_EXPERT_PROJECT_PRODUCER_ID,
    BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID, BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID,
    BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID, BUILTIN_STYLE_PACK_FORMAL_ID,
    BUILTIN_STYLE_PACK_LIGHT_ID, BUILTIN_STYLE_PACK_RAW_ID, BUILTIN_STYLE_PACK_STRUCTURED_ID,
    DEFAULT_EXPERT_OUTPUT_LENGTH_LEVEL,
};

const HISTORY_CAP: usize = 200;
const HISTORY_FILE: &str = "history.json";
const PREFERENCES_FILE: &str = "preferences.json";
const STYLE_PACKS_FILE: &str = "style-packs.json";
const STYLE_PACK_ASSETS_DIR: &str = "style-pack-assets";
/// 与 Swift `Sources/OpenLessPersistence/DictionaryStore.swift` 同名，
/// 让旧版词汇表在升级后无缝继承。**不要**改成 `vocab.json`，会丢用户数据。
const VOCAB_FILE: &str = "dictionary.json";
const CORRECTION_RULES_FILE: &str = "correction-rules.json";
const SNIPPETS_FILE: &str = "snippets.json";
const STYLE_MEMORY_FILE: &str = "style-memory.json";
const USAGE_FILE: &str = "usage.json";
const CORRECTION_NUM_TOKEN: &str = "{num}";
const VOCAB_PRESETS_FILE: &str = "vocab-presets.json";
const STYPE_V2_DB_FILE: &str = "stype_v2.db";
const DEFAULT_TRACE_KEEP_CAP: usize = 300;
const DEFAULT_AUDIO_VAULT_MAX_HOURS: u64 = 24;
const DEFAULT_AUDIO_VAULT_MAX_KEEP: usize = 50;

/// 旧版 plaintext JSON 凭据路径。仅作为迁移来源；成功写入系统凭据库后会删除。
const LEGACY_CREDS_DIR: &str = ".openless";
const LEGACY_CREDS_FILE: &str = "credentials.json";

const KEYRING_CREDENTIALS_ACCOUNT: &str = "credentials.v1";
const KEYRING_CREDENTIALS_CHUNK_PREFIX: &str = "credentials.v1.chunk.";
pub const ARK_DEFAULT_LLM_MODEL: &str = "doubao-1-5-lite-32k-250115";
// Windows Credential Manager caps one credential blob at 2560 bytes. keyring stores
// passwords as UTF-16 on Windows, so keep each JSON chunk comfortably below that.
const KEYRING_CHUNK_MAX_UTF16_UNITS: usize = 1000;

static CREDENTIALS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static USAGE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn credentials_lock() -> &'static Mutex<()> {
    CREDENTIALS_LOCK.get_or_init(|| Mutex::new(()))
}

fn usage_lock() -> &'static Mutex<()> {
    USAGE_LOCK.get_or_init(|| Mutex::new(()))
}

/// Process-wide credentials cache.
///
/// Without this cache every `CredentialsVault::get_*` / `snapshot` call hits
/// `load_credentials()` → `load_keyring_credentials()` which reads the
/// manifest entry plus every chunk entry from the OS keyring. On macOS each
/// distinct keychain entry has its own ACL — so an ad-hoc-signed binary (or
/// any binary whose ACL grants haven't been set up yet) prompts on every read
/// of every entry. A single dictation cycle reads credentials 5–10 times,
/// times (1 manifest + N chunks) entries → tens of "OpenLess wants to use
/// the keychain" prompts per recording.
///
/// With this cache the first read populates `Some(CredsRoot)` and every
/// subsequent read in the same process is silent. `save_credentials` keeps
/// the cache in sync after writes so Settings → Recording credential edits
/// take effect immediately.
///
/// Cross-process changes (e.g. user edits via `security` CLI, or another
/// instance of the app — single-instance is enforced but defense in depth)
/// will be invisible until the next process launch. Acceptable trade-off
/// per the credential vault contract: the keyring is owned by this app.
static CREDENTIALS_CACHE: OnceLock<Mutex<Option<CredsRoot>>> = OnceLock::new();

fn credentials_cache() -> &'static Mutex<Option<CredsRoot>> {
    CREDENTIALS_CACHE.get_or_init(|| Mutex::new(None))
}

fn store_credentials_cache(root: &CredsRoot) {
    *credentials_cache().lock() = Some(root.clone());
}

// ───────────────────────── path helpers ─────────────────────────

pub(crate) fn data_dir() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("OpenLess"))
    }

    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA").context("APPDATA not set")?;
        Ok(PathBuf::from(appdata).join("OpenLess"))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return Ok(PathBuf::from(xdg).join("OpenLess"));
            }
        }
        let home = std::env::var("HOME").context("HOME not set")?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("OpenLess"))
    }
}

fn ensure_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("create dir failed: {}", dir.display()))?;
    Ok(())
}

/// 本地 ASR 模型根目录：`<data_dir>/models/qwen3-asr/`。
/// 子目录 = 模型 id（如 `qwen3-asr-0.6b`），存 antirez `download_model.sh`
/// 列出的 5–7 个文件。
pub fn local_models_root() -> Result<PathBuf> {
    let dir = data_dir()?.join("models").join("qwen3-asr");
    ensure_dir(&dir)?;
    Ok(dir)
}

/// 录音归档目录：`<data_dir>/recordings/`。
/// v0.2 先只稳定读取边界；真正写入开关后续再接到 recorder。
pub fn recordings_root() -> Result<PathBuf> {
    let dir = data_dir()?.join("recordings");
    ensure_dir(&dir)?;
    Ok(dir)
}

/// 单个 session 的录音文件路径。不保证文件已存在。
pub fn recording_path_for_session(session_id: &str) -> Result<PathBuf> {
    Ok(recordings_root()?.join(format!("{session_id}.wav")))
}

/// Foundry Local 下载与缓存根目录。DLL 和模型都不打进安装包，和 Qwen3-ASR
/// 一样放在 OpenLess 的 models 目录下，卸载清理用户数据时可以一起删除。
#[cfg(target_os = "windows")]
pub fn foundry_local_root() -> Result<PathBuf> {
    let dir = data_dir()?.join("models").join("foundry-local");
    ensure_dir(&dir)?;
    Ok(dir)
}

#[cfg(target_os = "windows")]
pub fn foundry_native_runtime_root() -> Result<PathBuf> {
    let dir = foundry_local_root()?.join("runtime");
    ensure_dir(&dir)?;
    Ok(dir)
}

#[cfg(target_os = "windows")]
pub fn foundry_model_cache_root() -> Result<PathBuf> {
    let dir = foundry_local_root()?;
    ensure_dir(&dir)?;
    Ok(dir)
}

#[cfg(target_os = "windows")]
pub fn foundry_app_data_root() -> Result<PathBuf> {
    let dir = foundry_local_root()?.join("app-data");
    ensure_dir(&dir)?;
    Ok(dir)
}

#[cfg(target_os = "windows")]
pub fn foundry_logs_root() -> Result<PathBuf> {
    let dir = foundry_local_root()?.join("logs");
    ensure_dir(&dir)?;
    Ok(dir)
}

/// Atomic write: write to a unique sibling temp file first, then rename onto the target path.
pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("openless-data");
    let tmp_path = path.with_file_name(format!("{file_name}.{}.tmp", Uuid::new_v4().simple()));
    fs::write(&tmp_path, contents)
        .with_context(|| format!("write tmp failed: {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path).with_context(|| format!("rename failed: {}", path.display()))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UsageTotals {
    pub llm_prompt_tokens: u64,
    pub llm_cached_prompt_tokens: u64,
    pub llm_completion_tokens: u64,
    pub asr_seconds: f64,
    pub updated_at: String,
}

impl Default for UsageTotals {
    fn default() -> Self {
        Self {
            llm_prompt_tokens: 0,
            llm_cached_prompt_tokens: 0,
            llm_completion_tokens: 0,
            asr_seconds: 0.0,
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub llm_prompt_tokens: u64,
    pub llm_cached_prompt_tokens: u64,
    pub llm_cache_hit_ratio: f64,
    pub llm_completion_tokens: u64,
    pub llm_total_tokens: u64,
    pub asr_seconds: f64,
    pub llm_cost_cny: f64,
    pub asr_cost_cny: f64,
    pub tts_cost_cny: f64,
    pub total_cost_cny: f64,
    pub updated_at: String,
}

/// 豆包文本/视觉 token 估算价，按本需求给定的火山方舟价格口径：
/// 输入 0.8 元/百万 token，输出统一按 8 元/百万 token 保守估算。
/// 豆包在“输入≤32K 且输出≤200 token”场景有输出 2 元/百万 token 的优惠，
/// 这里不做特惠判断：历史累计缺少每轮上下文窗口和输出长度档位，统一高估更透明。
/// 图片已由 Ark 计入 prompt_tokens，不单列图片费用，避免重复计费。
const LLM_PROMPT_CNY_PER_MILLION_TOKENS: f64 = 0.8;
const LLM_CACHED_PROMPT_CNY_PER_MILLION_TOKENS: f64 = 0.2;
const LLM_COMPLETION_CNY_PER_MILLION_TOKENS: f64 = 8.0;
/// 火山 ASR 估算价按本需求给定的 1 元/小时；TTS 当前本地播放，费用为 0。
const ASR_CNY_PER_HOUR: f64 = 1.0;
const TTS_LOCAL_CNY: f64 = 0.0;

pub fn get_usage_summary() -> Result<UsageSummary> {
    let _guard = usage_lock().lock();
    usage_summary_from_totals(&read_usage_totals_locked()?)
}

pub fn reset_usage() -> Result<UsageSummary> {
    let _guard = usage_lock().lock();
    let totals = UsageTotals {
        updated_at: Utc::now().to_rfc3339(),
        ..UsageTotals::default()
    };
    write_usage_totals_locked(&totals)?;
    usage_summary_from_totals(&totals)
}

pub fn record_llm_usage(prompt_tokens: u64, completion_tokens: u64) -> Result<UsageSummary> {
    record_llm_usage_with_cache(prompt_tokens, completion_tokens, 0)
}

pub fn record_llm_usage_with_cache(
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_prompt_tokens: u64,
) -> Result<UsageSummary> {
    let _guard = usage_lock().lock();
    let mut totals = read_usage_totals_locked()?;
    add_llm_usage_with_cache(
        &mut totals,
        prompt_tokens,
        completion_tokens,
        cached_prompt_tokens,
    );
    write_usage_totals_locked(&totals)?;
    usage_summary_from_totals(&totals)
}

pub fn record_asr_duration_ms(duration_ms: u64) -> Result<UsageSummary> {
    let _guard = usage_lock().lock();
    let mut totals = read_usage_totals_locked()?;
    add_asr_duration_ms(&mut totals, duration_ms);
    write_usage_totals_locked(&totals)?;
    usage_summary_from_totals(&totals)
}

#[cfg(test)]
fn add_llm_usage(totals: &mut UsageTotals, prompt_tokens: u64, completion_tokens: u64) {
    add_llm_usage_with_cache(totals, prompt_tokens, completion_tokens, 0);
}

fn add_llm_usage_with_cache(
    totals: &mut UsageTotals,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_prompt_tokens: u64,
) {
    let clamped_cached = cached_prompt_tokens.min(prompt_tokens);
    totals.llm_prompt_tokens = totals.llm_prompt_tokens.saturating_add(prompt_tokens);
    totals.llm_cached_prompt_tokens = totals
        .llm_cached_prompt_tokens
        .saturating_add(clamped_cached);
    totals.llm_completion_tokens = totals
        .llm_completion_tokens
        .saturating_add(completion_tokens);
    totals.updated_at = Utc::now().to_rfc3339();
}

fn add_asr_duration_ms(totals: &mut UsageTotals, duration_ms: u64) {
    totals.asr_seconds += duration_ms_to_seconds(duration_ms);
    totals.updated_at = Utc::now().to_rfc3339();
}

fn read_usage_totals_locked() -> Result<UsageTotals> {
    read_usage_totals_from_path(&usage_path()?)
}

fn write_usage_totals_locked(totals: &UsageTotals) -> Result<()> {
    let json = serde_json::to_vec_pretty(totals).context("encode usage totals failed")?;
    atomic_write(&usage_path()?, &json)
}

fn usage_path() -> Result<PathBuf> {
    Ok(data_dir()?.join(USAGE_FILE))
}

fn read_usage_totals_from_path(path: &Path) -> Result<UsageTotals> {
    read_or_default(path)
}

fn usage_summary_from_totals(totals: &UsageTotals) -> Result<UsageSummary> {
    let llm_total_tokens = totals
        .llm_prompt_tokens
        .saturating_add(totals.llm_completion_tokens);
    let clamped_cached = totals.llm_cached_prompt_tokens.min(totals.llm_prompt_tokens);
    let llm_cache_hit_ratio = if totals.llm_prompt_tokens == 0 {
        0.0
    } else {
        ((clamped_cached as f64 / totals.llm_prompt_tokens as f64) * 1000.0).round() / 1000.0
    };
    let llm_cost_cny = llm_cost_cny(
        totals.llm_prompt_tokens,
        clamped_cached,
        totals.llm_completion_tokens,
    );
    let asr_cost_cny = asr_cost_cny(totals.asr_seconds);
    Ok(UsageSummary {
        llm_prompt_tokens: totals.llm_prompt_tokens,
        llm_cached_prompt_tokens: clamped_cached,
        llm_cache_hit_ratio,
        llm_completion_tokens: totals.llm_completion_tokens,
        llm_total_tokens,
        asr_seconds: totals.asr_seconds,
        llm_cost_cny,
        asr_cost_cny,
        tts_cost_cny: TTS_LOCAL_CNY,
        total_cost_cny: llm_cost_cny + asr_cost_cny + TTS_LOCAL_CNY,
        updated_at: totals.updated_at.clone(),
    })
}

fn llm_cost_cny(prompt_tokens: u64, cached_prompt_tokens: u64, completion_tokens: u64) -> f64 {
    let uncached = prompt_tokens.saturating_sub(cached_prompt_tokens);
    (uncached as f64 / 1_000_000.0) * LLM_PROMPT_CNY_PER_MILLION_TOKENS
        + (cached_prompt_tokens as f64 / 1_000_000.0) * LLM_CACHED_PROMPT_CNY_PER_MILLION_TOKENS
        + (completion_tokens as f64 / 1_000_000.0) * LLM_COMPLETION_CNY_PER_MILLION_TOKENS
}

fn asr_cost_cny(asr_seconds: f64) -> f64 {
    asr_seconds / 3600.0 * ASR_CNY_PER_HOUR
}

fn duration_ms_to_seconds(duration_ms: u64) -> f64 {
    duration_ms as f64 / 1000.0
}

fn read_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T> {
    if !path.exists() {
        return Ok(T::default());
    }
    let bytes = fs::read(path).with_context(|| format!("read failed: {}", path.display()))?;
    if bytes.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_slice::<T>(&bytes)
        .with_context(|| format!("decode failed: {}", path.display()))
}

// ───────────────────────── credentials vault ─────────────────────────
//
// 正常读写走系统凭据库；旧 plaintext JSON 只作为迁移来源。为保持多 provider
// schema 与 active provider 状态，凭据库里保存一个 v1 JSON payload；payload 会按平台
// 凭据库限制拆成多个条目，避免 Windows 单条凭据 2560 bytes 限制。
//
// v1 schema：
//   {
//     "version": 1,
//     "active": { "asr": "<id>", "llm": "<id>" },
//     "providers": {
//       "asr": { "<id>": { "appKey", "accessKey", "resourceId", "apiKey", "baseURL", "model", "vocabularyId" } },
//       "llm": { "<id>": { "displayName", "apiKey", "baseURL", "model", "temperature", "extraHeaders" } }
//     }
//   }
//
// "ark.api_key"/"volcengine.app_key" 等账户名按 Swift 语义路由到 active provider。

use std::collections::HashMap;

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
#[allow(non_snake_case)]
struct CredsRoot {
    #[serde(default = "credsroot_default_version")]
    version: u32,
    #[serde(default)]
    active: CredsActive,
    #[serde(default)]
    providers: CredsProviders,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assistantApiKey: Option<String>,
}

fn credsroot_default_version() -> u32 {
    1
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct CredsActive {
    #[serde(default = "creds_default_asr")]
    asr: String,
    #[serde(default = "creds_default_llm")]
    llm: String,
}

impl Default for CredsActive {
    fn default() -> Self {
        Self {
            asr: creds_default_asr(),
            llm: creds_default_llm(),
        }
    }
}

fn creds_default_asr() -> String {
    #[cfg(target_os = "windows")]
    {
        return crate::asr::local::foundry::PROVIDER_ID.into();
    }
    #[cfg(not(target_os = "windows"))]
    {
        "volcengine".into()
    }
}
fn creds_default_llm() -> String {
    "ark".into()
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
struct CredsProviders {
    #[serde(default)]
    asr: HashMap<String, CredsAsrEntry>,
    #[serde(default)]
    llm: HashMap<String, CredsLlmEntry>,
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
#[allow(non_snake_case)]
struct CredsAsrEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    apiKey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseURL: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appKey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    accessKey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resourceId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vocabularyId: Option<String>,
}

impl CredsAsrEntry {
    fn is_empty(&self) -> bool {
        self.apiKey.as_deref().unwrap_or("").is_empty()
            && self.baseURL.as_deref().unwrap_or("").is_empty()
            && self.model.as_deref().unwrap_or("").is_empty()
            && self.appKey.as_deref().unwrap_or("").is_empty()
            && self.accessKey.as_deref().unwrap_or("").is_empty()
            && self.resourceId.as_deref().unwrap_or("").is_empty()
            && self.vocabularyId.as_deref().unwrap_or("").is_empty()
    }
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
#[allow(non_snake_case)]
struct CredsLlmEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    displayName: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    apiKey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseURL: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extraHeaders: Option<HashMap<String, String>>,
}

impl CredsLlmEntry {
    fn is_empty(&self) -> bool {
        self.displayName.as_deref().unwrap_or("").is_empty()
            && self.apiKey.as_deref().unwrap_or("").is_empty()
            && self.baseURL.as_deref().unwrap_or("").is_empty()
            && self.model.as_deref().unwrap_or("").is_empty()
            && self.temperature.is_none()
            && self
                .extraHeaders
                .as_ref()
                .map(|h| h.is_empty())
                .unwrap_or(true)
    }
}

fn credentials_path() -> Result<PathBuf> {
    // macOS / Linux: ~/.openless/credentials.json (与 Swift 同源)
    // Windows: %APPDATA%\OpenLess\credentials.json (Windows 没有标准 HOME 环境变量)
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA").context("APPDATA not set")?;
        return Ok(PathBuf::from(appdata)
            .join("OpenLess")
            .join(LEGACY_CREDS_FILE));
    }
    #[cfg(not(target_os = "windows"))]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        Ok(PathBuf::from(home)
            .join(LEGACY_CREDS_DIR)
            .join(LEGACY_CREDS_FILE))
    }
}

fn keyring_entry() -> Result<keyring::Entry> {
    keyring_entry_for(KEYRING_CREDENTIALS_ACCOUNT)
}

fn keyring_entry_for(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(CredentialsVault::SERVICE_NAME, account)
        .context("open system credential vault")
}

fn clean_credentials(root: &CredsRoot) -> CredsRoot {
    let mut cleaned = root.clone();
    if cleaned
        .assistantApiKey
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
    {
        cleaned.assistantApiKey = None;
    }
    cleaned.providers.asr.retain(|_, v| !v.is_empty());
    cleaned.providers.llm.retain(|_, v| !v.is_empty());
    cleaned
}

fn read_legacy_credentials_file(path: &Path) -> Option<CredsRoot> {
    if !path.exists() {
        return None;
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            log::warn!("[vault] read legacy {} failed: {}", path.display(), e);
            return None;
        }
    };
    match serde_json::from_slice::<CredsRoot>(&bytes) {
        Ok(root) => Some(root),
        Err(e) => {
            log::warn!("[vault] parse legacy {} failed: {}", path.display(), e);
            None
        }
    }
}

fn remove_legacy_credentials_file() -> Result<()> {
    let Ok(path) = credentials_path() else {
        return Ok(());
    };
    if path.exists() {
        fs::remove_file(&path)
            .with_context(|| format!("remove legacy credentials file {}", path.display()))?;
    }
    Ok(())
}

fn remove_legacy_credentials_file_best_effort() {
    if let Err(e) = remove_legacy_credentials_file() {
        log::warn!("[vault] remove legacy credentials file failed: {e}");
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CredsChunkManifest {
    openless_credentials_storage: String,
    version: u32,
    /// 旧版本（v1 早期）每次 save 都生成新 UUID 作为 chunk account 命名前缀，
    /// 这让 macOS Keychain 的「始终允许」每次保存后失效 → 反复弹 ACL 弹窗。
    /// 现在 save 总用稳定 chunk.{index} 名，此字段仅向后兼容旧 manifest 读取。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation: Option<String>,
    chunks: usize,
}

/// 旧版（generation=Some）：`credentials.v1.chunk.<UUID>.{index}`
/// 新版（generation=None）：`credentials.v1.chunk.{index}` —— 稳定名，ACL 长期有效
fn chunk_account(generation: Option<&str>, index: usize) -> String {
    match generation {
        Some(gen) => format!("{KEYRING_CREDENTIALS_CHUNK_PREFIX}{gen}.{index}"),
        None => format!("{KEYRING_CREDENTIALS_CHUNK_PREFIX}{index}"),
    }
}

fn chunk_json_payload(json: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_units = 0usize;
    for ch in json.chars() {
        let units = ch.len_utf16();
        if !current.is_empty() && current_units + units > KEYRING_CHUNK_MAX_UTF16_UNITS {
            chunks.push(std::mem::take(&mut current));
            current_units = 0;
        }
        current.push(ch);
        current_units += units;
    }
    if !current.is_empty() || json.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn read_chunk_manifest(json: &str) -> Option<CredsChunkManifest> {
    let manifest = serde_json::from_str::<CredsChunkManifest>(json).ok()?;
    if manifest.openless_credentials_storage == "chunked" && manifest.version == 1 {
        Some(manifest)
    } else {
        None
    }
}

fn get_keyring_password(account: &str) -> Result<Option<String>> {
    match keyring_entry_for(account)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => {
            Err(anyhow!(e)).with_context(|| format!("read system credential vault {account}"))
        }
    }
}

fn delete_keyring_password(account: &str) {
    match keyring_entry_for(account).and_then(|entry| {
        entry
            .delete_credential()
            .with_context(|| format!("delete system credential vault {account}"))
    }) {
        Ok(()) | Err(_) => {}
    }
}

fn load_keyring_credentials() -> Result<Option<CredsRoot>> {
    let Some(json_or_manifest) = get_keyring_password(KEYRING_CREDENTIALS_ACCOUNT)? else {
        return Ok(None);
    };

    let manifest = read_chunk_manifest(&json_or_manifest)
        .ok_or_else(|| anyhow!("invalid system credential vault manifest"))?;
    let mut json = String::new();
    for index in 0..manifest.chunks {
        let account = chunk_account(manifest.generation.as_deref(), index);
        let chunk = get_keyring_password(&account)?
            .ok_or_else(|| anyhow!("missing system credential vault chunk {index}"))?;
        json.push_str(&chunk);
    }

    serde_json::from_str::<CredsRoot>(&json)
        .map(Some)
        .context("decode system credential vault payload")
}

fn load_legacy_keyring_credentials() -> CredsRoot {
    match load_legacy_keyring_credentials_for_update() {
        Ok(root) => root,
        Err(e) => {
            log::warn!("[vault] read legacy vault credentials failed: {e}");
            CredsRoot::default()
        }
    }
}

fn load_legacy_keyring_credentials_for_update() -> Result<CredsRoot> {
    let mut root = CredsRoot::default();
    for account in CredentialAccount::all() {
        let legacy_account = account.keyring_account();
        match get_keyring_password(legacy_account) {
            Ok(Some(value)) => write_account(&mut root, *account, Some(value)),
            Ok(None) => {}
            Err(e) => return Err(e.context(format!("read legacy vault {legacy_account}"))),
        }
    }
    Ok(clean_credentials(&root))
}

fn remove_legacy_keyring_credentials() {
    for account in CredentialAccount::all() {
        delete_keyring_password(account.keyring_account());
    }
}

fn load_legacy_credentials() -> Option<CredsRoot> {
    credentials_path()
        .ok()
        .and_then(|p| read_legacy_credentials_file(&p))
}

fn legacy_vault_has_credentials(root: &CredsRoot) -> bool {
    !root.providers.asr.is_empty()
        || !root.providers.llm.is_empty()
        || !root
            .assistantApiKey
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
}

fn load_legacy_sources_without_migration() -> CredsRoot {
    if let Some(legacy) = load_legacy_credentials() {
        return legacy;
    }

    let legacy_vault = load_legacy_keyring_credentials();
    if legacy_vault_has_credentials(&legacy_vault) {
        return legacy_vault;
    }

    CredsRoot::default()
}

fn migrate_legacy_sources() -> CredsRoot {
    match migrate_legacy_sources_for_update() {
        Ok(root) => root,
        Err(e) => {
            log::warn!("[vault] legacy credential migration failed: {e}");
            load_legacy_sources_without_migration()
        }
    }
}

fn migrate_legacy_sources_for_update() -> Result<CredsRoot> {
    if let Some(legacy) = load_legacy_credentials() {
        save_credentials(&legacy)?;
        remove_legacy_keyring_credentials();
        return Ok(legacy);
    }

    let legacy_vault = load_legacy_keyring_credentials_for_update()?;
    if legacy_vault_has_credentials(&legacy_vault) {
        save_credentials(&legacy_vault)?;
        remove_legacy_keyring_credentials();
        return Ok(legacy_vault);
    }

    Ok(CredsRoot::default())
}

fn load_credentials() -> CredsRoot {
    if let Some(cached) = credentials_cache().lock().as_ref().cloned() {
        return cached;
    }
    match load_keyring_credentials() {
        Ok(Some(root)) => {
            // 不在这里调 remove_legacy_keyring_credentials() —— 它内部对每个
            // 旧 account 各做一次 keyring delete，每次 delete 在 macOS Keychain
            // 上仍要触发 ACL 检查。第一次成功 load 时 legacy entries 通常已经
            // 被 migrate_legacy_sources_for_update 清理过了；这里若再无脑跑，
            // 只会反复弹「OpenLess 想删除 X」十几次。文件 legacy（plaintext
            // JSON）不需要 ACL，可继续 best-effort 删除。
            remove_legacy_credentials_file_best_effort();
            store_credentials_cache(&root);
            root
        }
        Ok(None) => {
            // 没有现成 chunked manifest —— 走 migrate（如果有 legacy 则写入并返回写后的 root）。
            // migrate_legacy_sources 内部 save_credentials 已经会刷 cache，这里再补一次
            // 是为了「无 legacy 也无 manifest」走默认 root 的路径也能进 cache。
            let root = migrate_legacy_sources();
            store_credentials_cache(&root);
            root
        }
        Err(e) => {
            // **不缓存 keyring 错误路径下的 fallback**。Keychain 可能只是临时不可读
            // （用户尚未在第一次弹窗里点同意 / DataProtection 错误 / login keychain
            // 还没 unlock）；如果在这里把 legacy fallback 写进 cache，等用户授权后
            // 我们就再也不会重读 keyring，整个进程生命周期里都拿 stale 数据。下次
            // 调用让它再尝试一次 keyring。pr_agent feedback on PR #394。
            log::warn!("[vault] system credential read failed: {e}");
            load_legacy_sources_without_migration()
        }
    }
}

fn load_credentials_for_update() -> Result<CredsRoot> {
    if let Some(cached) = credentials_cache().lock().as_ref().cloned() {
        return Ok(cached);
    }
    match load_keyring_credentials() {
        Ok(Some(root)) => {
            // 同 load_credentials：不再每次 update 都尝试 delete legacy keyring
            // entries，避免反复触发 macOS Keychain ACL 弹窗。
            remove_legacy_credentials_file_best_effort();
            store_credentials_cache(&root);
            Ok(root)
        }
        Ok(None) => {
            // migrate_legacy_sources_for_update 内部如果实际 migrate 会调
            // save_credentials，cache 会被刷新；如果只返回 default root（没 legacy），
            // 我们这里再显式 cache 一次防御性补一下。
            let root = migrate_legacy_sources_for_update()?;
            store_credentials_cache(&root);
            Ok(root)
        }
        // 错误路径不缓存 —— 同 load_credentials 注释；让下次读重试 keyring。
        Err(e) => Err(e),
    }
}

fn save_credentials(root: &CredsRoot) -> Result<()> {
    let cleaned = clean_credentials(root);
    let json = serde_json::to_string(&cleaned).context("encode credentials failed")?;
    let previous_manifest = get_keyring_password(KEYRING_CREDENTIALS_ACCOUNT)
        .ok()
        .flatten()
        .and_then(|value| read_chunk_manifest(&value));
    let chunks = chunk_json_payload(&json);

    // 先写所有 chunks（稳定名），再写 manifest —— 保证 partial-write 不会让
    // manifest 指向不完整 chunks。stable name 让 macOS Keychain ACL 一次允许后
    // 长期有效，不再因 UUID 轮换反复弹窗（这是 PR #277 早期 UUID-rotation
    // 设计的回退）。
    for (index, chunk) in chunks.iter().enumerate() {
        let account = chunk_account(None, index);
        keyring_entry_for(&account)?
            .set_password(chunk)
            .with_context(|| format!("write system credential vault chunk {index}"))?;
    }

    let manifest = CredsChunkManifest {
        openless_credentials_storage: "chunked".to_string(),
        version: 1,
        generation: None,
        chunks: chunks.len(),
    };
    let manifest_json =
        serde_json::to_string(&manifest).context("encode credential manifest failed")?;
    keyring_entry()?
        .set_password(&manifest_json)
        .context("write system credential vault manifest")?;

    // 清理旧 chunks：
    // 1) 旧 manifest 用 UUID generation → 那一代 chunks 全删（迁移到 stable name）
    // 2) 旧 manifest 也是 stable name，但 chunks 数量比这次多 → 删多余的 idx
    if let Some(previous) = previous_manifest {
        match previous.generation.as_deref() {
            Some(prev_gen) => {
                for index in 0..previous.chunks {
                    delete_keyring_password(&chunk_account(Some(prev_gen), index));
                }
            }
            None => {
                for index in chunks.len()..previous.chunks {
                    delete_keyring_password(&chunk_account(None, index));
                }
            }
        }
    }

    remove_legacy_credentials_file_best_effort();
    // 写完成功后立刻刷新 process cache —— 同进程后续读不再回 Keychain。
    // 见 CREDENTIALS_CACHE 的 doc。
    store_credentials_cache(&cleaned);
    Ok(())
}

fn lookup_account(root: &CredsRoot, account: CredentialAccount) -> Option<String> {
    let asr = root.providers.asr.get(&root.active.asr);
    let llm = root.providers.llm.get(&root.active.llm);
    let pick = |s: &Option<String>| s.as_ref().filter(|v| !v.is_empty()).cloned();
    match account {
        CredentialAccount::VolcengineAppKey => {
            asr.and_then(|e| pick(&e.appKey).or_else(|| pick(&e.apiKey)))
        }
        CredentialAccount::VolcengineAccessKey => asr.and_then(|e| pick(&e.accessKey)),
        CredentialAccount::VolcengineResourceId => asr.and_then(|e| pick(&e.resourceId)),
        CredentialAccount::ArkApiKey => llm.and_then(|e| pick(&e.apiKey)),
        CredentialAccount::AssistantApiKey => pick(&root.assistantApiKey),
        CredentialAccount::ArkModelId => llm
            .and_then(|e| pick(&e.model))
            .or_else(|| (root.active.llm == "ark").then(|| ARK_DEFAULT_LLM_MODEL.to_string())),
        CredentialAccount::ArkEndpoint => llm.and_then(|e| pick(&e.baseURL)),
        CredentialAccount::AsrApiKey => asr.and_then(|e| pick(&e.apiKey)),
        CredentialAccount::AsrEndpoint => asr.and_then(|e| pick(&e.baseURL)),
        CredentialAccount::AsrModel => asr.and_then(|e| pick(&e.model)),
        CredentialAccount::AsrVocabularyId => asr.and_then(|e| pick(&e.vocabularyId)),
    }
}

fn write_account(root: &mut CredsRoot, account: CredentialAccount, value: Option<String>) {
    let asr_id = root.active.asr.clone();
    let llm_id = root.active.llm.clone();
    let normalized = value.and_then(|v| if v.is_empty() { None } else { Some(v) });
    match account {
        CredentialAccount::VolcengineAppKey => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.appKey = normalized;
        }
        CredentialAccount::VolcengineAccessKey => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.accessKey = normalized;
        }
        CredentialAccount::VolcengineResourceId => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.resourceId = normalized;
        }
        CredentialAccount::ArkApiKey => {
            let entry = root.providers.llm.entry(llm_id).or_default();
            entry.apiKey = normalized;
        }
        CredentialAccount::AssistantApiKey => {
            root.assistantApiKey = normalized;
        }
        CredentialAccount::ArkModelId => {
            let entry = root.providers.llm.entry(llm_id).or_default();
            entry.model = normalized;
        }
        CredentialAccount::ArkEndpoint => {
            let entry = root.providers.llm.entry(llm_id).or_default();
            entry.baseURL = normalized;
        }
        CredentialAccount::AsrApiKey => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.apiKey = normalized;
        }
        CredentialAccount::AsrEndpoint => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.baseURL = normalized;
        }
        CredentialAccount::AsrModel => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.model = normalized;
        }
        CredentialAccount::AsrVocabularyId => {
            let entry = root.providers.asr.entry(asr_id).or_default();
            entry.vocabularyId = normalized;
        }
    }
}

// ───────────────────────── HistoryStore ─────────────────────────

pub struct HistoryStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl HistoryStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        Ok(Self {
            path: dir.join(HISTORY_FILE),
            lock: Mutex::new(()),
        })
    }

    pub fn list(&self) -> Result<Vec<DictationSession>> {
        let _guard = self.lock.lock();
        self.read_locked()
    }

    #[cfg(test)]
    pub fn append(&self, session: DictationSession) -> Result<()> {
        self.append_with_retention(session, 0)
    }

    /// `retention_days == 0` 跟旧 append 行为一致（不按时间清理）。
    /// `> 0` 时在写入新条目后顺手把超过 N 天的会话裁掉，写入时就完成清理，
    /// 不需要后台轮询。最后再受 200 条硬上限约束（HISTORY_CAP）。
    pub fn append_with_retention(
        &self,
        session: DictationSession,
        retention_days: u32,
    ) -> Result<()> {
        let _guard = self.lock.lock();
        let mut sessions = self.read_locked()?;
        // Prepend so the newest session is at index 0, matching the Swift impl.
        sessions.insert(0, session);
        if retention_days > 0 {
            let cutoff = chrono::Utc::now() - chrono::Duration::days(i64::from(retention_days));
            sessions.retain(|s| {
                chrono::DateTime::parse_from_rfc3339(&s.created_at)
                    .map(|t| t.with_timezone(&chrono::Utc) >= cutoff)
                    // 解析失败时保守保留——避免错误的时间戳让用户丢历史。
                    .unwrap_or(true)
            });
        }
        if sessions.len() > HISTORY_CAP {
            sessions.truncate(HISTORY_CAP);
        }
        self.write_locked(&sessions)
    }

    /// 返回最近 N 分钟内的会话（newest-first）。`minutes == 0` → 空 Vec，
    /// 调用方据此跳过对话感知 polish 路径。
    pub fn recent_within_minutes(&self, minutes: u32) -> Result<Vec<DictationSession>> {
        if minutes == 0 {
            return Ok(Vec::new());
        }
        let _guard = self.lock.lock();
        let sessions = self.read_locked()?;
        let cutoff = chrono::Utc::now() - chrono::Duration::minutes(i64::from(minutes));
        // sessions 是 newest-first，超出窗口的会话之后的都更老，take_while 即可。
        let filtered: Vec<DictationSession> = sessions
            .into_iter()
            .take_while(|s| {
                chrono::DateTime::parse_from_rfc3339(&s.created_at)
                    .map(|t| t.with_timezone(&chrono::Utc) >= cutoff)
                    .unwrap_or(false)
            })
            .collect();
        Ok(filtered)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock();
        let mut sessions = self.read_locked()?;
        let original_len = sessions.len();
        sessions.retain(|s| s.id != id);
        if sessions.len() == original_len {
            return Ok(());
        }
        self.write_locked(&sessions)
    }

    pub fn delete_many(&self, ids: &[String]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let _guard = self.lock.lock();
        let mut sessions = self.read_locked()?;
        let original_len = sessions.len();
        sessions.retain(|s| !ids.iter().any(|id| id == &s.id));
        let removed = original_len.saturating_sub(sessions.len());
        if removed > 0 {
            self.write_locked(&sessions)?;
        }
        Ok(removed)
    }

    pub fn clear(&self) -> Result<()> {
        let _guard = self.lock.lock();
        self.write_locked(&Vec::<DictationSession>::new())
    }

    pub fn update_final_text(&self, id: &str, new_final_text: &str) -> Result<(DictationSession, String)> {
        let _guard = self.lock.lock();
        let mut sessions = self.read_locked()?;
        let idx = sessions
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!("未找到对应的历史记录"))?;
        let previous = sessions[idx].final_text.clone();
        sessions[idx].final_text = new_final_text.to_string();
        let updated = sessions[idx].clone();
        self.write_locked(&sessions)?;
        Ok((updated, previous))
    }

    pub fn update_recovered_transcript(
        &self,
        id: &str,
        raw_transcript: &str,
        final_text: &str,
        duration_ms: u64,
    ) -> Result<DictationSession> {
        let _guard = self.lock.lock();
        let mut sessions = self.read_locked()?;
        let idx = sessions
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!("未找到对应的历史记录"))?;
        sessions[idx].raw_transcript = raw_transcript.to_string();
        sessions[idx].final_text = final_text.to_string();
        sessions[idx].duration_ms = Some(duration_ms);
        sessions[idx].error_code = None;
        if sessions[idx].insert_status == crate::types::InsertStatus::Failed {
            sessions[idx].insert_status = crate::types::InsertStatus::CopiedFallback;
        }
        let updated = sessions[idx].clone();
        self.write_locked(&sessions)?;
        Ok(updated)
    }

    fn read_locked(&self) -> Result<Vec<DictationSession>> {
        read_or_default::<Vec<DictationSession>>(&self.path)
    }

    fn write_locked(&self, sessions: &[DictationSession]) -> Result<()> {
        let json = serde_json::to_vec_pretty(sessions).context("encode history failed")?;
        atomic_write(&self.path, &json)?;
        mirror_history_to_v2_db_if_default_path(&self.path, sessions);
        Ok(())
    }

    /// Hybrid SQLite FTS5 + CJK substring search with automatic fallback when running
    /// against an isolated test HistoryStore path.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<DictationSession>> {
        let capped = limit.clamp(1, HISTORY_CAP);
        let trimmed = query.trim();
        if is_default_store_file(&self.path, HISTORY_FILE) {
            if let Some(db) = global_stype_db() {
                if let Ok(payloads) = db.search_history_payloads(trimmed, capped) {
                    let mut out = Vec::with_capacity(payloads.len());
                    for raw in payloads {
                        if let Ok(item) = serde_json::from_str::<DictationSession>(&raw) {
                            out.push(item);
                        }
                    }
                    return Ok(out);
                }
            }
        }
        let all = self.list()?;
        if trimmed.is_empty() {
            return Ok(all.into_iter().take(capped).collect());
        }
        let q_lower = trimmed.to_lowercase();
        Ok(all
            .into_iter()
            .filter(|s| {
                s.final_text.to_lowercase().contains(&q_lower)
                    || s.raw_transcript.to_lowercase().contains(&q_lower)
                    || s.app_name
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&q_lower)
            })
            .take(capped)
            .collect())
    }
}

// ───────────────────────── PreferencesStore ─────────────────────────

pub struct PreferencesStore {
    path: PathBuf,
    state: Mutex<UserPreferences>,
}

impl PreferencesStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        let path = dir.join(PREFERENCES_FILE);
        #[cfg(not(test))]
        let mut prefs = if path.exists() {
            read_or_default::<UserPreferences>(&path).unwrap_or_else(|e| {
                log::warn!(
                    "[prefs] load {} failed, using defaults: {}",
                    path.display(),
                    e
                );
                UserPreferences::default()
            })
        } else {
            UserPreferences::default()
        };
        #[cfg(test)]
        let prefs = if path.exists() {
            read_or_default::<UserPreferences>(&path).unwrap_or_else(|_| UserPreferences::default())
        } else {
            UserPreferences::default()
        };
        #[cfg(not(test))]
        if path.exists() && !prefs.v2_omni_hotkey_initialized {
            if prefs.hotkey.mode == crate::types::HotkeyMode::Toggle {
                prefs.hotkey.mode = crate::types::HotkeyMode::TapOrHold;
                log::info!(
                    "[prefs] migrated legacy Toggle hotkey mode to Stype 2.0 4-in-1 TapOrHold"
                );
            }
            prefs.v2_omni_hotkey_initialized = true;
            if let Ok(json) = serde_json::to_vec_pretty(&prefs) {
                let _ = atomic_write(&path, &json);
            }
        }
        Ok(Self {
            path,
            state: Mutex::new(prefs),
        })
    }

    pub fn get(&self) -> UserPreferences {
        self.state.lock().clone()
    }

    pub fn set(&self, prefs: UserPreferences) -> Result<()> {
        let json = serde_json::to_vec_pretty(&prefs).context("encode prefs failed")?;
        atomic_write(&self.path, &json)?;
        let mut guard = self.state.lock();
        *guard = prefs;
        Ok(())
    }

    /// 从磁盘重读 preferences.json 并覆盖内存态。
    /// 供 CLI `--reload-prefs` 使用:外部工具(agent/脚本)直接编辑 JSON 后,
    /// 让运行中的应用即时生效,不必重启。文件损坏时报错、内存态不动。
    pub fn reload_from_disk(&self) -> Result<UserPreferences> {
        let prefs = read_or_default::<UserPreferences>(&self.path)?;
        let mut guard = self.state.lock();
        *guard = prefs.clone();
        Ok(prefs)
    }

    pub fn update<F>(&self, update: F) -> Result<UserPreferences>
    where
        F: FnOnce(&mut UserPreferences) -> Result<()>,
    {
        let mut guard = self.state.lock();
        let mut next = guard.clone();
        update(&mut next)?;
        let json = serde_json::to_vec_pretty(&next).context("encode prefs failed")?;
        atomic_write(&self.path, &json)?;
        *guard = next.clone();
        Ok(next)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StylePackArchiveManifest {
    schema_version: u32,
    id: String,
    name: String,
    description: String,
    author: Option<String>,
    version: String,
    base_mode: PolishMode,
    tags: Vec<String>,
    #[serde(default)]
    app_profile_ids: Vec<String>,
    tone_instruction: Option<String>,
    format_instruction: Option<String>,
    #[serde(default)]
    expert_profile: Option<ExpertProfile>,
    #[serde(default)]
    scene_rule: Option<SceneRecognitionRule>,
    prompt_file: String,
    examples_file: String,
    icon_file: Option<String>,
    recommended_model: Option<String>,
    compatible_app_version: Option<String>,
}

pub struct StylePackStore {
    path: PathBuf,
    asset_root: PathBuf,
    state: Mutex<Vec<StylePack>>,
}

pub struct ImportedStylePackArchive {
    pub pack: StylePack,
    pub scene_rule: Option<SceneRecognitionRule>,
}

impl StylePackStore {
    pub fn new(prefs: &PreferencesStore) -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        let path = dir.join(STYLE_PACKS_FILE);
        let asset_root = dir.join(STYLE_PACK_ASSETS_DIR);
        ensure_dir(&asset_root)?;

        let mut packs = if path.exists() {
            read_or_default::<Vec<StylePack>>(&path).unwrap_or_else(|error| {
                log::warn!(
                    "[style-packs] load {} failed, using builtin defaults: {}",
                    path.display(),
                    error
                );
                Vec::new()
            })
        } else {
            Vec::new()
        };

        let mut prefs_snapshot = prefs.get();
        let mut changed = migrate_style_packs_from_preferences(&mut packs, &prefs_snapshot);
        if ensure_at_least_one_style_pack_enabled(&mut packs) {
            changed = true;
        }
        let active_pref_for_log = prefs_snapshot.active_style_pack_id.clone();
        let enabled_modes_for_log = prefs_snapshot.enabled_modes.clone();
        if sync_style_pack_preferences(&mut prefs_snapshot, &packs) {
            prefs.set(prefs_snapshot)?;
        }
        if changed {
            write_style_packs_file(&path, &packs)?;
        }
        log::info!(
            "[style-pack] store ready: file={} packs={} changed={} active_pref={} enabled_modes={:?}",
            path.display(),
            packs.len(),
            changed,
            active_pref_for_log,
            enabled_modes_for_log
        );

        Ok(Self {
            path,
            asset_root,
            state: Mutex::new(packs),
        })
    }

    pub fn list(&self) -> Result<Vec<StylePack>> {
        Ok(self.state.lock().clone())
    }

    pub fn list_with_active(&self, active_style_pack_id: &str) -> Result<Vec<StylePack>> {
        let mut packs = self.list()?;
        for pack in &mut packs {
            pack.active = pack.id == active_style_pack_id;
        }
        Ok(packs)
    }

    pub fn get(&self, id: &str) -> Result<StylePack> {
        self.state
            .lock()
            .iter()
            .find(|pack| pack.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("style pack {} not found", id))
    }

    pub fn get_or_default_active(&self, active_style_pack_id: &str) -> Result<StylePack> {
        let packs = self.state.lock().clone();
        if let Some(pack) = packs
            .iter()
            .find(|pack| pack.id == active_style_pack_id && pack.enabled)
            .cloned()
        {
            return Ok(pack);
        }
        if let Some(pack) = packs
            .iter()
            .find(|pack| pack.id == BUILTIN_STYLE_PACK_LIGHT_ID && pack.enabled)
            .cloned()
        {
            return Ok(pack);
        }
        packs
            .into_iter()
            .find(|pack| pack.enabled)
            .ok_or_else(|| anyhow!("no enabled style pack available"))
    }

    /// 从模板新建一个 imported 风格包（"+"按钮路径）。
    /// 跟 ZIP 导入不同：没有 manifest.json、没有 assets，纯空白模板。
    /// 调用方负责 set `prefs.active_style_pack_id` 等高层 wiring（这里只管落盘）。
    pub fn create_from_template(&self, template: StylePack) -> Result<StylePack> {
        let mut packs = self.state.lock();
        let base_id = if template.id.trim().is_empty() {
            format!("imported-{}", Uuid::new_v4().simple())
        } else {
            template.id.clone()
        };
        let assigned_id = unique_imported_style_pack_id(&packs, &base_id);
        let now = Utc::now().to_rfc3339();
        let mut pack = template;
        pack.id = assigned_id;
        pack.kind = StylePackKind::Imported;
        pack.expert_profile = normalize_expert_profile(pack.expert_profile);
        pack.created_at = Some(now.clone());
        pack.updated_at = Some(now);
        pack.active = false;
        pack.enabled = true;
        packs.push(pack.clone());
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] created from template id={} base_mode={:?} prompt_chars={} examples={}",
            pack.id,
            pack.base_mode,
            pack.prompt.chars().count(),
            pack.examples.len()
        );
        Ok(pack)
    }

    pub fn upsert(&self, incoming: StylePack) -> Result<StylePack> {
        let mut packs = self.state.lock();
        let index = packs
            .iter()
            .position(|pack| pack.id == incoming.id)
            .ok_or_else(|| anyhow!("style pack {} not found", incoming.id))?;
        let existing = packs[index].clone();
        let updated = merge_style_pack_update(existing, incoming)?;
        packs[index] = updated.clone();
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] saved id={} kind={:?} base_mode={:?} prompt_chars={} examples={} tags={} version={}",
            updated.id,
            updated.kind,
            updated.base_mode,
            updated.prompt.chars().count(),
            updated.examples.len(),
            updated.tags.len(),
            updated.version
        );
        Ok(updated)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<StylePack> {
        let mut packs = self.state.lock();
        let index = packs
            .iter()
            .position(|pack| pack.id == id)
            .ok_or_else(|| anyhow!("style pack {} not found", id))?;
        packs[index].enabled = enabled;
        packs[index].updated_at = Some(Utc::now().to_rfc3339());
        if ensure_at_least_one_style_pack_enabled(&mut packs) {
            packs[index].updated_at = Some(Utc::now().to_rfc3339());
        }
        let updated = packs[index].clone();
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] set_enabled id={} enabled={} base_mode={:?}",
            updated.id,
            updated.enabled,
            updated.base_mode
        );
        Ok(updated)
    }

    pub fn reset_builtin(&self, id: &str) -> Result<StylePack> {
        let builtin = builtin_style_packs()
            .into_iter()
            .find(|pack| pack.id == id)
            .ok_or_else(|| anyhow!("style pack {} is not a builtin pack", id))?;
        let mut packs = self.state.lock();
        let index = packs
            .iter()
            .position(|pack| pack.id == id)
            .ok_or_else(|| anyhow!("style pack {} not found", id))?;
        let existing = packs[index].clone();
        let mut reset = builtin;
        reset.enabled = existing.enabled;
        reset.created_at = existing
            .created_at
            .or_else(|| Some(Utc::now().to_rfc3339()));
        reset.updated_at = Some(Utc::now().to_rfc3339());
        packs[index] = reset.clone();
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] reset_builtin id={} base_mode={:?} prompt_chars={} examples={}",
            reset.id,
            reset.base_mode,
            reset.prompt.chars().count(),
            reset.examples.len()
        );
        Ok(reset)
    }

    pub fn remove(&self, id: &str) -> Result<StylePack> {
        let mut packs = self.state.lock();
        let index = packs
            .iter()
            .position(|pack| pack.id == id)
            .ok_or_else(|| anyhow!("style pack {} not found", id))?;
        if packs.len() <= 1 {
            return Err(anyhow!("cannot delete the last style pack"));
        }
        let removed = packs[index].clone();
        remove_style_pack_assets(&self.asset_root, &packs[index]);
        packs.remove(index);
        if ensure_at_least_one_style_pack_enabled(&mut packs) {
            // write updated fallback state as well
        }
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] removed id={} kind={:?} base_mode={:?}",
            removed.id,
            removed.kind,
            removed.base_mode
        );
        Ok(removed)
    }

    pub fn restore_default_builtins(&self) -> Result<Vec<StylePack>> {
        let mut packs = self.state.lock();
        let now = Utc::now().to_rfc3339();
        let mut restored = Vec::new();
        for builtin in builtin_style_packs() {
            if let Some(index) = packs.iter().position(|pack| pack.id == builtin.id) {
                let existing = packs[index].clone();
                let mut reset = builtin;
                reset.enabled = existing.enabled;
                reset.created_at = existing.created_at.or_else(|| Some(now.clone()));
                reset.updated_at = Some(now.clone());
                restored.push(reset.clone());
                packs[index] = reset;
            } else {
                let mut pack = builtin;
                pack.created_at = Some(now.clone());
                pack.updated_at = Some(now.clone());
                pack.active = false;
                restored.push(pack.clone());
                packs.push(pack);
            }
        }
        if restored.is_empty() {
            return Ok(restored);
        }
        if ensure_at_least_one_style_pack_enabled(&mut packs) {
            // write updated fallback state as well
        }
        packs.sort_by(|left, right| {
            style_pack_sort_key(left)
                .cmp(&style_pack_sort_key(right))
                .then_with(|| left.name.cmp(&right.name))
        });
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] restored default builtins count={} ids={}",
            restored.len(),
            restored
                .iter()
                .map(|pack| pack.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
        Ok(restored)
    }

    pub fn import_from_zip_archive(&self, zip_path: &Path) -> Result<ImportedStylePackArchive> {
        let file = fs::File::open(zip_path)
            .with_context(|| format!("open style pack zip failed: {}", zip_path.display()))?;
        let mut archive = zip::ZipArchive::new(file).context("open style pack zip archive")?;
        let manifest: StylePackArchiveManifest =
            read_zip_json_entry(&mut archive, "manifest.json")?;
        let prompt = read_zip_string_entry(&mut archive, &manifest.prompt_file)?;
        let examples =
            read_zip_json_entry::<Vec<StylePackExample>>(&mut archive, &manifest.examples_file)?;

        let mut packs = self.state.lock();
        let now = Utc::now().to_rfc3339();
        let pack_id = unique_imported_style_pack_id(&packs, &manifest.id);
        let tags = normalize_tags(&manifest.tags);
        let app_profile_ids = normalize_tags(&manifest.app_profile_ids);
        let expert_profile = normalize_imported_expert_profile(
            manifest.expert_profile,
            &tags,
            &manifest.name,
            &manifest.id,
        );
        let icon_path = if let Some(icon_file) = manifest.icon_file.as_deref() {
            extract_style_pack_icon(&mut archive, &self.asset_root, &pack_id, icon_file)?
        } else {
            None
        };
        let pack = StylePack {
            id: pack_id,
            name: manifest.name.trim().to_string(),
            description: manifest.description.trim().to_string(),
            author: manifest
                .author
                .and_then(|value| normalize_optional_text(Some(value))),
            version: normalize_version(&manifest.version),
            kind: StylePackKind::Imported,
            base_mode: manifest.base_mode,
            prompt,
            app_profile_ids,
            tone_instruction: manifest
                .tone_instruction
                .and_then(|value| normalize_optional_text(Some(value))),
            format_instruction: manifest
                .format_instruction
                .and_then(|value| normalize_optional_text(Some(value))),
            expert_profile,
            examples,
            tags,
            icon_path,
            created_at: Some(now.clone()),
            updated_at: Some(now),
            enabled: true,
            active: false,
            recommended_model: manifest
                .recommended_model
                .and_then(|value| normalize_optional_text(Some(value))),
            compatible_app_version: manifest
                .compatible_app_version
                .and_then(|value| normalize_optional_text(Some(value))),
        };
        let scene_rule = manifest
            .scene_rule
            .clone()
            .map(|rule| remap_imported_scene_rule(rule, &pack.id, &pack.name));
        packs.insert(0, pack.clone());
        write_style_packs_file(&self.path, &packs)?;
        log::info!(
            "[style-pack] imported source={} installed_id={} manifest_id={} base_mode={:?} prompt_chars={} examples={} tags={} icon={} scene_rule={}",
            zip_path.display(),
            pack.id,
            manifest.id,
            pack.base_mode,
            pack.prompt.chars().count(),
            pack.examples.len(),
            pack.tags.len(),
            pack.icon_path.is_some(),
            scene_rule.is_some()
        );
        Ok(ImportedStylePackArchive { pack, scene_rule })
    }

    pub fn export_to_zip_with_scene_rule(
        &self,
        id: &str,
        target_path: &Path,
        scene_rule: Option<SceneRecognitionRule>,
    ) -> Result<()> {
        let pack = self.get(id)?;
        if let Some(parent) = target_path.parent() {
            ensure_dir(parent)?;
        }
        let file = fs::File::create(target_path)
            .with_context(|| format!("create style pack zip failed: {}", target_path.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        let icon_file = pack
            .icon_path
            .as_deref()
            .and_then(|path| Path::new(path).file_name())
            .and_then(|file_name| file_name.to_str())
            .map(|name| format!("assets/{name}"));

        let manifest = StylePackArchiveManifest {
            schema_version: 2,
            id: pack.id.clone(),
            name: pack.name.clone(),
            description: pack.description.clone(),
            author: pack.author.clone(),
            version: pack.version.clone(),
            base_mode: pack.base_mode,
            tags: pack.tags.clone(),
            app_profile_ids: pack.app_profile_ids.clone(),
            tone_instruction: pack.tone_instruction.clone(),
            format_instruction: pack.format_instruction.clone(),
            expert_profile: pack.expert_profile.clone(),
            scene_rule: scene_rule.and_then(|rule| export_scene_rule_for_pack(&pack, rule)),
            prompt_file: "prompt.md".into(),
            examples_file: "examples.json".into(),
            icon_file: icon_file.clone(),
            recommended_model: pack.recommended_model.clone(),
            compatible_app_version: pack.compatible_app_version.clone(),
        };

        zip.start_file("manifest.json", options)
            .context("write style pack manifest entry")?;
        zip.write_all(
            serde_json::to_string_pretty(&manifest)
                .context("encode style pack manifest")?
                .as_bytes(),
        )
        .context("write style pack manifest body")?;

        zip.start_file("prompt.md", options)
            .context("write style pack prompt entry")?;
        zip.write_all(pack.prompt.as_bytes())
            .context("write style pack prompt body")?;

        zip.start_file("examples.json", options)
            .context("write style pack examples entry")?;
        zip.write_all(
            serde_json::to_string_pretty(&pack.examples)
                .context("encode style pack examples")?
                .as_bytes(),
        )
        .context("write style pack examples body")?;

        if let (Some(source_icon_path), Some(zip_icon_path)) = (&pack.icon_path, &icon_file) {
            let icon_source = Path::new(source_icon_path);
            if icon_source.exists() {
                zip.start_file(zip_icon_path, options)
                    .context("write style pack icon entry")?;
                let bytes = fs::read(icon_source).with_context(|| {
                    format!("read style pack icon failed: {}", icon_source.display())
                })?;
                zip.write_all(&bytes)
                    .context("write style pack icon body")?;
            }
        }

        zip.finish().context("finalize style pack zip")?;
        log::info!(
            "[style-pack] exported id={} target={} base_mode={:?} prompt_chars={} examples={} icon={} scene_rule={}",
            pack.id,
            target_path.display(),
            pack.base_mode,
            pack.prompt.chars().count(),
            pack.examples.len(),
            pack.icon_path.is_some(),
            manifest.scene_rule.is_some()
        );
        Ok(())
    }
}

fn write_style_packs_file(path: &Path, packs: &[StylePack]) -> Result<()> {
    let json = serde_json::to_vec_pretty(packs).context("encode style packs failed")?;
    atomic_write(path, &json)
}

fn export_scene_rule_for_pack(
    pack: &StylePack,
    mut rule: SceneRecognitionRule,
) -> Option<SceneRecognitionRule> {
    if rule.style_pack_id != pack.id {
        return None;
    }
    if rule.label.trim().is_empty() {
        rule.label = pack.name.clone();
    }
    rule.min_confidence = rule.min_confidence.clamp(1, 100);
    Some(rule)
}

fn remap_imported_scene_rule(
    mut rule: SceneRecognitionRule,
    imported_pack_id: &str,
    imported_pack_name: &str,
) -> SceneRecognitionRule {
    rule.id = scene_rule_id_for_style_pack(imported_pack_id);
    rule.style_pack_id = imported_pack_id.to_string();
    if rule.label.trim().is_empty() {
        rule.label = imported_pack_name.to_string();
    }
    rule.min_confidence = rule.min_confidence.clamp(1, 100);
    rule
}

fn scene_rule_id_for_style_pack(pack_id: &str) -> String {
    let sanitized: String = pack_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    format!("scene-{sanitized}")
}

fn migrate_style_packs_from_preferences(
    packs: &mut Vec<StylePack>,
    prefs: &UserPreferences,
) -> bool {
    let mut changed = false;
    let legacy_prompts = prefs.style_system_prompts.clone();
    for builtin in builtin_style_packs() {
        if let Some(index) = packs.iter().position(|pack| pack.id == builtin.id) {
            let pack = &mut packs[index];
            if pack.kind != StylePackKind::Builtin {
                pack.kind = StylePackKind::Builtin;
                changed = true;
            }
            if pack.name.trim().is_empty() {
                pack.name = builtin.name.clone();
                changed = true;
            }
            if pack.description.trim().is_empty() {
                pack.description = builtin.description.clone();
                changed = true;
            }
            if pack.prompt.trim().is_empty() {
                pack.prompt = builtin.prompt.clone();
                changed = true;
            }
            if pack.examples.is_empty() {
                pack.examples = builtin.examples.clone();
                changed = true;
            }
            if pack.tags.is_empty() {
                pack.tags = builtin.tags.clone();
                changed = true;
            }
            if pack.version.trim().is_empty() {
                pack.version = builtin.version.clone();
                changed = true;
            }
            if pack.author.is_none() {
                pack.author = builtin.author.clone();
                changed = true;
            }
            if pack.app_profile_ids.is_empty() && !builtin.app_profile_ids.is_empty() {
                pack.app_profile_ids = builtin.app_profile_ids.clone();
                changed = true;
            }
            if pack.tone_instruction.is_none() && builtin.tone_instruction.is_some() {
                pack.tone_instruction = builtin.tone_instruction.clone();
                changed = true;
            }
            if pack.format_instruction.is_none() && builtin.format_instruction.is_some() {
                pack.format_instruction = builtin.format_instruction.clone();
                changed = true;
            }
            if pack.expert_profile.is_none() && builtin.expert_profile.is_some() {
                pack.expert_profile = builtin.expert_profile.clone();
                changed = true;
            }
            if pack.compatible_app_version.is_none() {
                pack.compatible_app_version = builtin.compatible_app_version.clone();
                changed = true;
            }
            if upgrade_builtin_expert_output_length_default(pack, &builtin) {
                changed = true;
            }
            if upgrade_web_design_builtin_output_contract(pack, &builtin) {
                changed = true;
            }
            if upgrade_social_reply_builtin_contract(pack, &builtin) {
                changed = true;
            }
            if upgrade_coding_agent_builtin_completion_contract(pack, &builtin) {
                changed = true;
            }
            if pack.created_at.is_none() {
                pack.created_at = Some(Utc::now().to_rfc3339());
                changed = true;
            }
            if pack.base_mode != builtin.base_mode {
                pack.base_mode = builtin.base_mode;
                changed = true;
            }
        } else {
            if prefs
                .removed_builtin_style_pack_ids
                .iter()
                .any(|removed_id| removed_id == &builtin.id)
            {
                continue;
            }
            let mut pack = builtin.clone();
            if builtin_mode_from_style_pack_id(&pack.id).is_some() {
                pack.prompt = legacy_prompts.for_mode(pack.base_mode).to_string();
            }
            pack.enabled = prefs.enabled_modes.contains(&pack.base_mode);
            pack.created_at = Some(Utc::now().to_rfc3339());
            pack.updated_at = Some(Utc::now().to_rfc3339());
            packs.push(pack);
            changed = true;
        }
    }
    packs.sort_by(|left, right| {
        style_pack_sort_key(left)
            .cmp(&style_pack_sort_key(right))
            .then_with(|| left.name.cmp(&right.name))
    });
    changed
}

fn upgrade_web_design_builtin_output_contract(pack: &mut StylePack, builtin: &StylePack) -> bool {
    if pack.id != BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID {
        return false;
    }
    let Some(builtin_profile) = builtin.expert_profile.as_ref() else {
        return false;
    };
    let mut changed = false;

    if pack.prompt.contains("不要因为“专家包”就自动长篇")
        || (pack
            .prompt
            .contains("改用诊断回答：判断、可能原因、建议验证、最小修复")
            && !pack.prompt.contains("诊断也要服从输出长短档位"))
    {
        pack.prompt = builtin.prompt.clone();
        changed = true;
    }

    if let Some(profile) = pack.expert_profile.as_mut() {
        let structure_is_length_notes = profile.output_structure.iter().any(|section| {
            section.contains("1-2 档：")
                || section.contains("3-4 档：")
                || section.contains("5-7 档：")
                || section.contains("非网页排障：")
        });
        let structure_missing_required_headings = !profile
            .output_structure
            .iter()
            .any(|section| section == "页面目标")
            || !profile
                .output_structure
                .iter()
                .any(|section| section == "技术栈/实现提示");
        if structure_is_length_notes || structure_missing_required_headings {
            profile.output_structure = builtin_profile.output_structure.clone();
            changed = true;
        }
        if profile.output_goal.contains("5-7 档才完整展开")
            && !profile.output_goal.contains("不得把原始口述压缩成一句话")
        {
            profile.output_goal = builtin_profile.output_goal.clone();
            changed = true;
        }
        if profile.voice_personality.contains("不用长篇结构掩盖判断") {
            profile.voice_personality = builtin_profile.voice_personality.clone();
            changed = true;
        }
        if !profile
            .guardrails
            .iter()
            .any(|guardrail| guardrail.contains("5-7 档不得把原始口述压缩成一句话"))
        {
            profile.guardrails = builtin_profile.guardrails.clone();
            changed = true;
        }
        if web_design_examples_use_meta_length_contract(&profile.examples) {
            profile.examples = builtin_profile.examples.clone();
            changed = true;
        }
    }

    if changed {
        pack.version = builtin.version.clone();
    }
    changed
}

fn upgrade_social_reply_builtin_contract(pack: &mut StylePack, builtin: &StylePack) -> bool {
    if pack.id != BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID {
        return false;
    }
    let mut changed = false;
    let Some(builtin_profile) = builtin.expert_profile.as_ref() else {
        return false;
    };
    let old_structure = vec![
        "推荐回复".to_string(),
        "可选语气".to_string(),
        "注意边界".to_string(),
    ];

    if pack
        .prompt
        .contains("固定输出标题：推荐回复、可选语气、注意边界")
        || (pack.prompt.contains("直接输出最终可发送的回复正文")
            && !pack.prompt.contains("输出长短滑杆"))
        || (pack.prompt.contains("输出长短滑杆拥有明确效力")
            && !pack.prompt.contains("4-7 档就不要压缩成一句话"))
    {
        pack.prompt = builtin.prompt.clone();
        changed = true;
    }
    if social_reply_examples_use_advice_contract(&pack.examples) {
        pack.examples = builtin.examples.clone();
        changed = true;
    }
    if let Some(profile) = pack.expert_profile.as_mut() {
        if profile.output_structure == old_structure {
            profile.output_structure = builtin_profile.output_structure.clone();
            changed = true;
        }
        if profile.output_goal.contains("必要时给出 2-3 个语气版本")
            || profile.output_goal.contains("输出一段可直接发送的自然回复")
            || (profile
                .output_goal
                .contains("只输出最终可直接发送的回复正文")
                && !profile.output_goal.contains("输出长短滑杆"))
            || (profile.output_goal.contains("输出长短滑杆决定正文展开程度")
                && !profile.output_goal.contains("4-7 必须明显展开"))
        {
            profile.output_goal = builtin_profile.output_goal.clone();
            changed = true;
        }
        if profile.voice_personality == "真诚、轻松、有分寸，不油腻、不操控、不夸张讨好。"
            || (profile
                .voice_personality
                .contains("像真人在当前关系里自然表达")
                && !profile.voice_personality.contains("长回复"))
        {
            profile.voice_personality = builtin_profile.voice_personality.clone();
            changed = true;
        }
        if !profile
            .guardrails
            .iter()
            .any(|guardrail| guardrail.contains("长回复"))
        {
            profile.guardrails = builtin_profile.guardrails.clone();
            changed = true;
        }
        if social_reply_examples_use_advice_contract(&profile.examples) {
            profile.examples = builtin_profile.examples.clone();
            changed = true;
        }
    }
    if changed || matches!(pack.version.as_str(), "2.0.0" | "2.1.0" | "2.2.0" | "2.3.0") {
        pack.version = builtin.version.clone();
    }
    changed
}

fn upgrade_coding_agent_builtin_completion_contract(
    pack: &mut StylePack,
    builtin: &StylePack,
) -> bool {
    if pack.id != BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID {
        return false;
    }
    let Some(builtin_profile) = builtin.expert_profile.as_ref() else {
        return false;
    };
    let mut changed = false;

    if coding_agent_prompt_uses_old_completion_contract(&pack.prompt) {
        pack.prompt = builtin.prompt.clone();
        changed = true;
    }
    if coding_agent_examples_use_old_completion_contract(&pack.examples) {
        pack.examples = builtin.examples.clone();
        changed = true;
    }
    if let Some(profile) = pack.expert_profile.as_mut() {
        if profile.role_identity.contains("工程任务翻译官") {
            profile.role_identity = builtin_profile.role_identity.clone();
            changed = true;
        }
        if profile.output_goal.contains("补齐目标、范围、实现要求")
            || profile.output_goal == "输出一份可直接交给编程 Agent 执行的任务说明。"
        {
            profile.output_goal = builtin_profile.output_goal.clone();
            changed = true;
        }
        if profile.voice_personality.contains("明确暴露不确定点")
            && !profile.voice_personality.contains("主动补齐")
        {
            profile.voice_personality = builtin_profile.voice_personality.clone();
            changed = true;
        }
        if profile
            .guardrails
            .iter()
            .any(|guardrail| guardrail.contains("不确定信息写“未明确”"))
        {
            profile.guardrails = builtin_profile.guardrails.clone();
            changed = true;
        }
        if coding_agent_examples_use_old_completion_contract(&profile.examples) {
            profile.examples = builtin_profile.examples.clone();
            changed = true;
        }
    }

    if changed {
        pack.version = builtin.version.clone();
    }
    changed
}

fn upgrade_builtin_expert_output_length_default(pack: &mut StylePack, builtin: &StylePack) -> bool {
    let (Some(profile), Some(builtin_profile)) = (
        pack.expert_profile.as_mut(),
        builtin.expert_profile.as_ref(),
    ) else {
        return false;
    };
    if profile.output_length_level != DEFAULT_EXPERT_OUTPUT_LENGTH_LEVEL
        || builtin_profile.output_length_level == DEFAULT_EXPERT_OUTPUT_LENGTH_LEVEL
        || !matches!(pack.version.as_str(), "" | "2.0.0" | "2.1.0")
    {
        return false;
    }
    profile.output_length_level = builtin_profile.output_length_level;
    pack.version = builtin.version.clone();
    true
}

fn social_reply_examples_use_advice_contract(examples: &[StylePackExample]) -> bool {
    examples
        .iter()
        .any(|example| social_reply_text_uses_advice_contract(&example.output))
}

fn social_reply_text_uses_advice_contract(text: &str) -> bool {
    ["推荐回复", "可选语气", "注意边界"].iter().any(|heading| {
        text.contains(&format!("{heading}：")) || text.contains(&format!("{heading}:"))
    })
}

fn web_design_examples_use_meta_length_contract(examples: &[StylePackExample]) -> bool {
    examples.iter().any(|example| {
        example.output.contains("深度档位应完整展开") && !example.output.contains("页面目标：")
    })
}

fn coding_agent_prompt_uses_old_completion_contract(text: &str) -> bool {
    text.contains("短口述也要补齐可执行检查项")
        || text.contains("缺失信息写“未明确”")
        || text.contains("短口述也要做专业化扩写")
        || text.trim()
            == "固定输出标题：目标、背景/问题、修改范围、实现要求、验收标准、测试方式、风险边界。"
}

fn coding_agent_examples_use_old_completion_contract(examples: &[StylePackExample]) -> bool {
    examples.iter().any(|example| {
        example.title.as_deref() == Some("脏口述转工程任务")
            && example.output.contains("密钥")
            && !example.output.contains("具体文件路径待确认")
    })
}

fn style_pack_sort_key(pack: &StylePack) -> (u8, u8) {
    let kind_rank = match pack.kind {
        StylePackKind::Builtin => 0,
        StylePackKind::Imported => 1,
    };
    let pack_rank = match pack.id.as_str() {
        BUILTIN_STYLE_PACK_RAW_ID => 0,
        BUILTIN_STYLE_PACK_LIGHT_ID => 1,
        BUILTIN_STYLE_PACK_STRUCTURED_ID => 2,
        BUILTIN_STYLE_PACK_FORMAL_ID => 3,
        BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID => 4,
        BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID => 5,
        BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID => 6,
        BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID => 7,
        BUILTIN_STYLE_PACK_EXPERT_PRODUCT_PRD_ID => 8,
        BUILTIN_STYLE_PACK_EXPERT_BRAND_OPS_ID => 9,
        BUILTIN_STYLE_PACK_EXPERT_PROJECT_PRODUCER_ID => 10,
        BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID => 11,
        _ => match pack.base_mode {
            PolishMode::Raw => 12,
            PolishMode::Light => 13,
            PolishMode::Structured => 14,
            PolishMode::Formal => 15,
        },
    };
    (kind_rank, pack_rank)
}

fn ensure_at_least_one_style_pack_enabled(packs: &mut [StylePack]) -> bool {
    if packs.iter().any(|pack| pack.enabled) {
        return false;
    }
    if let Some(pack) = packs
        .iter_mut()
        .find(|pack| pack.id == default_active_style_pack_id())
    {
        pack.enabled = true;
        pack.updated_at = Some(Utc::now().to_rfc3339());
        return true;
    }
    if let Some(first) = packs.first_mut() {
        first.enabled = true;
        first.updated_at = Some(Utc::now().to_rfc3339());
        return true;
    }
    false
}

pub fn sync_style_pack_preferences(prefs: &mut UserPreferences, packs: &[StylePack]) -> bool {
    let previous_active_style_pack_id = prefs.active_style_pack_id.clone();
    let previous_default_mode = prefs.default_mode;
    let previous_enabled_modes = prefs.enabled_modes.clone();
    let previous_recent_style_pack_ids = prefs.recent_style_pack_ids.clone();
    let enabled: Vec<&StylePack> = packs.iter().filter(|pack| pack.enabled).collect();
    let active = packs
        .iter()
        .find(|pack| pack.id == prefs.active_style_pack_id && pack.enabled)
        .or_else(|| {
            packs
                .iter()
                .find(|pack| pack.id == builtin_style_pack_id(prefs.default_mode) && pack.enabled)
        })
        .or_else(|| enabled.first().copied());

    let Some(active_pack) = active else {
        return false;
    };

    let mut changed = false;
    if prefs.active_style_pack_id != active_pack.id {
        prefs.active_style_pack_id = active_pack.id.clone();
        changed = true;
    }
    if prefs.default_mode != active_pack.base_mode {
        prefs.default_mode = active_pack.base_mode;
        changed = true;
    }

    let next_enabled_modes = enabled_modes_from_style_packs(packs);
    if prefs.enabled_modes != next_enabled_modes {
        prefs.enabled_modes = next_enabled_modes;
        changed = true;
    }

    if sync_builtin_style_prompt_preferences(prefs, packs) {
        changed = true;
    }
    if sync_scene_recognition_default_revisions(prefs) {
        changed = true;
    }
    prefs
        .recent_style_pack_ids
        .retain(|id| packs.iter().any(|pack| &pack.id == id));
    if prefs.recent_style_pack_ids != previous_recent_style_pack_ids {
        changed = true;
    }

    if changed {
        log::info!(
            "[style-pack] sync_prefs active:{}->{} default_mode:{:?}->{:?} enabled_modes:{:?}->{:?}",
            previous_active_style_pack_id,
            prefs.active_style_pack_id,
            previous_default_mode,
            prefs.default_mode,
            previous_enabled_modes,
            prefs.enabled_modes
        );
    }

    changed
}

fn sync_scene_recognition_default_revisions(prefs: &mut UserPreferences) -> bool {
    let mut changed = false;
    let default_rules = default_scene_recognition_rules();
    for rule in &mut prefs.scene_recognition.rules {
        if rule.id == "builtin.scene.social-reply"
            && rule.style_pack_id == BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID
            && rule.mode == SceneRecognitionRuleMode::Suggest
        {
            rule.mode = SceneRecognitionRuleMode::FollowGlobal;
            changed = true;
        }
        if let Some(default_rule) = default_rules.iter().find(|default_rule| {
            default_rule.id == rule.id && default_rule.style_pack_id == rule.style_pack_id
        }) {
            changed |= append_missing_scene_values(
                &mut rule.trigger_phrases,
                &default_rule.trigger_phrases,
            );
            changed |=
                append_missing_scene_values(&mut rule.app_matchers, &default_rule.app_matchers);
            changed |= append_missing_scene_values(
                &mut rule.exclude_phrases,
                &default_rule.exclude_phrases,
            );
        }
    }
    changed
}

fn append_missing_scene_values(values: &mut Vec<String>, defaults: &[String]) -> bool {
    let mut changed = false;
    for default_value in defaults {
        let trimmed = default_value.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !values.iter().any(|value| value.trim() == trimmed) {
            values.push(trimmed.to_string());
            changed = true;
        }
    }
    changed
}

fn sync_builtin_style_prompt_preferences(prefs: &mut UserPreferences, packs: &[StylePack]) -> bool {
    let mut changed = false;
    let mut saw_builtin = false;
    for mode in [
        PolishMode::Raw,
        PolishMode::Light,
        PolishMode::Structured,
        PolishMode::Formal,
    ] {
        let builtin_id = builtin_style_pack_id(mode);
        let Some(pack) = packs
            .iter()
            .find(|pack| pack.kind == StylePackKind::Builtin && pack.id == builtin_id)
        else {
            continue;
        };
        saw_builtin = true;
        let next_prompt = pack.prompt.clone();
        let current_prompt = prefs.style_system_prompts.for_mode(mode);
        if current_prompt == next_prompt {
            continue;
        }
        match mode {
            PolishMode::Raw => prefs.style_system_prompts.raw = next_prompt,
            PolishMode::Light => prefs.style_system_prompts.light = next_prompt,
            PolishMode::Structured => prefs.style_system_prompts.structured = next_prompt,
            PolishMode::Formal => prefs.style_system_prompts.formal = next_prompt,
        }
        changed = true;
    }

    if saw_builtin && prefs.custom_style_prompts != CustomStylePrompts::default() {
        prefs.custom_style_prompts = CustomStylePrompts::default();
        changed = true;
    }

    changed
}

pub fn enabled_modes_from_style_packs(packs: &[StylePack]) -> Vec<PolishMode> {
    let mut modes = Vec::new();
    for mode in [
        PolishMode::Raw,
        PolishMode::Light,
        PolishMode::Structured,
        PolishMode::Formal,
    ] {
        if packs
            .iter()
            .any(|pack| pack.enabled && pack.base_mode == mode)
        {
            modes.push(mode);
        }
    }
    modes
}

fn builtin_mode_from_style_pack_id(id: &str) -> Option<PolishMode> {
    for mode in [
        PolishMode::Raw,
        PolishMode::Light,
        PolishMode::Structured,
        PolishMode::Formal,
    ] {
        if builtin_style_pack_id(mode) == id {
            return Some(mode);
        }
    }
    None
}

fn merge_style_pack_update(existing: StylePack, incoming: StylePack) -> Result<StylePack> {
    if existing.id != incoming.id {
        return Err(anyhow!("style pack id cannot be changed"));
    }
    let mut updated = existing;
    updated.name = normalize_required_text(&incoming.name, "style pack name")?;
    updated.description = incoming.description.trim().to_string();
    updated.author = normalize_optional_text(incoming.author);
    updated.version = normalize_version(&incoming.version);
    updated.prompt = incoming.prompt;
    updated.app_profile_ids = normalize_tags(&incoming.app_profile_ids);
    updated.tone_instruction = normalize_optional_text(incoming.tone_instruction);
    updated.format_instruction = normalize_optional_text(incoming.format_instruction);
    updated.expert_profile = normalize_expert_profile(incoming.expert_profile);
    updated.examples = normalize_examples(incoming.examples);
    updated.tags = normalize_tags(&incoming.tags);
    updated.recommended_model = normalize_optional_text(incoming.recommended_model);
    updated.compatible_app_version = normalize_optional_text(incoming.compatible_app_version);
    updated.updated_at = Some(Utc::now().to_rfc3339());
    Ok(updated)
}

fn normalize_examples(examples: Vec<StylePackExample>) -> Vec<StylePackExample> {
    examples
        .into_iter()
        .filter_map(|example| {
            let input = example.input.trim().to_string();
            let output = example.output.trim().to_string();
            if input.is_empty() && output.is_empty() {
                return None;
            }
            Some(StylePackExample {
                title: normalize_optional_text(example.title),
                input,
                output,
            })
        })
        .collect()
}

fn normalize_expert_profile(profile: Option<ExpertProfile>) -> Option<ExpertProfile> {
    profile.map(|profile| ExpertProfile {
        kind: profile.kind,
        role_identity: profile.role_identity.trim().to_string(),
        use_cases: normalize_tags(&profile.use_cases),
        user_phrases: normalize_tags(&profile.user_phrases),
        output_goal: profile.output_goal.trim().to_string(),
        output_length_level: normalize_expert_output_length_level(profile.output_length_level),
        voice_personality: profile.voice_personality.trim().to_string(),
        output_structure: normalize_tags(&profile.output_structure),
        guardrails: normalize_tags(&profile.guardrails),
        examples: normalize_examples(profile.examples),
        trigger_suggestions: normalize_tags(&profile.trigger_suggestions),
    })
}

fn normalize_imported_expert_profile(
    profile: Option<ExpertProfile>,
    tags: &[String],
    name: &str,
    id: &str,
) -> Option<ExpertProfile> {
    let normalized = normalize_expert_profile(profile);
    if normalized.is_some() {
        return normalized;
    }
    if should_backfill_expert_profile(tags, name, id) {
        return Some(ExpertProfile {
            kind: ExpertProfileKind::Hybrid,
            ..ExpertProfile::default()
        });
    }
    None
}

fn should_backfill_expert_profile(tags: &[String], name: &str, id: &str) -> bool {
    tags.iter().any(|tag| {
        let lower = tag.to_lowercase();
        tag == "Agent Brief"
            || tag.contains("专家")
            || lower.contains("expert")
            || lower.contains("brief")
    }) || name.contains("专家")
        || name.contains("Brief")
        || id.to_lowercase().contains("expert")
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for tag in tags {
        let trimmed = tag.trim();
        if trimmed.is_empty() || normalized.iter().any(|existing| existing == trimmed) {
            continue;
        }
        normalized.push(trimmed.to_string());
    }
    normalized
}

fn normalize_optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn normalize_required_text(value: &str, field: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("{field} is empty"));
    }
    Ok(trimmed.to_string())
}

fn normalize_version(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "1.0.0".into()
    } else {
        trimmed.to_string()
    }
}

fn unique_imported_style_pack_id(existing: &[StylePack], requested_id: &str) -> String {
    let base = sanitize_style_pack_id(requested_id);
    if !existing.iter().any(|pack| pack.id == base) {
        return base;
    }
    let mut index = 2usize;
    loop {
        let candidate = format!("{base}-{index}");
        if !existing.iter().any(|pack| pack.id == candidate) {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

fn sanitize_style_pack_id(requested_id: &str) -> String {
    let mut output = String::new();
    for ch in requested_id.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            output.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | '.') {
            output.push(ch);
        } else if matches!(ch, ' ' | '/' | '\\') {
            output.push('-');
        }
    }
    let compact = output.trim_matches('-').trim_matches('.').trim_matches('_');
    if compact.is_empty() {
        format!("imported-{}", Uuid::new_v4().simple())
    } else if compact.starts_with("builtin.") {
        format!("imported.{compact}")
    } else {
        compact.to_string()
    }
}

fn read_zip_json_entry<T: for<'de> Deserialize<'de>>(
    archive: &mut zip::ZipArchive<fs::File>,
    entry_name: &str,
) -> Result<T> {
    let text = read_zip_string_entry(archive, entry_name)?;
    serde_json::from_str(&text)
        .with_context(|| format!("decode style pack zip entry failed: {entry_name}"))
}

fn read_zip_string_entry(
    archive: &mut zip::ZipArchive<fs::File>,
    entry_name: &str,
) -> Result<String> {
    let mut file = archive
        .by_name(entry_name)
        .with_context(|| format!("missing style pack zip entry: {entry_name}"))?;
    let mut buffer = String::new();
    file.read_to_string(&mut buffer)
        .with_context(|| format!("read style pack zip entry failed: {entry_name}"))?;
    Ok(buffer)
}

fn extract_style_pack_icon(
    archive: &mut zip::ZipArchive<fs::File>,
    asset_root: &Path,
    pack_id: &str,
    entry_name: &str,
) -> Result<Option<String>> {
    let mut file = archive
        .by_name(entry_name)
        .with_context(|| format!("missing style pack icon entry: {entry_name}"))?;
    let file_name = Path::new(entry_name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("invalid style pack icon file name"))?;
    let target_dir = asset_root.join(pack_id);
    ensure_dir(&target_dir)?;
    let target_path = target_dir.join(file_name);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("read style pack icon failed: {entry_name}"))?;
    fs::write(&target_path, &bytes)
        .with_context(|| format!("write style pack icon failed: {}", target_path.display()))?;
    Ok(Some(target_path.to_string_lossy().to_string()))
}

fn remove_style_pack_assets(asset_root: &Path, pack: &StylePack) {
    if let Some(icon_path) = pack.icon_path.as_deref() {
        let path = Path::new(icon_path);
        let _ = fs::remove_file(path);
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir(parent);
        }
    } else {
        let dir = asset_root.join(&pack.id);
        let _ = fs::remove_dir_all(dir);
    }
}

// ───────────────────────── DictionaryStore ─────────────────────────

pub struct DictionaryStore {
    path: PathBuf,
    lock: Mutex<()>,
    cache: Mutex<Option<Vec<DictionaryEntry>>>,
}

impl DictionaryStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        Ok(Self {
            path: dir.join(VOCAB_FILE),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        })
    }

    pub fn list(&self) -> Result<Vec<DictionaryEntry>> {
        let _guard = self.lock.lock();
        self.read_locked()
    }

    pub fn add(
        &self,
        phrase: String,
        note: Option<String>,
        pronunciation_aliases: Vec<String>,
        wrong_transcripts: Vec<String>,
        app_matchers: Vec<String>,
        priority: TermPriority,
    ) -> Result<DictionaryEntry> {
        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        let entry = DictionaryEntry {
            id: Uuid::new_v4().to_string(),
            phrase,
            note,
            enabled: true,
            hits: 0,
            created_at: Utc::now().to_rfc3339(),
            pronunciation_aliases: clean_dictionary_values(pronunciation_aliases),
            wrong_transcripts: clean_dictionary_values(wrong_transcripts),
            app_matchers: clean_dictionary_values(app_matchers),
            priority,
        };
        entries.insert(0, entry.clone());
        self.write_locked(&entries)?;
        Ok(entry)
    }

    /// 无感原位改字学习与胶囊采纳共用的幂等入词库入口：
    /// - 若目标词条已存在且已被用户手动禁用（`enabled == false`），严格尊重用户意图绝不静默复活；
    /// - 若目标词条已存在且启用，将新的误识词合并进 `wrong_transcripts`；
    /// - 若不存在，则新建带 `"改字自动学习"` 标记的词条并同步镜像至 v2 存储。
    pub fn upsert_learned_term(
        &self,
        phrase: String,
        wrong_transcript: Option<String>,
        scope_app: Option<&str>,
    ) -> Result<DictionaryEntry> {
        let clean_phrase = phrase.trim().to_string();
        if clean_phrase.is_empty() {
            return Err(anyhow!("dictionary phrase cannot be empty"));
        }
        let clean_wrong = wrong_transcript
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case(&clean_phrase));
        let clean_app = scope_app
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        if let Some(existing) = entries
            .iter_mut()
            .find(|e| e.phrase.trim().eq_ignore_ascii_case(&clean_phrase))
        {
            if !existing.enabled {
                return Ok(existing.clone());
            }
            let mut mutated = false;
            if let Some(ref w) = clean_wrong {
                if !existing
                    .wrong_transcripts
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(w))
                {
                    existing.wrong_transcripts.push(w.clone());
                    mutated = true;
                }
            }
            if let Some(ref app) = clean_app {
                if !existing.app_matchers.is_empty()
                    && !existing
                        .app_matchers
                        .iter()
                        .any(|m| m == "*" || m.eq_ignore_ascii_case(app))
                {
                    existing.app_matchers.push(app.clone());
                    mutated = true;
                }
            }
            let out = existing.clone();
            if mutated {
                self.write_locked(&entries)?;
            }
            return Ok(out);
        }

        let wrong_vec = clean_wrong.into_iter().collect::<Vec<_>>();
        let app_vec = clean_app.into_iter().collect::<Vec<_>>();
        let priority = if app_vec.is_empty() {
            TermPriority::Normal
        } else {
            TermPriority::High
        };
        let entry = DictionaryEntry {
            id: Uuid::new_v4().to_string(),
            phrase: clean_phrase,
            note: Some("改字自动学习".into()),
            enabled: true,
            hits: 0,
            created_at: Utc::now().to_rfc3339(),
            pronunciation_aliases: Vec::new(),
            wrong_transcripts: clean_dictionary_values(wrong_vec),
            app_matchers: clean_dictionary_values(app_vec),
            priority,
        };
        entries.insert(0, entry.clone());
        self.write_locked(&entries)?;
        Ok(entry)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        let before = entries.len();
        entries.retain(|e| e.id != id);
        if entries.len() == before {
            return Ok(());
        }
        self.write_locked(&entries)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        let mut found = false;
        for entry in entries.iter_mut() {
            if entry.id == id {
                entry.enabled = enabled;
                found = true;
                break;
            }
        }
        if !found {
            return Err(anyhow!("dictionary entry {} not found", id));
        }
        self.write_locked(&entries)
    }

    /// 扫描一段最终文本，对每个 enabled 词条按出现次数累加 `hits`。
    ///
    /// 匹配是大小写不敏感的子串扫描：「Hello hello HELLO」算 3 次。
    /// 返回本次累加的总命中数，方便调用方记录到 history.dictionary_entry_count。
    pub fn record_hits(&self, text: &str) -> Result<u64> {
        if text.is_empty() {
            return Ok(0);
        }
        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        if entries.is_empty() {
            return Ok(0);
        }
        let haystack = text.to_lowercase();
        let mut total: u64 = 0;
        let mut changed = false;
        for entry in entries.iter_mut() {
            if !entry.enabled {
                continue;
            }
            let needle = entry.phrase.trim().to_lowercase();
            if needle.is_empty() {
                continue;
            }
            let count = count_occurrences(&haystack, &needle);
            if count > 0 {
                entry.hits = entry.hits.saturating_add(count);
                total = total.saturating_add(count);
                changed = true;
            }
        }
        if changed {
            self.write_locked(&entries)?;
        }
        Ok(total)
    }

    fn read_locked(&self) -> Result<Vec<DictionaryEntry>> {
        if let Some(cached) = self.cache.lock().as_ref().cloned() {
            return Ok(cached);
        }
        let entries = read_or_default::<Vec<DictionaryEntry>>(&self.path)?;
        *self.cache.lock() = Some(entries.clone());
        Ok(entries)
    }

    fn write_locked(&self, entries: &[DictionaryEntry]) -> Result<()> {
        let json = serde_json::to_vec_pretty(entries).context("encode vocab failed")?;
        atomic_write(&self.path, &json)?;
        *self.cache.lock() = Some(entries.to_vec());
        mirror_lexicon_to_v2_db_if_default_path(&self.path, entries);
        Ok(())
    }

    pub fn import_batch(&self, incoming: Vec<DictionaryEntry>) -> Result<(usize, usize)> {
        if incoming.is_empty() {
            return Ok((0, 0));
        }
        let _guard = self.lock.lock();
        let mut entries = self.read_locked()?;
        let mut seen: std::collections::HashSet<String> = entries
            .iter()
            .map(|e| e.phrase.trim().to_lowercase())
            .filter(|k| !k.is_empty())
            .collect();
        let mut added = 0usize;
        let mut skipped = 0usize;
        let mut new_items = Vec::new();
        for mut candidate in incoming {
            let trimmed = candidate.phrase.trim().to_string();
            if trimmed.is_empty() {
                skipped += 1;
                continue;
            }
            let key = trimmed.to_lowercase();
            if !seen.insert(key) {
                skipped += 1;
                continue;
            }
            candidate.phrase = trimmed;
            if candidate.id.trim().is_empty() {
                candidate.id = Uuid::new_v4().to_string();
            }
            if candidate.created_at.trim().is_empty() {
                candidate.created_at = Utc::now().to_rfc3339();
            }
            new_items.push(candidate);
            added += 1;
        }
        if added > 0 {
            new_items.extend(entries);
            entries = new_items;
            self.write_locked(&entries)?;
        }
        Ok((added, skipped))
    }
}

// ───────────────────────── Stype v2 SQLite Mirror Facade ─────────────────────────

fn is_default_store_file(path: &Path, expected_file: &str) -> bool {
    data_dir()
        .map(|dir| dir.join(expected_file) == path)
        .unwrap_or(false)
}

pub fn global_stype_db() -> Option<&'static stype_storage::StypeDatabase> {
    static DB: OnceLock<Option<stype_storage::StypeDatabase>> = OnceLock::new();
    DB.get_or_init(|| {
        let dir = data_dir().ok()?;
        let db_path = dir.join(STYPE_V2_DB_FILE);
        let db = match stype_storage::StypeDatabase::open_at(&db_path) {
            Ok(db) => db,
            Err(err) => {
                log::warn!("failed to open stype_v2.db, falling back to JSON-only: {err}");
                return None;
            }
        };
        if let Ok(stats) = db.health_stats() {
            if stats.history_count == 0 {
                let hist_path = dir.join(HISTORY_FILE);
                if let Ok(existing) = read_or_default::<Vec<serde_json::Value>>(&hist_path) {
                    if !existing.is_empty() {
                        let _ = db.sync_history_values(&existing);
                    }
                }
            }
            if stats.lexicon_count == 0 {
                let vocab_path = dir.join(VOCAB_FILE);
                if let Ok(existing) = read_or_default::<Vec<serde_json::Value>>(&vocab_path) {
                    if !existing.is_empty() {
                        let _ = db.sync_lexicon_values(&existing);
                    }
                }
            }
        }
        Some(db)
    })
    .as_ref()
}

fn mirror_history_to_v2_db_if_default_path(path: &Path, sessions: &[DictationSession]) {
    if !is_default_store_file(path, HISTORY_FILE) {
        return;
    }
    if let Some(db) = global_stype_db() {
        if let Ok(values) = sessions
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
        {
            if let Err(err) = db.sync_history_values(&values) {
                log::warn!("failed to mirror history to stype_v2.db: {err}");
            }
        }
    }
}

fn mirror_lexicon_to_v2_db_if_default_path(path: &Path, entries: &[DictionaryEntry]) {
    if !is_default_store_file(path, VOCAB_FILE) {
        return;
    }
    if let Some(db) = global_stype_db() {
        if let Ok(values) = entries
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
        {
            if let Err(err) = db.sync_lexicon_values(&values) {
                log::warn!("failed to mirror lexicon to stype_v2.db: {err}");
            }
        }
    }
}

pub fn save_session_trace(trace: &stype_domain::SessionTraceDag) -> Result<()> {
    if let Some(db) = global_stype_db() {
        db.put_session_trace(trace, DEFAULT_TRACE_KEEP_CAP)?;
    }
    Ok(())
}

pub fn load_session_trace(session_id: &str) -> Result<Option<stype_domain::SessionTraceDag>> {
    let Some(db) = global_stype_db() else {
        return Ok(None);
    };
    db.get_session_trace(session_id)
}

pub fn save_session_audio_wav(session_id: &str, wav_bytes: &[u8], duration_ms: u64) -> Result<()> {
    let path = recording_path_for_session(session_id)?;
    atomic_write(&path, wav_bytes)?;
    if let Some(db) = global_stype_db() {
        let record = stype_storage::AudioRecordingRecord {
            session_id: session_id.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
            wav_filename: format!("{session_id}.wav"),
            duration_ms,
            sample_rate: stype_audio::SAMPLE_RATE_16K,
            size_bytes: wav_bytes.len() as u64,
        };
        let _ = db.register_audio_recording(&record);
        let cutoff_ms = Utc::now().timestamp_millis()
            - (DEFAULT_AUDIO_VAULT_MAX_HOURS as i64).saturating_mul(3_600_000);
        if let Ok(stale_files) =
            db.drain_stale_audio_recordings(cutoff_ms, DEFAULT_AUDIO_VAULT_MAX_KEEP)
        {
            if let Ok(root) = recordings_root() {
                for file in stale_files {
                    if let Some(name) = Path::new(&file).file_name().and_then(|n| n.to_str()) {
                        if name != format!("{session_id}.wav") {
                            let _ = fs::remove_file(root.join(name));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn has_session_audio_recording(session_id: &str) -> bool {
    recording_path_for_session(session_id)
        .map(|p| p.is_file())
        .unwrap_or(false)
}

pub fn read_session_audio_wav(session_id: &str) -> Result<Option<Vec<u8>>> {
    let path = recording_path_for_session(session_id)?;
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(fs::read(&path)?))
}

pub fn get_v2_storage_health() -> Option<stype_storage::StorageHealthStats> {
    global_stype_db().and_then(|db| db.health_stats().ok())
}

pub fn force_sync_v2_storage(
    history: &HistoryStore,
    vocab: &DictionaryStore,
) -> Option<stype_storage::StorageHealthStats> {
    let db = global_stype_db()?;
    if let Ok(sessions) = history.list() {
        if let Ok(values) = sessions
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
        {
            let _ = db.sync_history_values(&values);
        }
    }
    if let Ok(entries) = vocab.list() {
        if let Ok(values) = entries
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
        {
            let _ = db.sync_lexicon_values(&values);
        }
    }
    db.health_stats().ok()
}

/// 在自动更新替换二进制或退出重启前，将内存历史/词库同步进 SQLite 并执行 WAL TRUNCATE 检查点。
pub fn flush_and_checkpoint_for_shutdown(history: &HistoryStore, vocab: &DictionaryStore) {
    let _ = force_sync_v2_storage(history, vocab);
    if let Some(db) = global_stype_db() {
        if let Err(err) = db.checkpoint_wal_truncate() {
            log::warn!("[storage] WAL checkpoint before update/restart failed: {err:#}");
        }
    }
}

pub fn get_audio_vault_summary() -> crate::types::AudioVaultSummary {
    let mut recording_count = 0usize;
    let mut total_bytes = 0u64;
    if let Ok(root) = recordings_root() {
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("wav") {
                    if let Ok(meta) = entry.metadata() {
                        recording_count += 1;
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                }
            }
        }
    }
    crate::types::AudioVaultSummary {
        recording_count,
        total_bytes,
        retention_hours: DEFAULT_AUDIO_VAULT_MAX_HOURS,
    }
}

pub fn clear_audio_vault_recordings() -> Result<usize> {
    let mut removed = 0usize;
    if let Ok(root) = recordings_root() {
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("wav")
                    && fs::remove_file(&path).is_ok()
                {
                    removed += 1;
                }
            }
        }
    }
    if let Some(db) = global_stype_db() {
        let _ = db.drain_stale_audio_recordings(i64::MAX, 0);
    }
    Ok(removed)
}

/// 统计 `needle` 在 `haystack` 中的非重叠出现次数。两侧调用前都应已转小写。
fn count_occurrences(haystack: &str, needle: &str) -> u64 {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let mut count: u64 = 0;
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        count = count.saturating_add(1);
        start = start + pos + needle.len();
        if start >= haystack.len() {
            break;
        }
    }
    count
}

fn clean_dictionary_values(values: Vec<String>) -> Vec<String> {
    let mut cleaned = Vec::new();
    for value in values {
        let value = value.trim();
        if value.is_empty() || cleaned.iter().any(|item| item == value) {
            continue;
        }
        cleaned.push(value.to_string());
    }
    cleaned
}

pub fn list_vocab_presets() -> Result<VocabPresetStore> {
    let dir = data_dir()?;
    ensure_dir(&dir)?;
    read_or_default::<VocabPresetStore>(&dir.join(VOCAB_PRESETS_FILE))
}

pub fn save_vocab_presets(store: &VocabPresetStore) -> Result<()> {
    let dir = data_dir()?;
    ensure_dir(&dir)?;
    let path = dir.join(VOCAB_PRESETS_FILE);
    let json = serde_json::to_vec_pretty(store).context("encode vocab presets failed")?;
    atomic_write(&path, &json)
}

// ───────────────────────── CorrectionRuleStore ─────────────────────────

pub struct CorrectionRuleStore {
    path: PathBuf,
    lock: Mutex<()>,
    cache: Mutex<Option<Vec<CorrectionRule>>>,
}

impl CorrectionRuleStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        Ok(Self {
            path: dir.join(CORRECTION_RULES_FILE),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        })
    }

    pub fn list(&self) -> Result<Vec<CorrectionRule>> {
        let _guard = self.lock.lock();
        self.read_locked()
    }

    pub fn add(&self, pattern: String, replacement: String) -> Result<CorrectionRule> {
        let pattern = pattern.trim().to_string();
        let replacement = replacement.trim().to_string();
        validate_correction_rule_syntax(&pattern, &replacement)?;
        let _guard = self.lock.lock();
        let mut rules = self.read_locked()?;
        let rule = CorrectionRule {
            id: Uuid::new_v4().to_string(),
            pattern,
            replacement,
            enabled: true,
            created_at: Utc::now().to_rfc3339(),
        };
        rules.insert(0, rule.clone());
        self.write_locked(&rules)?;
        Ok(rule)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock();
        let mut rules = self.read_locked()?;
        let before = rules.len();
        rules.retain(|r| r.id != id);
        if rules.len() == before {
            return Ok(());
        }
        self.write_locked(&rules)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let _guard = self.lock.lock();
        let mut rules = self.read_locked()?;
        let mut found = false;
        for rule in rules.iter_mut() {
            if rule.id == id {
                rule.enabled = enabled;
                found = true;
                break;
            }
        }
        if !found {
            return Err(anyhow!("correction rule {} not found", id));
        }
        self.write_locked(&rules)
    }

    fn read_locked(&self) -> Result<Vec<CorrectionRule>> {
        if let Some(cached) = self.cache.lock().as_ref().cloned() {
            return Ok(cached);
        }
        let rules = read_or_default::<Vec<CorrectionRule>>(&self.path)?;
        *self.cache.lock() = Some(rules.clone());
        Ok(rules)
    }

    fn write_locked(&self, rules: &[CorrectionRule]) -> Result<()> {
        let json = serde_json::to_vec_pretty(rules).context("encode correction rules failed")?;
        atomic_write(&self.path, &json)?;
        *self.cache.lock() = Some(rules.to_vec());
        Ok(())
    }
}

fn validate_correction_rule_syntax(pattern: &str, replacement: &str) -> Result<()> {
    if pattern.is_empty() {
        return Err(anyhow!("correction rule pattern is empty"));
    }
    let pattern_token_count = pattern.matches(CORRECTION_NUM_TOKEN).count();
    if pattern_token_count > 1 {
        return Err(anyhow!("unsupported correction rule syntax"));
    }
    if replacement.contains(CORRECTION_NUM_TOKEN) && pattern_token_count == 0 {
        return Err(anyhow!("unsupported correction rule syntax"));
    }
    if pattern_token_count == 1 {
        let Some((prefix, suffix)) = pattern.split_once(CORRECTION_NUM_TOKEN) else {
            return Err(anyhow!("unsupported correction rule syntax"));
        };
        if prefix.is_empty() && suffix.is_empty() {
            return Err(anyhow!("unsupported correction rule syntax"));
        }
    }
    Ok(())
}

// ───────────────────────── SnippetStore ─────────────────────────

pub struct SnippetStore {
    path: PathBuf,
    lock: Mutex<()>,
    cache: Mutex<Option<Vec<Snippet>>>,
}

impl SnippetStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        Ok(Self {
            path: dir.join(SNIPPETS_FILE),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        })
    }

    pub fn list(&self) -> Result<Vec<Snippet>> {
        let _guard = self.lock.lock();
        self.read_locked()
    }

    pub fn get(&self, id: &str) -> Result<Snippet> {
        let id = id.trim();
        if id.is_empty() {
            return Err(anyhow!("snippet id is empty"));
        }
        let _guard = self.lock.lock();
        self.read_locked()?
            .into_iter()
            .find(|snippet| snippet.id == id)
            .ok_or_else(|| anyhow!("snippet {} not found", id))
    }

    pub fn create(
        &self,
        name: String,
        trigger_phrases: Vec<String>,
        body: String,
        app_matchers: Vec<String>,
        requires_confirmation: bool,
    ) -> Result<Snippet> {
        let _guard = self.lock.lock();
        let mut snippets = self.read_locked()?;
        let now = Utc::now().to_rfc3339();
        let snippet = normalize_snippet(Snippet {
            id: Uuid::new_v4().to_string(),
            name,
            trigger_phrases,
            body,
            app_matchers,
            enabled: true,
            requires_confirmation,
            created_at: now.clone(),
            updated_at: now,
        })?;
        snippets.insert(0, snippet.clone());
        self.write_locked(&snippets)?;
        Ok(snippet)
    }

    pub fn save(&self, snippet: Snippet) -> Result<Snippet> {
        let _guard = self.lock.lock();
        let mut snippets = self.read_locked()?;
        let id = snippet.id.trim().to_string();
        if id.is_empty() {
            return Err(anyhow!("snippet id is empty"));
        }
        let Some(index) = snippets.iter().position(|item| item.id == id) else {
            return Err(anyhow!("snippet {} not found", id));
        };
        let previous_created_at = snippets[index].created_at.clone();
        let mut normalized = normalize_snippet(snippet)?;
        normalized.id = id;
        normalized.created_at = if normalized.created_at.trim().is_empty() {
            previous_created_at
        } else {
            normalized.created_at
        };
        normalized.updated_at = Utc::now().to_rfc3339();
        snippets[index] = normalized.clone();
        self.write_locked(&snippets)?;
        Ok(normalized)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock();
        let mut snippets = self.read_locked()?;
        let before = snippets.len();
        snippets.retain(|snippet| snippet.id != id);
        if snippets.len() == before {
            return Ok(());
        }
        self.write_locked(&snippets)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Snippet> {
        let _guard = self.lock.lock();
        let mut snippets = self.read_locked()?;
        let Some(snippet) = snippets.iter_mut().find(|item| item.id == id) else {
            return Err(anyhow!("snippet {} not found", id));
        };
        snippet.enabled = enabled;
        snippet.updated_at = Utc::now().to_rfc3339();
        let updated = snippet.clone();
        self.write_locked(&snippets)?;
        Ok(updated)
    }

    pub fn match_trigger(
        &self,
        input: &str,
        front_app: Option<&str>,
    ) -> Result<Option<SnippetMatch>> {
        let _guard = self.lock.lock();
        let input_text = normalize_match_text(input);
        if input_text.is_empty() {
            return Ok(None);
        }
        let front_app_text = front_app
            .map(normalize_match_text)
            .filter(|value| !value.is_empty());
        let snippets = self.read_locked()?;
        let mut best: Option<(Snippet, String, usize)> = None;
        for snippet in snippets {
            if !snippet.enabled || !snippet_app_matches(&snippet, front_app_text.as_deref()) {
                continue;
            }
            for trigger in &snippet.trigger_phrases {
                let trigger_text = normalize_match_text(trigger);
                if trigger_text.is_empty() || !input_text.contains(&trigger_text) {
                    continue;
                }
                let score = trigger_text.chars().count();
                if best
                    .as_ref()
                    .map(|(_, _, best_score)| score > *best_score)
                    .unwrap_or(true)
                {
                    best = Some((snippet.clone(), trigger.trim().to_string(), score));
                }
            }
        }
        Ok(best.map(|(snippet, trigger_phrase, _)| SnippetMatch {
            requires_confirmation: snippet_requires_confirmation(&snippet, &trigger_phrase),
            snippet,
            trigger_phrase,
        }))
    }

    fn read_locked(&self) -> Result<Vec<Snippet>> {
        if let Some(cached) = self.cache.lock().as_ref().cloned() {
            return Ok(cached);
        }
        if !self.path.exists() {
            let snippets = default_programming_snippets();
            self.write_locked(&snippets)?;
            return Ok(snippets);
        }
        let snippets = read_or_default::<Vec<Snippet>>(&self.path)?;
        *self.cache.lock() = Some(snippets.clone());
        Ok(snippets)
    }

    fn write_locked(&self, snippets: &[Snippet]) -> Result<()> {
        let json = serde_json::to_vec_pretty(snippets).context("encode snippets failed")?;
        atomic_write(&self.path, &json)?;
        *self.cache.lock() = Some(snippets.to_vec());
        Ok(())
    }
}

fn default_programming_snippets() -> Vec<Snippet> {
    let now = Utc::now().to_rfc3339();
    default_programming_snippet_specs()
        .into_iter()
        .map(|spec| Snippet {
            id: spec.id.into(),
            name: spec.name.into(),
            trigger_phrases: spec
                .triggers
                .iter()
                .map(|trigger| (*trigger).to_string())
                .collect(),
            body: spec.body.into(),
            app_matchers: Vec::new(),
            enabled: true,
            requires_confirmation: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .collect()
}

struct DefaultSnippetSpec {
    id: &'static str,
    name: &'static str,
    triggers: &'static [&'static str],
    body: &'static str,
}

fn default_programming_snippet_specs() -> Vec<DefaultSnippetSpec> {
    vec![
        DefaultSnippetSpec {
            id: "builtin.agent.goal-autonomous",
            name: "Goal 模式自主推进",
            triggers: &[
                "goal模式自主进行",
                "进入goal模式",
                "自主推进",
                "自主推荐",
                "不要mvp",
                "产品级结果",
            ],
            body: "请进入 goal 模式推进这个任务。先用最少必要上下文确认目标、约束和成功标准；如果有歧义，先暴露假设和风险，再做保守决策。执行时请自主拆解、自主实现、自主验证和审查，不要只给 MVP 或方案草案。交付必须达到产品级可用：包含真实代码/配置/文档落盘、必要备份或回滚边界、测试或 smoke 结果、未完成事项和风险说明。过程中避免无关重构，只改为达成目标必须修改的部分。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.docs-handoff",
            name: "文档更新与 Handoff",
            triggers: &["上下文快满了", "写handoff", "同步文档", "文档更新", "压缩上下文", "交接文档"],
            body: "请把当前项目进度整理成可接手的文档更新。先审查本轮实际改动、运行状态、配置、测试结果和未完成事项；同步到项目现有架构/进度/交接文档，不覆盖团队既有英文规范，必要时新增中文文档。文档要写清楚：已完成、真实文件路径、如何验证、如何回滚、风险边界、下一步建议。最后输出一份 handoff，让我压缩上下文后回来能无痛继续。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.project-review-roadmap",
            name: "项目审查与路线图",
            triggers: &["项目审查", "审查项目进度", "给出路线图", "对齐prd", "下一步怎么优化"],
            body: "请审查这个项目当前状态，并给出清晰路线图。先读取 PRD、README、架构文档、最近 handoff、运行脚本和关键代码，不要只凭猜测判断。请对齐产品原始意图，列出已完成、缺口、阻塞风险、技术债和用户体验问题；再按 P0/P1/P2 给出下一步优化顺序。每个建议都要说明价值、改动范围、验证方式和回滚边界。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.bug-diagnosis-fix",
            name: "Bug 排查与修复",
            triggers: &["帮我排查bug", "为什么不工作", "定位问题", "修复问题", "哪里坏了"],
            body: "请按工程排障方式处理这个问题。先复现或从日志、配置、运行态、最近改动中定位证据，不要直接猜根因。把可能原因分层：输入/配置、状态机、网络或 provider、权限、缓存、UI 展示。找到最小可修复点后再改代码，避免顺手重构。修复后补一条能证明问题不再发生的测试或 smoke，并说明根因、改了哪些文件、验证结果和残余风险。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.feature-implementation",
            name: "功能工程级实现",
            triggers: &["实现这个功能", "加一个功能", "做成完整版本", "工程级实现", "不是mvp"],
            body: "请把这个功能做成工程级可用版本。先读现有导出项、调用者、共享工具和相邻实现，遵循项目惯例，不新增没必要的抽象。实现时覆盖真实用户流程、空态、错误态、权限或配置边界；只修改为达成目标必须修改的文件。完成后运行相关测试、类型检查或 smoke，必要时更新文档，并明确说明哪些地方已经验证、哪些还需要真人验证。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.test-release-gate",
            name: "测试验证与发布前检查",
            triggers: &["帮我验证一下", "跑一遍测试", "发布前检查", "smoke测试", "验收一下"],
            body: "请做一轮发布前验证。先列出本次改动影响的关键链路，再选择最小但足够的测试组合：单元测试、脚本检查、构建、真实 app 或页面 smoke。验证时记录命令、结果、关键 hash/版本/进程路径和失败日志；不要把未跑的测试说成通过。若发现问题，先分级 P0/P1/P2，再给出修复建议。最后输出可发布结论和仍需人工确认的边界。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.arch-risk-review",
            name: "架构冲突与方案评审",
            triggers: &["审查方案", "架构冲突", "圆桌评审", "深入审查方案", "有没有漏洞"],
            body: "请先做方案级审查，不要急着写代码。围绕目标、现有架构、用户核心需求、数据流、配置链路、性能、准确性和回滚能力检查冲突。明确列出支持理由、反对理由、替代方案和取舍；如果代码库存在两种冲突模式，请选择一种并标记另一种，不要混合。最后给出可落地执行方案、验收标准、风险控制和分阶段实施顺序。",
        },
        DefaultSnippetSpec {
            id: "builtin.agent.safe-config-sync",
            name: "安全配置与多机同步",
            triggers: &["同步配置", "改配置前先审查", "多机同步", "清掉旧版本", "方便回滚"],
            body: "请安全处理这次配置或多机同步。先确认 source/target、当前版本、运行进程、配置文件路径和备份位置，不要直接覆盖。执行前做可回滚备份；同步时只改必要字段，保留用户本地差异和密钥安全边界；清理旧版本要列出依据。完成后做 smoke：版本/hash、关键配置值、运行路径、功能是否生效。最后写清回滚命令或备份路径。",
        },
    ]
}

fn normalize_snippet(mut snippet: Snippet) -> Result<Snippet> {
    snippet.name = snippet.name.trim().to_string();
    snippet.body = snippet.body.trim().to_string();
    snippet.trigger_phrases = clean_dictionary_values(snippet.trigger_phrases);
    snippet.app_matchers = clean_dictionary_values(snippet.app_matchers);
    if snippet.name.is_empty() {
        return Err(anyhow!("snippet name is empty"));
    }
    if snippet.body.is_empty() {
        return Err(anyhow!("snippet body is empty"));
    }
    Ok(snippet)
}

fn normalize_match_text(value: &str) -> String {
    value.trim().to_lowercase()
}

fn snippet_app_matches(snippet: &Snippet, front_app: Option<&str>) -> bool {
    if snippet.app_matchers.is_empty() {
        return true;
    }
    if snippet
        .app_matchers
        .iter()
        .any(|matcher| is_global_app_matcher(&normalize_match_text(matcher)))
    {
        return true;
    }
    let Some(front_app) = front_app else {
        return false;
    };
    snippet.app_matchers.iter().any(|matcher| {
        let matcher = normalize_match_text(matcher);
        !matcher.is_empty() && (front_app.contains(&matcher) || matcher.contains(front_app))
    })
}

fn is_global_app_matcher(value: &str) -> bool {
    matches!(value, "*" | "global" | "all" | "全局")
}

fn snippet_requires_confirmation(snippet: &Snippet, trigger_phrase: &str) -> bool {
    snippet.requires_confirmation
        || snippet.body.chars().count() > 600
        || trigger_phrase.trim().chars().count() <= 2
}

// ───────────────────────── StyleMemoryStore ─────────────────────────

pub struct StyleMemoryStore {
    path: PathBuf,
    lock: Mutex<()>,
    cache: Mutex<Option<StyleMemoryProfile>>,
}

impl StyleMemoryStore {
    pub fn new() -> Result<Self> {
        let dir = data_dir()?;
        ensure_dir(&dir)?;
        Ok(Self {
            path: dir.join(STYLE_MEMORY_FILE),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        })
    }

    pub fn get(&self) -> Result<StyleMemoryProfile> {
        let _guard = self.lock.lock();
        self.read_locked()
    }

    pub fn save(&self, profile: StyleMemoryProfile) -> Result<StyleMemoryProfile> {
        let _guard = self.lock.lock();
        let mut normalized = normalize_style_memory_profile(profile);
        normalized.updated_at = Utc::now().to_rfc3339();
        self.write_locked(&normalized)?;
        Ok(normalized)
    }

    pub fn clear(&self) -> Result<StyleMemoryProfile> {
        let _guard = self.lock.lock();
        let profile = StyleMemoryProfile {
            updated_at: Utc::now().to_rfc3339(),
            ..StyleMemoryProfile::default()
        };
        self.write_locked(&profile)?;
        Ok(profile)
    }

    fn read_locked(&self) -> Result<StyleMemoryProfile> {
        if let Some(cached) = self.cache.lock().as_ref().cloned() {
            return Ok(cached);
        }
        let profile =
            read_or_default::<StyleMemoryProfile>(&self.path).map(normalize_style_memory_profile)?;
        *self.cache.lock() = Some(profile.clone());
        Ok(profile)
    }

    fn write_locked(&self, profile: &StyleMemoryProfile) -> Result<()> {
        let json = serde_json::to_vec_pretty(profile).context("encode style memory failed")?;
        atomic_write(&self.path, &json)?;
        *self.cache.lock() = Some(profile.clone());
        Ok(())
    }
}

fn normalize_style_memory_profile(mut profile: StyleMemoryProfile) -> StyleMemoryProfile {
    profile.global_summary = trim_chars(&profile.global_summary, 900);
    profile.app_summaries = normalize_style_memory_scoped_summaries(profile.app_summaries);
    profile.style_pack_summaries =
        normalize_style_memory_scoped_summaries(profile.style_pack_summaries);
    profile.blocked_expressions = profile
        .blocked_expressions
        .into_iter()
        .map(|value| trim_chars(&value, 60))
        .filter(|value| !value.is_empty())
        .fold(Vec::<String>::new(), |mut acc, value| {
            if !acc.iter().any(|item| item.eq_ignore_ascii_case(&value)) {
                acc.push(value);
            }
            acc
        });
    profile
}

fn normalize_style_memory_scoped_summaries(
    summaries: Vec<StyleMemoryScopedSummary>,
) -> Vec<StyleMemoryScopedSummary> {
    summaries
        .into_iter()
        .filter_map(|mut item| {
            item.id = trim_chars(&item.id, 120);
            item.label = trim_chars(&item.label, 120);
            item.summary = trim_chars(&item.summary, 500);
            if item.summary.is_empty() || (item.id.is_empty() && item.label.is_empty()) {
                None
            } else {
                Some(item)
            }
        })
        .take(20)
        .collect()
}

fn trim_chars(value: &str, max_chars: usize) -> String {
    let trimmed = value.trim();
    trimmed.chars().take(max_chars).collect()
}

// ───────────────────────── CredentialsVault ─────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialAccount {
    VolcengineAppKey,
    VolcengineAccessKey,
    VolcengineResourceId,
    ArkApiKey,
    AssistantApiKey,
    ArkModelId,
    ArkEndpoint,
    /// Active ASR provider's API key (used by Whisper-compatible providers).
    AsrApiKey,
    /// Active ASR provider's base URL.
    AsrEndpoint,
    /// Active ASR provider's model name.
    AsrModel,
    /// Active ASR provider's optional hotword vocabulary ID.
    AsrVocabularyId,
}

impl CredentialAccount {
    /// Account names match the Swift `CredentialAccount` constants exactly so
    /// existing Keychain entries written by the macOS Swift app remain
    /// readable after upgrade.
    pub fn keyring_account(&self) -> &'static str {
        match self {
            CredentialAccount::VolcengineAppKey => "volcengine.app_key",
            CredentialAccount::VolcengineAccessKey => "volcengine.access_key",
            CredentialAccount::VolcengineResourceId => "volcengine.resource_id",
            CredentialAccount::ArkApiKey => "ark.api_key",
            CredentialAccount::AssistantApiKey => "assistant.api_key",
            CredentialAccount::ArkModelId => "ark.model_id",
            CredentialAccount::ArkEndpoint => "ark.endpoint",
            CredentialAccount::AsrApiKey => "asr.api_key",
            CredentialAccount::AsrEndpoint => "asr.endpoint",
            CredentialAccount::AsrModel => "asr.model",
            CredentialAccount::AsrVocabularyId => "asr.vocabulary_id",
        }
    }

    pub fn all() -> &'static [CredentialAccount] {
        &[
            CredentialAccount::VolcengineAppKey,
            CredentialAccount::VolcengineAccessKey,
            CredentialAccount::VolcengineResourceId,
            CredentialAccount::ArkApiKey,
            CredentialAccount::AssistantApiKey,
            CredentialAccount::ArkModelId,
            CredentialAccount::ArkEndpoint,
            CredentialAccount::AsrApiKey,
            CredentialAccount::AsrEndpoint,
            CredentialAccount::AsrModel,
            CredentialAccount::AsrVocabularyId,
        ]
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialsSnapshot {
    pub volcengine_app_key: Option<String>,
    pub volcengine_access_key: Option<String>,
    pub volcengine_resource_id: Option<String>,
    pub asr_api_key: Option<String>,
    pub asr_endpoint: Option<String>,
    pub asr_model: Option<String>,
    pub ark_api_key: Option<String>,
    pub ark_model_id: Option<String>,
    pub ark_endpoint: Option<String>,
}

/// 凭据存储——系统凭据库；旧 JSON 文件只作为迁移来源。
pub struct CredentialsVault;

impl CredentialsVault {
    /// 系统凭据库 service name；macOS 下对应 Keychain service。
    pub const SERVICE_NAME: &'static str = "com.openless.app";

    /// 进程启动后后台预热系统凭据库缓存，使首次按键听写直接命中内存态（0ms Keychain IPC）。
    pub fn warm_cache() {
        let _guard = credentials_lock().lock();
        let _ = load_credentials();
    }

    pub fn get(account: CredentialAccount) -> Result<Option<String>> {
        let _guard = credentials_lock().lock();
        Ok(lookup_account(&load_credentials(), account))
    }

    pub fn set(account: CredentialAccount, value: &str) -> Result<()> {
        let _guard = credentials_lock().lock();
        let mut root = load_credentials_for_update()?;
        let v = if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
        write_account(&mut root, account, v);
        save_credentials(&root)
    }

    pub fn remove(account: CredentialAccount) -> Result<()> {
        let _guard = credentials_lock().lock();
        let mut root = load_credentials_for_update()?;
        write_account(&mut root, account, None);
        save_credentials(&root)
    }

    pub fn get_active_asr() -> String {
        let _guard = credentials_lock().lock();
        load_credentials().active.asr
    }

    pub fn set_active_asr_provider(id: &str) -> Result<()> {
        let _guard = credentials_lock().lock();
        let mut root = load_credentials_for_update()?;
        root.active.asr = id.to_string();
        if id == "morewater" {
            let entry = root.providers.asr.entry(id.to_string()).or_default();
            if entry.baseURL.as_deref().unwrap_or("").trim().is_empty() {
                entry.baseURL = Some("wss://api.morewater.vip/asr/v3/sauc/bigmodel".into());
            }
            if entry.resourceId.as_deref().unwrap_or("").trim().is_empty() {
                entry.resourceId = Some("volc.seedasr.sauc.duration".into());
            }
        }
        save_credentials(&root)
    }

    pub fn set_active_llm_provider(id: &str) -> Result<()> {
        let _guard = credentials_lock().lock();
        let mut root = load_credentials_for_update()?;
        root.active.llm = id.to_string();
        save_credentials(&root)
    }

    pub fn get_active_llm() -> String {
        let _guard = credentials_lock().lock();
        load_credentials().active.llm
    }

    pub fn snapshot() -> CredentialsSnapshot {
        let _guard = credentials_lock().lock();
        let root = load_credentials();
        CredentialsSnapshot {
            volcengine_app_key: lookup_account(&root, CredentialAccount::VolcengineAppKey),
            volcengine_access_key: lookup_account(&root, CredentialAccount::VolcengineAccessKey),
            volcengine_resource_id: lookup_account(&root, CredentialAccount::VolcengineResourceId),
            asr_api_key: lookup_account(&root, CredentialAccount::AsrApiKey),
            asr_endpoint: lookup_account(&root, CredentialAccount::AsrEndpoint),
            asr_model: lookup_account(&root, CredentialAccount::AsrModel),
            ark_api_key: lookup_account(&root, CredentialAccount::ArkApiKey),
            ark_model_id: lookup_account(&root, CredentialAccount::ArkModelId),
            ark_endpoint: lookup_account(&root, CredentialAccount::ArkEndpoint),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        add_asr_duration_ms, add_llm_usage, chunk_json_payload, duration_ms_to_seconds,
        list_vocab_presets, migrate_style_packs_from_preferences,
        normalize_imported_expert_profile, save_vocab_presets, sync_style_pack_preferences,
        usage_summary_from_totals, validate_correction_rule_syntax, StylePackArchiveManifest,
        UsageTotals, KEYRING_CHUNK_MAX_UTF16_UNITS,
    };
    use crate::types::{
        builtin_style_pack_for_mode, builtin_style_packs, CustomStylePrompts, DictationSession,
        ExpertProfileKind, InsertStatus, PolishMode, SceneRecognitionRule,
        SceneRecognitionRuleMode, StyleMemoryProfile, StyleMemoryScopedSummary, StylePackExample,
        StylePackKind, VocabPreset, VocabPresetStore,
    };
    use parking_lot::Mutex;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn credential_payload_chunks_stay_under_windows_blob_limit() {
        let payload = format!(
            "{}{}{}",
            "a".repeat(KEYRING_CHUNK_MAX_UTF16_UNITS + 25),
            "😀".repeat(20),
            "b".repeat(KEYRING_CHUNK_MAX_UTF16_UNITS + 25)
        );
        let chunks = chunk_json_payload(&payload);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), payload);
        assert!(chunks
            .iter()
            .all(|chunk| chunk.encode_utf16().count() <= KEYRING_CHUNK_MAX_UTF16_UNITS));
    }

    #[test]
    fn vocab_presets_roundtrip_json_file() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("create temp dir");
        // Linux path helper uses XDG_DATA_HOME first.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &tmp);
        }
        let store = VocabPresetStore {
            custom: vec![VocabPreset {
                id: "test".into(),
                name: "测试".into(),
                phrases: vec!["PR".into(), "CI".into()],
            }],
            overrides: vec![],
            disabled_builtin_preset_ids: vec!["chef".into()],
        };
        save_vocab_presets(&store).expect("save presets");
        let loaded = list_vocab_presets().expect("list presets");
        assert_eq!(loaded.custom.len(), 1);
        assert_eq!(loaded.custom[0].id, "test");
        assert_eq!(
            loaded.custom[0].phrases,
            vec!["PR".to_string(), "CI".to_string()]
        );
        assert_eq!(loaded.disabled_builtin_preset_ids, vec!["chef".to_string()]);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn correction_rule_syntax_rejects_silent_noops() {
        assert!(validate_correction_rule_syntax("{num}粒", "{num}例").is_ok());
        assert!(validate_correction_rule_syntax("几粒", "几例").is_ok());
        assert!(validate_correction_rule_syntax("", "几例").is_err());
        assert!(validate_correction_rule_syntax("{num}", "{num}例").is_err());
        assert!(validate_correction_rule_syntax("{num}到{num}粒", "{num}例").is_err());
        assert!(validate_correction_rule_syntax("几粒", "{num}例").is_err());
    }

    #[test]
    fn sync_style_pack_preferences_uses_builtin_store_prompts_as_source_of_truth() {
        let mut prefs = crate::types::UserPreferences {
            style_system_prompts: crate::types::StyleSystemPrompts {
                raw: "stale raw".into(),
                light: "stale light".into(),
                structured: "stale structured".into(),
                formal: "stale formal".into(),
            },
            custom_style_prompts: CustomStylePrompts {
                raw: String::new(),
                light: "legacy extra instruction".into(),
                structured: String::new(),
                formal: String::new(),
            },
            ..Default::default()
        };
        let mut packs = builtin_style_packs();
        let light = packs
            .iter_mut()
            .find(|pack| pack.id == "builtin.light")
            .expect("builtin light pack");
        light.prompt = "fresh light prompt from store".into();

        assert!(sync_style_pack_preferences(&mut prefs, &packs));
        assert_eq!(prefs.style_system_prompts.raw, packs[0].prompt);
        assert_eq!(
            prefs.style_system_prompts.light,
            "fresh light prompt from store"
        );
        assert_eq!(prefs.style_system_prompts.structured, packs[2].prompt);
        assert_eq!(prefs.style_system_prompts.formal, packs[3].prompt);
        assert_eq!(prefs.custom_style_prompts, CustomStylePrompts::default());
    }

    #[test]
    fn sync_style_pack_preferences_ignores_expert_packs_for_legacy_mode_prompts() {
        let mut prefs = crate::types::UserPreferences {
            style_system_prompts: crate::types::StyleSystemPrompts {
                structured: "stale structured".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut packs = builtin_style_packs();
        let expert = packs
            .iter()
            .find(|pack| pack.id == "builtin.expert.coding_agent")
            .expect("expert coding pack")
            .clone();
        let structured = builtin_style_pack_for_mode(PolishMode::Structured);
        packs.retain(|pack| pack.id != expert.id && pack.id != structured.id);
        packs.insert(0, expert);
        packs.push(structured.clone());

        assert!(sync_style_pack_preferences(&mut prefs, &packs));
        assert_eq!(prefs.style_system_prompts.structured, structured.prompt);
    }

    #[test]
    fn sync_style_pack_preferences_upgrades_social_reply_rule_to_follow_global() {
        let mut prefs = crate::types::UserPreferences::default();
        let social_rule = prefs
            .scene_recognition
            .rules
            .iter_mut()
            .find(|rule| rule.id == "builtin.scene.social-reply")
            .expect("social reply scene rule should exist");
        social_rule.mode = SceneRecognitionRuleMode::Suggest;

        assert!(sync_style_pack_preferences(
            &mut prefs,
            &builtin_style_packs()
        ));

        let social_rule = prefs
            .scene_recognition
            .rules
            .iter()
            .find(|rule| rule.id == "builtin.scene.social-reply")
            .expect("social reply scene rule should exist");
        assert_eq!(social_rule.mode, SceneRecognitionRuleMode::FollowGlobal);
    }

    #[test]
    fn sync_style_pack_preferences_adds_new_builtin_scene_triggers() {
        let mut prefs = crate::types::UserPreferences::default();
        let coding_rule = prefs
            .scene_recognition
            .rules
            .iter_mut()
            .find(|rule| rule.id == "builtin.scene.coding-agent")
            .expect("coding scene rule should exist");
        coding_rule
            .trigger_phrases
            .retain(|phrase| phrase != "架构");
        coding_rule
            .trigger_phrases
            .retain(|phrase| phrase != "逻辑架构");

        assert!(sync_style_pack_preferences(
            &mut prefs,
            &builtin_style_packs()
        ));

        let coding_rule = prefs
            .scene_recognition
            .rules
            .iter()
            .find(|rule| rule.id == "builtin.scene.coding-agent")
            .expect("coding scene rule should exist");
        assert!(coding_rule
            .trigger_phrases
            .iter()
            .any(|phrase| phrase == "架构"));
        assert!(coding_rule
            .trigger_phrases
            .iter()
            .any(|phrase| phrase == "逻辑架构"));
    }

    #[test]
    fn style_pack_migration_upgrades_social_reply_to_direct_output() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = builtin_style_packs();
        let social = packs
            .iter_mut()
            .find(|pack| pack.id == "builtin.expert.social_reply")
            .expect("social reply expert pack should exist");
        social.version = "2.0.0".into();
        social.prompt = "固定输出标题：推荐回复、可选语气、注意边界。".into();
        social.examples = vec![StylePackExample {
            title: Some("旧示例".into()),
            input: "帮我回复一下".into(),
            output: "推荐回复：可以这样回。\n\n可选语气：轻松。\n\n注意边界：不要编造。".into(),
        }];
        let profile = social
            .expert_profile
            .as_mut()
            .expect("social reply expert profile should exist");
        profile.output_goal = "输出一段可直接发送的自然回复，必要时给出 2-3 个语气版本。".into();
        profile.voice_personality = "真诚、轻松、有分寸，不油腻、不操控、不夸张讨好。".into();
        profile.output_structure = vec!["推荐回复".into(), "可选语气".into(), "注意边界".into()];
        profile.examples = social.examples.clone();

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        let migrated = packs
            .iter()
            .find(|pack| pack.id == "builtin.expert.social_reply")
            .expect("social reply expert pack should exist");
        let profile = migrated
            .expert_profile
            .as_ref()
            .expect("social reply expert profile should exist");
        assert_eq!(migrated.version, "2.5.0");
        assert!(profile.output_structure.is_empty());
        assert!(migrated.prompt.contains("直接输出最终可发送"));
        assert!(migrated.prompt.contains("输出长短滑杆"));
        assert!(migrated.prompt.contains("4-7 档就不要压缩成一句话"));
        assert!(migrated.prompt.contains("关系距离"));
        assert!(migrated.prompt.contains("输出前后台自检"));
        assert!(profile.output_goal.contains("100-220 字"));
        assert!(profile.output_goal.contains("4-7 必须明显展开"));
        assert!(profile
            .guardrails
            .iter()
            .any(|item| item.contains("长回复")));
        assert!(!migrated.prompt.contains("固定输出标题：推荐回复"));
        assert!(!migrated.examples[0].output.contains("推荐回复："));
    }

    #[test]
    fn style_pack_migration_upgrades_social_reply_length_contract() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = builtin_style_packs();
        let social = packs
            .iter_mut()
            .find(|pack| pack.id == "builtin.expert.social_reply")
            .expect("social reply expert pack should exist");
        social.version = "2.3.0".into();
        social.prompt = "直接输出最终可发送的回复正文，不要加“推荐回复”“可选语气”“注意边界”等标题，不要解释为什么这样写。输出长短滑杆拥有明确效力：低档输出短句，高档可以把十几字口述扩写成约 100-220 字的完整真人回复。保留用户真实意图，按长度档位补足情绪、缘由、分寸和边界；避免操控、欺骗、PUA、过度讨好或油腻表达。".into();
        let profile = social
            .expert_profile
            .as_mut()
            .expect("social reply expert profile should exist");
        profile.output_goal = "只输出最终可直接发送的回复正文；输出长短滑杆决定正文展开程度，等级 5-7 可以把很短的口述扩写成 100-220 字的自然回复。不要解释、不要建议、不要标题、不要边界提示。".into();
        profile.output_length_level = 6;

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        let migrated = packs
            .iter()
            .find(|pack| pack.id == "builtin.expert.social_reply")
            .expect("social reply expert pack should exist");
        let profile = migrated
            .expert_profile
            .as_ref()
            .expect("social reply expert profile should exist");
        assert_eq!(migrated.version, "2.5.0");
        assert_eq!(profile.output_length_level, 6);
        assert!(migrated.prompt.contains("4-7 档就不要压缩成一句话"));
        assert!(profile.output_goal.contains("4-7 必须明显展开"));
    }

    #[test]
    fn style_pack_migration_upgrades_web_design_length_contract() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = builtin_style_packs();
        let web = packs
            .iter_mut()
            .find(|pack| pack.id == "builtin.expert.web_design")
            .expect("web design expert pack should exist");
        web.version = "1.2.0".into();
        web.prompt = "# 最高优先级：输出长短硬控制\n如果用户只说一句很短的话，低档位必须短；不要因为“专家包”就自动长篇。\n\n# 输入路由\n如果输入是风格包设置、文字长度、报错、功能异常或机制解释，改用诊断回答：判断、可能原因、建议验证、最小修复；不要输出审美方向、页面架构、组件结构。".into();
        let profile = web
            .expert_profile
            .as_mut()
            .expect("web design expert profile should exist");
        profile.output_length_level = 7;
        profile.output_goal = "根据输出长短档位生成网页设计规格：1-2 档只给最小专家判断和下一步；3-4 档给压缩 Brief；5-7 档才完整展开页面架构、组件、交互状态、技术栈、性能降级、冲突取舍和验收清单。".into();
        profile.voice_personality = "明确、克制、可落地。短档位像专家快速判断，长档位像正式交付；不写空泛审美词，不用长篇结构掩盖判断。".into();
        profile.output_structure = vec![
            "1-2 档：结论 / 关键建议 / 下一步，禁止完整 11 段标题".into(),
            "3-4 档：场景判断 / 审美方向 / 技术栈 / 验收重点".into(),
            "5-7 档：完整网页规格：场景、目标、审美、页面架构、组件、状态、技术栈、AI/3D/视频、性能、冲突、验收".into(),
            "非网页排障：判断 / 可能原因 / 建议验证 / 最小修复".into(),
        ];
        profile.examples = vec![StylePackExample {
            title: Some("7 档深度输出示例".into()),
            input: "做一个高端艺术 IP 官网，要有 3D、AI 生图、生视频，但整体极简。".into(),
            output: "深度档位应完整展开：场景类型、用户目标、审美规则、页面架构、组件结构、交互状态、技术栈选择、AI/3D/视频边界、性能降级、冲突取舍和验收清单。".into(),
        }];

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        let migrated = packs
            .iter()
            .find(|pack| pack.id == "builtin.expert.web_design")
            .expect("web design expert pack should exist");
        let profile = migrated
            .expert_profile
            .as_ref()
            .expect("web design expert profile should exist");
        assert_eq!(migrated.version, "1.2.1");
        assert_eq!(profile.output_length_level, 7);
        assert!(migrated.prompt.contains("网页规格必填字段"));
        assert!(migrated.prompt.contains("不得只把原话压缩成一句话"));
        assert!(profile.output_goal.contains("不得把原始口述压缩成一句话"));
        assert!(profile.output_structure.contains(&"页面目标".into()));
        assert!(profile.output_structure.contains(&"技术栈/实现提示".into()));
        assert!(profile.output_structure.contains(&"验收标准".into()));
        assert!(profile
            .guardrails
            .iter()
            .any(|item| item.contains("5-7 档不得把原始口述压缩成一句话")));
        assert!(profile
            .examples
            .iter()
            .any(|example| example.output.contains("页面目标：")));
    }

    #[test]
    fn style_pack_migration_upgrades_coding_agent_completion_contract() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = builtin_style_packs();
        let coding = packs
            .iter_mut()
            .find(|pack| pack.id == "builtin.expert.coding_agent")
            .expect("coding agent expert pack should exist");
        coding.version = "2.2.0".into();
        coding.prompt = "# 输出合同\n固定使用以下标题，缺失信息写“未明确”：\n目标\n背景/问题\n修改范围\n实现要求\n验收标准\n测试方式\n风险边界\n\n# 规则\n- 短口述也要做专业化扩写。".into();
        coding.examples = vec![StylePackExample {
            title: Some("脏口述转工程任务".into()),
            input: "帮我修一下设置页 key 不要暴露".into(),
            output: "目标：优化设置页密钥配置体验。\n\n背景/问题：密钥展示需要更清楚且不能暴露敏感内容。\n\n修改范围：\n1. 设置页的密钥配置区域。\n2. 保存状态与错误提示。\n\n实现要求：密钥默认脱敏展示，保存状态清晰。\n\n验收标准：用户能保存密钥，页面不显示完整密钥。\n\n测试方式：运行构建并手动验证保存。\n\n风险边界：不改 provider 鉴权协议。".into(),
        }];
        let old_examples = coding.examples.clone();
        let profile = coding
            .expert_profile
            .as_mut()
            .expect("coding agent expert profile should exist");
        profile.role_identity = "一位资深工程任务翻译官，擅长把混乱口述变成可执行、可验收、边界清晰的编程 Agent Brief。".into();
        profile.output_goal = "输出一份可直接交给编程 Agent 执行的任务说明，补齐目标、范围、实现要求、验收、测试和风险边界。".into();
        profile.voice_personality =
            "工程、直接、可执行，明确暴露不确定点，不替用户编造文件、接口或已完成结论。".into();
        profile.guardrails = vec![
            "不能编造代码路径或技术选型".into(),
            "不能声称已经测试或完成".into(),
            "不确定信息写“未明确”".into(),
        ];
        profile.examples = old_examples;

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        let migrated = packs
            .iter()
            .find(|pack| pack.id == "builtin.expert.coding_agent")
            .expect("coding agent expert pack should exist");
        let profile = migrated
            .expert_profile
            .as_ref()
            .expect("coding agent expert profile should exist");
        assert_eq!(migrated.version, "3.0.0");
        assert!(migrated.prompt.contains("Agent 工程指派专家团"));
        assert!(migrated.prompt.contains("小白语义翻译"));
        assert!(migrated.prompt.contains("术语轻解释"));
        assert!(profile.output_goal.contains("默认收敛一个执行方案"));
        assert!(profile.voice_personality.contains("术语可以轻解释"));
        assert!(profile
            .guardrails
            .iter()
            .any(|item| item.contains("待确认")));
        assert!(!profile
            .guardrails
            .iter()
            .any(|item| item.contains("不确定信息写“未明确”")));
        assert!(migrated.examples[0]
            .output
            .contains("具体文件路径需要 Agent"));
    }

    #[test]
    fn style_pack_migration_upgrades_builtin_expert_output_length_defaults() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = builtin_style_packs();
        for id in [
            "builtin.expert.visual_prompt",
            "builtin.expert.fashion_art",
            "builtin.expert.product_prd",
            "builtin.expert.brand_ops",
            "builtin.expert.project_producer",
            "builtin.expert.social_reply",
        ] {
            let pack = packs
                .iter_mut()
                .find(|pack| pack.id == id)
                .unwrap_or_else(|| panic!("{id} should exist"));
            pack.version = if id == "builtin.expert.social_reply" {
                "2.1.0".into()
            } else {
                "2.0.0".into()
            };
            pack.expert_profile
                .as_mut()
                .expect("expert pack should include profile")
                .output_length_level = 4;
        }

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        let expected = [
            ("builtin.expert.visual_prompt", 4, "2.0.0"),
            ("builtin.expert.fashion_art", 5, "1.0.0"),
            ("builtin.expert.product_prd", 6, "3.0.0"),
            ("builtin.expert.brand_ops", 6, "1.0.0"),
            ("builtin.expert.project_producer", 3, "3.3.1"),
            ("builtin.expert.social_reply", 4, "2.5.0"),
        ];
        for (id, expected_level, expected_version) in expected {
            let pack = packs
                .iter()
                .find(|pack| pack.id == id)
                .unwrap_or_else(|| panic!("{id} should exist"));
            assert_eq!(pack.version, expected_version);
            assert_eq!(
                pack.expert_profile
                    .as_ref()
                    .expect("expert pack should include profile")
                    .output_length_level,
                expected_level
            );
        }
    }

    #[test]
    fn style_pack_migration_adds_new_expert_builtins_for_existing_users() {
        let prefs = crate::types::UserPreferences::default();
        let mut packs = vec![
            builtin_style_pack_for_mode(PolishMode::Raw),
            builtin_style_pack_for_mode(PolishMode::Light),
            builtin_style_pack_for_mode(PolishMode::Structured),
            builtin_style_pack_for_mode(PolishMode::Formal),
        ];

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        for expected_id in [
            "builtin.expert.coding_agent",
            "builtin.expert.web_design",
            "builtin.expert.visual_prompt",
            "builtin.expert.fashion_art",
            "builtin.expert.product_prd",
            "builtin.expert.brand_ops",
            "builtin.expert.project_producer",
            "builtin.expert.social_reply",
        ] {
            let pack = packs
                .iter()
                .find(|pack| pack.id == expected_id)
                .unwrap_or_else(|| panic!("missing migrated expert style pack: {expected_id}"));
            assert!(
                pack.expert_profile.is_some(),
                "migrated expert style pack should include role card: {expected_id}"
            );
        }
    }

    #[test]
    fn style_pack_migration_respects_removed_builtin_style_pack_ids() {
        let prefs = crate::types::UserPreferences {
            removed_builtin_style_pack_ids: vec!["builtin.expert.coding_agent".into()],
            ..Default::default()
        };
        let mut packs = vec![
            builtin_style_pack_for_mode(PolishMode::Raw),
            builtin_style_pack_for_mode(PolishMode::Light),
            builtin_style_pack_for_mode(PolishMode::Structured),
            builtin_style_pack_for_mode(PolishMode::Formal),
        ];

        assert!(migrate_style_packs_from_preferences(&mut packs, &prefs));

        assert!(
            !packs
                .iter()
                .any(|pack| pack.id == "builtin.expert.coding_agent"),
            "user-removed builtin style pack should stay removed"
        );
        assert!(
            packs
                .iter()
                .any(|pack| pack.id == "builtin.expert.web_design"),
            "other new builtin style packs should still be migrated"
        );
    }

    #[test]
    fn style_pack_store_removes_builtin_and_blocks_last_pack() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-style-pack-test-{}", uuid::Uuid::new_v4()));
        let store = super::StylePackStore {
            path: tmp.join("style-packs.json"),
            asset_root: tmp.join("style-pack-assets"),
            state: Mutex::new(vec![
                builtin_style_pack_for_mode(PolishMode::Light),
                builtin_style_pack_for_mode(PolishMode::Structured),
            ]),
        };
        fs::create_dir_all(&store.asset_root).expect("create asset root");

        let removed = store.remove("builtin.light").expect("remove builtin pack");
        assert_eq!(removed.kind, StylePackKind::Builtin);
        assert!(
            store
                .list()
                .expect("list style packs")
                .iter()
                .all(|pack| pack.id != "builtin.light"),
            "builtin style pack should be removed from the store"
        );

        let error = store
            .remove("builtin.structured")
            .expect_err("last style pack must not be deletable");
        assert!(
            error.to_string().contains("last style pack"),
            "unexpected error: {error}"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reset_builtin_restores_expert_pack_defaults() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-style-pack-test-{}", uuid::Uuid::new_v4()));
        let mut expert = builtin_style_packs()
            .into_iter()
            .find(|pack| pack.id == "builtin.expert.coding_agent")
            .expect("expert coding pack");
        expert.prompt = "user edited prompt".into();
        let store = super::StylePackStore {
            path: tmp.join("style-packs.json"),
            asset_root: tmp.join("style-pack-assets"),
            state: Mutex::new(vec![expert]),
        };
        fs::create_dir_all(&store.asset_root).expect("create asset root");

        let reset = store
            .reset_builtin("builtin.expert.coding_agent")
            .expect("reset expert builtin");

        assert_ne!(reset.prompt, "user edited prompt");
        assert!(
            reset.expert_profile.is_some(),
            "expert builtin reset should restore the role card"
        );
        assert!(
            reset.expert_profile.as_ref().is_some_and(|profile| profile
                .output_structure
                .iter()
                .any(|item| item == "验收标准")),
            "expert builtin reset should restore domain output structure"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn style_pack_store_restores_default_builtins_without_touching_imported_packs() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-style-pack-test-{}", uuid::Uuid::new_v4()));
        let mut edited_builtin = builtin_style_pack_for_mode(PolishMode::Light);
        edited_builtin.prompt = "user edited builtin prompt".into();
        let mut imported = builtin_style_pack_for_mode(PolishMode::Structured);
        imported.id = "imported.user-pack".into();
        imported.kind = StylePackKind::Imported;
        imported.name = "用户自定义风格".into();
        imported.prompt = "user imported prompt".into();
        let store = super::StylePackStore {
            path: tmp.join("style-packs.json"),
            asset_root: tmp.join("style-pack-assets"),
            state: Mutex::new(vec![edited_builtin, imported]),
        };
        fs::create_dir_all(&store.asset_root).expect("create asset root");

        let restored = store
            .restore_default_builtins()
            .expect("restore default builtin style packs");
        let packs = store.list().expect("list style packs");

        assert!(
            restored.iter().any(|pack| pack.id == "builtin.raw"),
            "missing builtins should be restored"
        );
        assert!(
            builtin_style_packs()
                .iter()
                .all(|builtin| packs.iter().any(|pack| pack.id == builtin.id)),
            "all default builtins should be present after restore"
        );
        assert_eq!(
            packs
                .iter()
                .find(|pack| pack.id == "builtin.light")
                .expect("edited builtin should still exist")
                .prompt,
            builtin_style_pack_for_mode(PolishMode::Light).prompt,
            "restore should overwrite existing edited builtins with current defaults"
        );
        assert_eq!(
            packs
                .iter()
                .find(|pack| pack.id == "imported.user-pack")
                .expect("imported pack should remain")
                .prompt,
            "user imported prompt",
            "restore must not modify imported/custom packs"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn style_pack_v1_manifest_defaults_missing_expert_profile() {
        let manifest: StylePackArchiveManifest = serde_json::from_str(
            r#"{
                "schemaVersion": 1,
                "id": "imported.legacy",
                "name": "旧风格包",
                "description": "legacy",
                "author": null,
                "version": "1.0.0",
                "baseMode": "light",
                "tags": ["日常"],
                "promptFile": "prompt.md",
                "examplesFile": "examples.json",
                "iconFile": null,
                "recommendedModel": null,
                "compatibleAppVersion": null
            }"#,
        )
        .expect("v1 manifest without expertProfile should decode");

        assert!(manifest.expert_profile.is_none());
        assert!(manifest.app_profile_ids.is_empty());
        assert!(manifest.scene_rule.is_none());
    }

    #[test]
    fn style_pack_v2_manifest_roundtrips_scene_rule() {
        let rule = SceneRecognitionRule {
            id: "scene-imported.product-strategist".into(),
            label: "产品策略专家".into(),
            mode: SceneRecognitionRuleMode::Auto,
            style_pack_id: "imported.product-strategist".into(),
            app_matchers: vec!["codex".into(), "notion".into()],
            trigger_phrases: vec!["需求".into(), "PRD".into()],
            exclude_phrases: vec!["原样输入".into()],
            min_confidence: 66,
            ..SceneRecognitionRule::default()
        };
        let manifest = StylePackArchiveManifest {
            schema_version: 2,
            id: "imported.product-strategist".into(),
            name: "产品策略专家".into(),
            description: "custom product expert".into(),
            author: None,
            version: "1.0.0".into(),
            base_mode: PolishMode::Structured,
            tags: vec!["Agent Brief".into()],
            app_profile_ids: vec![],
            tone_instruction: None,
            format_instruction: None,
            expert_profile: None,
            scene_rule: Some(rule.clone()),
            prompt_file: "prompt.md".into(),
            examples_file: "examples.json".into(),
            icon_file: None,
            recommended_model: None,
            compatible_app_version: None,
        };

        let encoded = serde_json::to_string(&manifest).expect("encode manifest");
        let decoded: StylePackArchiveManifest =
            serde_json::from_str(&encoded).expect("decode manifest");

        assert_eq!(decoded.scene_rule, Some(rule));
    }

    #[test]
    fn style_pack_export_manifest_includes_matching_scene_rule() {
        let tmp: PathBuf = std::env::temp_dir().join(format!(
            "openless-style-pack-archive-{}",
            uuid::Uuid::new_v4()
        ));
        let mut pack = builtin_style_pack_for_mode(PolishMode::Structured);
        pack.id = "imported.product-strategist".into();
        pack.kind = StylePackKind::Imported;
        pack.name = "产品策略专家".into();
        let store = super::StylePackStore {
            path: tmp.join("style-packs.json"),
            asset_root: tmp.join("style-pack-assets"),
            state: Mutex::new(vec![pack.clone()]),
        };
        fs::create_dir_all(&store.asset_root).expect("create asset root");
        let target = tmp.join("product-strategist.zip");
        let rule = SceneRecognitionRule {
            id: "scene-imported.product-strategist".into(),
            label: pack.name.clone(),
            mode: SceneRecognitionRuleMode::Auto,
            style_pack_id: pack.id.clone(),
            app_matchers: vec!["notion".into()],
            trigger_phrases: vec!["需求".into(), "PRD".into()],
            exclude_phrases: vec!["原样输入".into()],
            min_confidence: 66,
            ..SceneRecognitionRule::default()
        };

        store
            .export_to_zip_with_scene_rule(&pack.id, &target, Some(rule.clone()))
            .expect("export style pack with scene rule");
        let file = fs::File::open(&target).expect("open exported zip");
        let mut archive = zip::ZipArchive::new(file).expect("open exported archive");
        let manifest: StylePackArchiveManifest =
            super::read_zip_json_entry(&mut archive, "manifest.json").expect("read manifest");

        assert_eq!(manifest.scene_rule, Some(rule));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn imported_scene_rule_is_remapped_to_assigned_pack_id() {
        let rule = SceneRecognitionRule {
            id: "scene-old-id".into(),
            label: "".into(),
            mode: SceneRecognitionRuleMode::Suggest,
            style_pack_id: "imported.old-id".into(),
            trigger_phrases: vec!["翻译".into()],
            min_confidence: 150,
            ..SceneRecognitionRule::default()
        };

        let remapped = super::remap_imported_scene_rule(rule, "imported.old-id-1", "翻译专家");

        assert_eq!(remapped.id, "scene-imported.old-id-1");
        assert_eq!(remapped.style_pack_id, "imported.old-id-1");
        assert_eq!(remapped.label, "翻译专家");
        assert_eq!(remapped.min_confidence, 100);
    }

    #[test]
    fn imported_legacy_expert_manifest_backfills_empty_role_card() {
        let tags = vec!["Agent Brief".to_string()];
        let profile = normalize_imported_expert_profile(None, &tags, "翻译专家", "legacy.expert");

        assert!(profile.is_some());
        assert_eq!(profile.unwrap().kind, ExpertProfileKind::Hybrid);
    }

    #[test]
    fn snippet_store_matches_longest_enabled_trigger_with_app_scope() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-snippet-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("create snippet test dir");
        let store = super::SnippetStore {
            path: tmp.join("snippets.json"),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };
        store
            .create(
                "会议".into(),
                vec!["会议".into(), "会议纪要".into()],
                "会议纪要模板".into(),
                vec![],
                false,
            )
            .expect("create meeting snippet");
        store
            .create(
                "接口实现".into(),
                vec!["实现接口".into()],
                "请按工程流程实现接口。".into(),
                vec!["Cursor".into()],
                false,
            )
            .expect("create coding snippet");

        let coding = store
            .match_trigger("帮我实现接口并补测试", Some("Cursor"))
            .expect("match coding")
            .expect("coding snippet matched");
        assert_eq!(coding.snippet.name, "接口实现");
        assert_eq!(coding.trigger_phrase, "实现接口");
        assert!(!coding.requires_confirmation);

        let meeting = store
            .match_trigger("展开会议纪要模板", Some("Notes"))
            .expect("match meeting")
            .expect("meeting snippet matched");
        assert_eq!(meeting.snippet.name, "会议");
        assert_eq!(meeting.trigger_phrase, "会议纪要");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn snippet_store_seeds_editable_programming_starter_pack_when_missing() {
        let tmp: PathBuf = std::env::temp_dir().join(format!(
            "openless-snippet-seed-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp).expect("create snippet seed test dir");
        let snippets_path = tmp.join("snippets.json");
        let store = super::SnippetStore {
            path: snippets_path.clone(),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };

        let snippets = store.list().expect("seed snippets");

        assert!(snippets_path.exists());
        assert_eq!(snippets.len(), 8);
        let goal = snippets
            .iter()
            .find(|snippet| snippet.id == "builtin.agent.goal-autonomous")
            .expect("goal snippet should exist");
        assert!(goal.enabled);
        assert!(goal.requires_confirmation);
        assert!(goal
            .trigger_phrases
            .contains(&"goal模式自主进行".to_string()));
        assert!(goal.body.contains("产品级可用"));
        assert!(
            super::snippet_requires_confirmation(goal, "goal模式自主进行"),
            "agent command starter snippets should ask before inserting"
        );
        assert!(
            snippets
                .iter()
                .all(|snippet| snippet.body.chars().count() <= 600),
            "starter snippets should stay concise enough for direct expansion"
        );

        let mut edited = goal.clone();
        edited.body = "用户自定义内容".into();
        let saved = store.save(edited).expect("save edited starter snippet");
        assert_eq!(saved.body, "用户自定义内容");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn snippet_store_skips_disabled_and_confirms_short_triggers() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-snippet-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("create snippet test dir");
        let store = super::SnippetStore {
            path: tmp.join("snippets.json"),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };
        let disabled = store
            .create(
                "禁用片段".into(),
                vec!["禁用".into()],
                "不应该命中".into(),
                vec![],
                false,
            )
            .expect("create disabled snippet");
        store
            .set_enabled(&disabled.id, false)
            .expect("disable snippet");
        store
            .create(
                "短触发词".into(),
                vec!["hi".into()],
                "你好，我现在方便回复。".into(),
                vec![],
                false,
            )
            .expect("create short trigger snippet");

        assert!(store
            .match_trigger("这个禁用片段不要展开", None)
            .expect("match disabled")
            .is_none());
        let matched = store
            .match_trigger("hi", None)
            .expect("match short")
            .expect("short trigger matched");
        assert!(matched.requires_confirmation);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn style_memory_store_defaults_disabled_and_trims_private_summaries() {
        let tmp: PathBuf = std::env::temp_dir().join(format!(
            "openless-style-memory-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp).expect("create style memory test dir");
        let store = super::StyleMemoryStore {
            path: tmp.join("style-memory.json"),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };

        let empty = store.get().expect("default profile");
        assert!(!empty.enabled);
        assert!(empty.global_summary.is_empty());

        let saved = store
            .save(StyleMemoryProfile {
                enabled: true,
                global_summary: "偏好".repeat(600),
                app_summaries: vec![StyleMemoryScopedSummary {
                    id: "Cursor".into(),
                    label: "Cursor".into(),
                    summary: "结构化".repeat(400),
                }],
                blocked_expressions: vec!["  仅供参考  ".into(), "仅供参考".into()],
                ..StyleMemoryProfile::default()
            })
            .expect("save style memory");

        assert!(saved.enabled);
        assert!(saved.global_summary.chars().count() <= 900);
        assert!(saved.app_summaries[0].summary.chars().count() <= 500);
        assert_eq!(saved.blocked_expressions, vec!["仅供参考".to_string()]);
        assert!(!saved.updated_at.is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn history_store_delete_many_removes_only_requested_sessions() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-history-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("create history test dir");
        let store = super::HistoryStore {
            path: tmp.join("history.json"),
            lock: Mutex::new(()),
        };
        store
            .append(history_session("keep"))
            .expect("append keep session");
        store
            .append(history_session("remove-a"))
            .expect("append remove-a session");
        store
            .append(history_session("remove-b"))
            .expect("append remove-b session");

        let removed = store
            .delete_many(&["remove-a".into(), "remove-b".into(), "missing".into()])
            .expect("delete selected history sessions");
        let sessions = store.list().expect("list remaining sessions");

        assert_eq!(removed, 2);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "keep");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn usage_totals_accumulate_llm_tokens_without_losing_existing_values() {
        let mut totals = UsageTotals {
            llm_prompt_tokens: 10,
            llm_cached_prompt_tokens: 0,
            llm_completion_tokens: 20,
            asr_seconds: 3.5,
            updated_at: "old".to_string(),
        };

        add_llm_usage(&mut totals, 7, 9);

        assert_eq!(totals.llm_prompt_tokens, 17);
        assert_eq!(totals.llm_completion_tokens, 29);
        assert_eq!(totals.asr_seconds, 3.5);
        assert!(!totals.updated_at.is_empty());
        assert_ne!(totals.updated_at, "old");
    }

    #[test]
    fn usage_cost_uses_conservative_doubao_rates() {
        let summary = usage_summary_from_totals(&UsageTotals {
            llm_prompt_tokens: 1_000_000,
            llm_cached_prompt_tokens: 0,
            llm_completion_tokens: 1_000_000,
            asr_seconds: 3600.0,
            updated_at: "now".to_string(),
        })
        .expect("summary");

        assert_eq!(summary.llm_total_tokens, 2_000_000);
        assert!((summary.llm_cost_cny - 8.8).abs() < 1e-9);
        assert!((summary.asr_cost_cny - 1.0).abs() < 1e-9);
        assert!((summary.total_cost_cny - 9.8).abs() < 1e-9);

        let cached_summary = usage_summary_from_totals(&UsageTotals {
            llm_prompt_tokens: 1_000_000,
            llm_cached_prompt_tokens: 800_000,
            llm_completion_tokens: 1_000_000,
            asr_seconds: 0.0,
            updated_at: "now".to_string(),
        })
        .expect("cached summary");
        assert!((cached_summary.llm_cache_hit_ratio - 0.8).abs() < 1e-6);
        assert!(cached_summary.llm_cost_cny < summary.llm_cost_cny);
    }

    #[test]
    fn usage_asr_duration_ms_converts_to_seconds_before_accumulating() {
        let mut totals = UsageTotals::default();

        add_asr_duration_ms(&mut totals, 1234);
        add_asr_duration_ms(&mut totals, 766);

        assert!((duration_ms_to_seconds(1234) - 1.234).abs() < 1e-9);
        assert!((totals.asr_seconds - 2.0).abs() < 1e-9);
    }

    #[test]
    fn hot_path_stores_serve_from_memory_cache_and_write_through() {
        let tmp: PathBuf =
            std::env::temp_dir().join(format!("openless-hot-cache-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("create hot cache test dir");

        let dict = super::DictionaryStore {
            path: tmp.join("dictionary.json"),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };
        let added = dict
            .add(
                "Stype".into(),
                None,
                vec![],
                vec!["s type".into()],
                vec![],
                crate::types::TermPriority::Normal,
            )
            .expect("add dict entry");
        assert_eq!(dict.list().expect("cached list").len(), 1);
        assert_eq!(dict.record_hits("Stype rocks with stype").expect("hits"), 2);
        assert_eq!(dict.list().expect("updated hits")[0].hits, 2);
        dict.remove(&added.id).expect("remove dict entry");
        assert!(dict.list().expect("empty after remove").is_empty());

        let rules = super::CorrectionRuleStore {
            path: tmp.join("correction-rules.json"),
            lock: Mutex::new(()),
            cache: Mutex::new(None),
        };
        let rule = rules.add("几粒".into(), "几例".into()).expect("add rule");
        assert_eq!(rules.list().expect("cached rules").len(), 1);
        rules.set_enabled(&rule.id, false).expect("disable rule");
        assert!(!rules.list().expect("disabled rule")[0].enabled);

        let _ = fs::remove_dir_all(&tmp);
    }

    fn history_session(id: &str) -> DictationSession {
        DictationSession {
            id: id.into(),
            created_at: "2026-05-17T00:00:00Z".into(),
            raw_transcript: format!("raw {id}"),
            final_text: format!("final {id}"),
            mode: PolishMode::Structured,
            app_bundle_id: None,
            app_name: None,
            window_title: None,
            app_profile_id: None,
            app_profile_label: None,
            insert_status: InsertStatus::Inserted,
            error_code: None,
            duration_ms: None,
            dictionary_entry_count: None,
            latency: None,
            style_pack: None,
            style_pack_format_validation: None,
            context_usage: Default::default(),
            context_evidence: Default::default(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        }
    }
}
