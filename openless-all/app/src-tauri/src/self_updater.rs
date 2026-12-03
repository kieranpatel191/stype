//! 自建 VPS 静态托管应用内一键自动更新引擎（Self-hosted In-App Auto-Updater）。
//!
//! 核心职责：
//! 1. **更新源端点**：主端点 `https://stype.sopc.club/updater/latest.json`（随发版静态同步，零数据库依赖）；
//! 2. **双重密码学校验**：客户端仅硬编码 Ed25519 minisign 公钥，下载完成后在内存同时校验
//!    Ed25519 非对称签名与 SHA-256 摘要，任一不匹配立即拦截绝不落盘；
//! 3. **只读路径与权限不足预检**：识别 macOS `.dmg` 挂载卷（`/Volumes/...`）、Gatekeeper AppTranslocation
//!    随机只读沙箱及无写权限的 `/Applications` 目录，返回可读降级原因与手动安装包直链；
//! 4. **安装与重启前状态保护**：安装前释放后台 TTS/本地 ASR 子进程与内存映射并执行 SQLite WAL 截断检查点；
//!    重启前若存在录音中任务则先落盘保存至 `AudioVault` 再优雅退出热键线程并清除 `com.apple.quarantine`；
//! 5. **更新后首次启动 Release Notes**：持久化目标版本更新日志，新版本首次启动时自动弹出版本亮点说明。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine;
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::coordinator::Coordinator;
use crate::persistence;

/// 客户端硬编码的唯一 Ed25519 minisign 公钥（与 `tauri.conf.json` 完全一致；私钥仅存于发布机 `.gitignore` 隔离路径）。
pub const HARDCODED_UPDATER_PUBKEY_B64: &str =
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IENFN0RCMThDQjExRkQ5MEIKUldRTDJSK3hqTEY5emdEeGRzUVZ5RFg5akRpTm1LVkpSVm44ZlFJaHoxZEtIT1RSNFFlaTRUWlYK";

pub const PRIMARY_UPDATER_ENDPOINT: &str = "https://stype.sopc.club/updater/latest.json";
pub const DEFAULT_MANUAL_DOWNLOAD_PAGE: &str = "https://stype.sopc.club/";
const UPDATER_CHECK_TIMEOUT_SECS: u64 = 10;

/// 当前内置版本亮点兜底（当用户通过外部 DMG 手动覆盖升级且离线未缓存远端 notes 时展示）。
const BUILTIN_CURRENT_RELEASE_NOTES: &str = "\
1. 端侧离线语音中心升级：新增 228MB 通用极速版（SenseVoice Small INT8，支持中/英/粤/日/韩、自动标点与数字规范化）与千问 AcLLM 双擎流式重评协同，支持云端断网零感兜底。\n\
2. 单键四合一手势与 ✦ AI 原位指令：Right ⌥ 单按免提、长按松手即发、双按 AI 创作/划词改写、+Shift 实时直译，支持热键冲突独占接管。\n\
3. 全链路工程级基座：20,892 字全字库拼音纠偏 + IDE 实时代码符号雷达、上屏前语义真值锁防篡改拦截、24h 音频黑匣子原声试听与一键重跑、应用级隐私气隙保护及自建极速应用内更新。";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReadOnlyFallbackKind {
    MountedDmg,
    AppTranslocation,
    PermissionDenied,
    UnbundledDev,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallabilityReport {
    pub can_in_place_update: bool,
    pub install_path: String,
    pub readonly_kind: Option<ReadOnlyFallbackKind>,
    pub readonly_reason: Option<String>,
    pub manual_download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterCheckResult {
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub installability: InstallabilityReport,
    pub active_foreground_task: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterProgressPayload {
    pub phase: String,
    pub version: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterInstallResult {
    pub version: String,
    pub sha256: String,
    pub sha256_verified: bool,
    pub ed25519_verified: bool,
    pub active_foreground_task: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostUpdateReleaseNotes {
    pub version: String,
    pub previous_version: Option<String>,
    pub notes: String,
    pub pub_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PersistedUpdaterState {
    #[serde(default)]
    last_seen_version: String,
    #[serde(default)]
    acknowledged_notes_version: String,
    #[serde(default)]
    pending_post_update_notes: Option<PostUpdateReleaseNotes>,
    #[serde(default)]
    last_checked_at: Option<String>,
}

#[derive(Clone)]
struct PendingUpdateSession {
    update: Update,
    expected_sha256: Option<String>,
    notes: Option<String>,
    pub_date: Option<String>,
    manual_download_url: String,
}

#[derive(Default)]
pub struct UpdaterRuntimeState {
    pending: Mutex<Option<PendingUpdateSession>>,
    ready_to_restart_version: Mutex<Option<String>>,
}

impl UpdaterRuntimeState {
    pub fn new() -> Self {
        Self::default()
    }
}

fn updater_state_file_path() -> Result<PathBuf> {
    Ok(persistence::data_dir()?.join("updater-state.json"))
}

fn load_persisted_state() -> PersistedUpdaterState {
    let Ok(path) = updater_state_file_path() else {
        return PersistedUpdaterState::default();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return PersistedUpdaterState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_persisted_state(state: &PersistedUpdaterState) {
    let Ok(path) = updater_state_file_path() else {
        return;
    };
    if let Ok(json) = serde_json::to_vec_pretty(state) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

/// 计算字节流的小写十六进制 SHA-256。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 独立执行 Ed25519 minisign 非对称签名验证 + SHA-256 完整性双重核验。
pub fn verify_ed25519_and_sha256(
    archive_bytes: &[u8],
    signature_b64_or_box: &str,
    expected_sha256: Option<&str>,
) -> Result<(String, bool)> {
    // 1. 解码硬编码公钥并验证 minisign Ed25519 签名
    let pubkey_box_bytes = base64::engine::general_purpose::STANDARD
        .decode(HARDCODED_UPDATER_PUBKEY_B64.trim())
        .context("解码硬编码公钥失败")?;
    let pubkey_box_str =
        std::str::from_utf8(&pubkey_box_bytes).context("公钥内容不是有效 UTF-8")?;
    let public_key = minisign_verify::PublicKey::decode(pubkey_box_str)
        .map_err(|e| anyhow::anyhow!("解析 Ed25519 minisign 公钥失败: {e}"))?;

    let sig_box_str = if signature_b64_or_box.trim_start().starts_with("untrusted comment:") {
        signature_b64_or_box.trim().to_string()
    } else {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(signature_b64_or_box.trim())
            .context("解码更新包签名失败")?;
        String::from_utf8(decoded).context("更新包签名不是有效 UTF-8 minisign 文本")?
    };
    let signature = minisign_verify::Signature::decode(&sig_box_str)
        .map_err(|e| anyhow::anyhow!("解析 Ed25519 minisign 签名失败: {e}"))?;

    // allow_legacy = true：同时兼容 `tauri signer sign` 生成的纯 Ed25519 (`Ed`) 与 `minisign -S` 预哈希 (`ED`) 签名
    public_key
        .verify(archive_bytes, &signature, true)
        .map_err(|e| anyhow::anyhow!("Ed25519 非对称签名校验失败（拒绝安装）: {e}"))?;

    // 2. 计算并核对 SHA-256 摘要
    let actual_sha256 = sha256_hex(archive_bytes);
    let mut sha256_verified = false;
    if let Some(expected_raw) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        let expected_clean = expected_raw
            .strip_prefix("sha256:")
            .unwrap_or(expected_raw)
            .trim()
            .to_ascii_lowercase();
        if expected_clean.len() != 64 || !expected_clean.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("更新清单中的 SHA-256 格式非法: {expected_raw}");
        }
        if actual_sha256 != expected_clean {
            bail!(
                "更新包 SHA-256 校验不匹配（期望 {expected_clean}，实际 {actual_sha256}），已拦截安装"
            );
        }
        sha256_verified = true;
    }

    Ok((actual_sha256, sha256_verified))
}

/// 检测指定可执行文件路径对应的安装目录是否具备原位替换写权限。
pub fn classify_exe_installability(
    exe_path: &Path,
    manual_download_url: &str,
) -> InstallabilityReport {
    let fallback_url = if manual_download_url.trim().is_empty() {
        DEFAULT_MANUAL_DOWNLOAD_PAGE.to_string()
    } else {
        manual_download_url.trim().to_string()
    };

    #[cfg(target_os = "macos")]
    {
        let exe_str = exe_path.to_string_lossy();
        let Some(bundle_path) = exe_path
            .ancestors()
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("app"))
        else {
            return InstallabilityReport {
                can_in_place_update: false,
                install_path: exe_str.into_owned(),
                readonly_kind: Some(ReadOnlyFallbackKind::UnbundledDev),
                readonly_reason: Some(
                    "当前运行在未打包开发二进制目录，无法原位替换 .app，请下载正式安装包升级。"
                        .to_string(),
                ),
                manual_download_url: fallback_url,
            };
        };

        let bundle_str = bundle_path.to_string_lossy().into_owned();
        if bundle_str.contains("/AppTranslocation/") {
            return InstallabilityReport {
                can_in_place_update: false,
                install_path: bundle_str,
                readonly_kind: Some(ReadOnlyFallbackKind::AppTranslocation),
                readonly_reason: Some(
                    "Stype 当前运行在 macOS 隔离只读沙箱（App Translocation），请先将 Stype.app 拖入「应用程序 (/Applications)」文件夹后再执行更新，或直接下载最新 DMG 覆盖安装。"
                        .to_string(),
                ),
                manual_download_url: fallback_url,
            };
        }

        if bundle_str.starts_with("/Volumes/") {
            return InstallabilityReport {
                can_in_place_update: false,
                install_path: bundle_str,
                readonly_kind: Some(ReadOnlyFallbackKind::MountedDmg),
                readonly_reason: Some(
                    "Stype 当前直接从只读磁盘镜像（.dmg）中运行，无法写入更新；请先将 Stype 拖入「应用程序 (/Applications)」文件夹，或直接下载新版 DMG。"
                        .to_string(),
                ),
                manual_download_url: fallback_url,
            };
        }

        let parent_dir = bundle_path.parent().unwrap_or_else(|| Path::new("/Applications"));
        if !unix_path_writable(bundle_path) || !unix_path_writable(parent_dir) {
            return InstallabilityReport {
                can_in_place_update: false,
                install_path: bundle_str,
                readonly_kind: Some(ReadOnlyFallbackKind::PermissionDenied),
                readonly_reason: Some(
                    "当前安装目录缺少写入权限（只读目录或受限系统账户），无法自动覆盖替换 Stype.app；请点击下方按钮下载最新安装包手动覆盖。"
                        .to_string(),
                ),
                manual_download_url: fallback_url,
            };
        }

        return InstallabilityReport {
            can_in_place_update: true,
            install_path: bundle_str,
            readonly_kind: None,
            readonly_reason: None,
            manual_download_url: fallback_url,
        };
    }

    #[cfg(not(target_os = "macos"))]
    {
        let install_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
        let dir_str = install_dir.to_string_lossy().into_owned();
        let readonly_meta = fs::metadata(install_dir)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);
        // Windows NSIS 安装器会自动拉起 UAC 提权覆盖 Program Files，仅当处于网络只读共享盘时降级提示
        let is_unc_share = dir_str.starts_with(r"\\");
        if is_unc_share && readonly_meta {
            return InstallabilityReport {
                can_in_place_update: false,
                install_path: dir_str,
                readonly_kind: Some(ReadOnlyFallbackKind::PermissionDenied),
                readonly_reason: Some(
                    "当前程序位于只读网络共享目录，无法原位更新；请下载最新安装包在本地安装。"
                        .to_string(),
                ),
                manual_download_url: fallback_url,
            };
        }
        InstallabilityReport {
            can_in_place_update: true,
            install_path: dir_str,
            readonly_kind: None,
            readonly_reason: None,
            manual_download_url: fallback_url,
        }
    }
}

#[cfg(unix)]
fn unix_path_writable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

pub fn inspect_current_installability(manual_download_url: Option<&str>) -> InstallabilityReport {
    let fallback = manual_download_url.unwrap_or(DEFAULT_MANUAL_DOWNLOAD_PAGE);
    match std::env::current_exe() {
        Ok(exe) => classify_exe_installability(&exe, fallback),
        Err(_) => InstallabilityReport {
            can_in_place_update: false,
            install_path: String::new(),
            readonly_kind: Some(ReadOnlyFallbackKind::PermissionDenied),
            readonly_reason: Some("无法定位当前应用安装路径，请手动下载最新安装包升级。".into()),
            manual_download_url: fallback.to_string(),
        },
    }
}

fn extract_manifest_metadata(
    raw_json: &serde_json::Value,
    target: &str,
    version: &str,
) -> (Option<String>, String) {
    let platform_obj = raw_json
        .get("platforms")
        .and_then(|p| p.get(target));

    let sha256 = platform_obj
        .and_then(|p| p.get("sha256"))
        .and_then(|v| v.as_str())
        .or_else(|| raw_json.get("sha256").and_then(|v| v.as_str()))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let default_dmg = format!(
        "https://stype.sopc.club/downloads/stable/{version}/Stype_{version}_aarch64.dmg"
    );
    let manual_url = platform_obj
        .and_then(|p| p.get("manual_download_url").or_else(|| p.get("dmg_url")))
        .and_then(|v| v.as_str())
        .or_else(|| {
            raw_json
                .get("manual_download_url")
                .or_else(|| raw_json.get("dmg_url"))
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(default_dmg);

    (sha256, manual_url)
}

#[cfg(target_os = "macos")]
pub fn strip_macos_quarantine_on_current_bundle() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bundle) = exe
            .ancestors()
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("app"))
        {
            let _ = std::process::Command::new("/usr/bin/xattr")
                .arg("-cr")
                .arg(bundle)
                .status();
            log::info!("[updater] stripped com.apple.quarantine xattr on {:?}", bundle);
        }
    }
}

#[tauri::command]
pub async fn updater_check(
    app: AppHandle,
    coord: State<'_, Arc<Coordinator>>,
    runtime: State<'_, Arc<UpdaterRuntimeState>>,
    silent: Option<bool>,
) -> Result<UpdaterCheckResult, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let active_task = coord.active_foreground_task_summary();

    // 用户关闭「自动检查更新」时，后台静默检查直接短路返回，零网络请求、零打扰；手动点击检查不受限制
    if silent == Some(true) && !coord.prefs().get().auto_check_updates {
        return Ok(UpdaterCheckResult {
            available: false,
            current_version,
            version: None,
            notes: None,
            pub_date: None,
            download_url: None,
            expected_sha256: None,
            installability: inspect_current_installability(None),
            active_foreground_task: active_task,
        });
    }

    let builder = app
        .updater_builder()
        .pubkey(HARDCODED_UPDATER_PUBKEY_B64)
        .timeout(Duration::from_secs(UPDATER_CHECK_TIMEOUT_SECS));

    let updater = builder.build().map_err(|e| format!("初始化更新器失败: {e}"))?;
    let checked = updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?;

    {
        let mut persisted = load_persisted_state();
        persisted.last_checked_at = Some(Utc::now().to_rfc3339());
        save_persisted_state(&persisted);
    }

    let Some(update) = checked else {
        *runtime.pending.lock() = None;
        return Ok(UpdaterCheckResult {
            available: false,
            current_version,
            version: None,
            notes: None,
            pub_date: None,
            download_url: None,
            expected_sha256: None,
            installability: inspect_current_installability(None),
            active_foreground_task: active_task,
        });
    };

    let version = update.version.clone();
    let notes = update
        .body
        .clone()
        .or_else(|| {
            update
                .raw_json
                .get("notes")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
        })
        .filter(|s| !s.trim().is_empty());
    let pub_date = update
        .raw_json
        .get("pub_date")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .or_else(|| update.date.map(|d| d.to_string()));
    let (expected_sha256, manual_download_url) =
        extract_manifest_metadata(&update.raw_json, &update.target, &version);
    let installability = inspect_current_installability(Some(&manual_download_url));
    let download_url = Some(update.download_url.to_string());

    *runtime.pending.lock() = Some(PendingUpdateSession {
        update,
        expected_sha256: expected_sha256.clone(),
        notes: notes.clone(),
        pub_date: pub_date.clone(),
        manual_download_url,
    });

    Ok(UpdaterCheckResult {
        available: true,
        current_version,
        version: Some(version),
        notes,
        pub_date,
        download_url,
        expected_sha256,
        installability,
        active_foreground_task: active_task,
    })
}

#[tauri::command]
pub async fn updater_download_and_install(
    app: AppHandle,
    coord: State<'_, Arc<Coordinator>>,
    runtime: State<'_, Arc<UpdaterRuntimeState>>,
) -> Result<UpdaterInstallResult, String> {
    // 克隆会话而非提前 take：若弱网中途下载中断，用户可直接点击重试而无需重新拉取清单
    let session = {
        let slot = runtime.pending.lock();
        slot.clone()
            .ok_or_else(|| "当前没有待安装的更新任务，请先重新检查更新".to_string())?
    };

    let installability = inspect_current_installability(Some(&session.manual_download_url));
    if !installability.can_in_place_update {
        let reason = installability
            .readonly_reason
            .unwrap_or_else(|| "当前安装目录只读或权限不足，请手动下载安装包升级。".into());
        return Err(format!("READONLY_INSTALL_TARGET::{reason}"));
    }

    let version = session.update.version.clone();
    let app_for_progress = app.clone();
    let version_for_progress = version.clone();
    let mut accumulated: u64 = 0;

    let _ = app.emit(
        "updater:progress",
        UpdaterProgressPayload {
            phase: "downloading".into(),
            version: version.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: Some(0),
        },
    );

    let bytes = session
        .update
        .download(
            move |chunk_len, content_len| {
                accumulated = accumulated.saturating_add(chunk_len as u64);
                let pct = content_len
                    .filter(|&total| total > 0)
                    .map(|total| ((accumulated.saturating_mul(100)) / total).min(100) as u8);
                let _ = app_for_progress.emit(
                    "updater:progress",
                    UpdaterProgressPayload {
                        phase: "downloading".into(),
                        version: version_for_progress.clone(),
                        downloaded_bytes: accumulated,
                        total_bytes: content_len,
                        percent: pct,
                    },
                );
            },
            || {},
        )
        .await
        .map_err(|e| format!("下载更新包或签名初验失败: {e}"))?;

    let _ = app.emit(
        "updater:progress",
        UpdaterProgressPayload {
            phase: "verifying".into(),
            version: version.clone(),
            downloaded_bytes: bytes.len() as u64,
            total_bytes: Some(bytes.len() as u64),
            percent: Some(100),
        },
    );

    // 显式执行 Ed25519 非对称签名 + SHA-256 哈希双重校验
    let (actual_sha256, sha256_verified) = verify_ed25519_and_sha256(
        &bytes,
        &session.update.signature,
        session.expected_sha256.as_deref(),
    )
    .map_err(|e| e.to_string())?;

    // 安装替换前释放后台 TTS 子进程、本地模型 mmap 与 SQLite WAL 锁，避免文件占用导致替换失败
    coord.quiesce_before_update_install().await;

    let _ = app.emit(
        "updater:progress",
        UpdaterProgressPayload {
            phase: "installing".into(),
            version: version.clone(),
            downloaded_bytes: bytes.len() as u64,
            total_bytes: Some(bytes.len() as u64),
            percent: Some(100),
        },
    );

    let update_for_install = session.update.clone();
    tauri::async_runtime::spawn_blocking(move || update_for_install.install(&bytes))
        .await
        .map_err(|e| format!("安装线程异常: {e}"))?
        .map_err(|e| format!("替换安装更新包失败: {e}"))?;

    #[cfg(target_os = "macos")]
    strip_macos_quarantine_on_current_bundle();

    // 记录待在新版本首次启动时弹出的 Release Notes
    {
        let mut persisted = load_persisted_state();
        persisted.pending_post_update_notes = Some(PostUpdateReleaseNotes {
            version: version.clone(),
            previous_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            notes: session
                .notes
                .clone()
                .unwrap_or_else(|| format!("Stype 已成功升级至 v{version}。")),
            pub_date: session.pub_date.clone(),
        });
        save_persisted_state(&persisted);
    }

    *runtime.pending.lock() = None;
    *runtime.ready_to_restart_version.lock() = Some(version.clone());

    let _ = app.emit(
        "updater:progress",
        UpdaterProgressPayload {
            phase: "readyToRestart".into(),
            version: version.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: Some(100),
        },
    );

    Ok(UpdaterInstallResult {
        version,
        sha256: actual_sha256,
        sha256_verified,
        ed25519_verified: true,
        active_foreground_task: coord.active_foreground_task_summary(),
    })
}

#[tauri::command]
pub async fn updater_confirm_restart(
    app: AppHandle,
    coord: State<'_, Arc<Coordinator>>,
) -> Result<(), String> {
    coord.quiesce_for_final_restart().await;
    #[cfg(target_os = "macos")]
    strip_macos_quarantine_on_current_bundle();
    app.restart();
}

/// 启动时调用：检查当前运行版本是否刚完成升级，若是则返回本次升级的 Release Notes。
#[tauri::command]
pub async fn updater_consume_post_update_notes() -> Option<PostUpdateReleaseNotes> {
    let current_ver = env!("CARGO_PKG_VERSION").to_string();
    let mut state = load_persisted_state();

    // 1. 优先消费应用内自动更新写入的精确 Release Notes
    if let Some(pending) = state.pending_post_update_notes.clone() {
        if pending.version == current_ver && state.acknowledged_notes_version != current_ver {
            state.last_seen_version = current_ver;
            save_persisted_state(&state);
            return Some(pending);
        }
    }

    // 2. 首次全新安装：静默记录当前版本号，不打扰新用户
    if state.last_seen_version.is_empty() {
        state.last_seen_version = current_ver;
        save_persisted_state(&state);
        return None;
    }

    // 3. 通过外部安装包覆盖升级到了新版本：尝试拉取线上 latest.json 的 notes，失败则回退内置更新说明
    if state.last_seen_version != current_ver && state.acknowledged_notes_version != current_ver {
        let prev = state.last_seen_version.clone();
        state.last_seen_version = current_ver.clone();
        let fetched_notes = fetch_remote_release_notes_best_effort(&current_ver).await;
        let payload = PostUpdateReleaseNotes {
            version: current_ver,
            previous_version: Some(prev),
            notes: fetched_notes.unwrap_or_else(|| BUILTIN_CURRENT_RELEASE_NOTES.to_string()),
            pub_date: None,
        };
        state.pending_post_update_notes = Some(payload.clone());
        save_persisted_state(&state);
        return Some(payload);
    }

    None
}

#[tauri::command]
pub fn updater_ack_post_update_notes(version: String) {
    let mut state = load_persisted_state();
    state.acknowledged_notes_version = version;
    state.pending_post_update_notes = None;
    save_persisted_state(&state);
}

async fn fetch_remote_release_notes_best_effort(expected_version: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
        .ok()?;
    let resp = client.get(PRIMARY_UPDATER_ENDPOINT).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let ver = json.get("version")?.as_str()?.trim();
    if ver != expected_version {
        return None;
    }
    json.get("notes")
        .and_then(|n| n.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardcoded_pubkey_matches_tauri_conf_json_exactly() {
        let raw_conf = include_str!("../tauri.conf.json");
        let parsed: serde_json::Value =
            serde_json::from_str(raw_conf).expect("valid tauri.conf.json");
        let conf_pubkey = parsed["plugins"]["updater"]["pubkey"]
            .as_str()
            .expect("plugins.updater.pubkey present");
        assert_eq!(HARDCODED_UPDATER_PUBKEY_B64, conf_pubkey);

        let endpoints = parsed["plugins"]["updater"]["endpoints"]
            .as_array()
            .expect("endpoints array");
        let first_ep = endpoints[0].as_str().expect("first endpoint string");
        assert_eq!(first_ep, PRIMARY_UPDATER_ENDPOINT);

        let decoded_box = base64::engine::general_purpose::STANDARD
            .decode(HARDCODED_UPDATER_PUBKEY_B64)
            .expect("valid pubkey base64");
        let box_str = std::str::from_utf8(&decoded_box).expect("utf8 pubkey box");
        minisign_verify::PublicKey::decode(box_str).expect("valid minisign Ed25519 public key");
    }

    #[test]
    fn classifies_readonly_dmg_and_translocation_paths_accurately() {
        let dmg = classify_exe_installability(
            Path::new("/Volumes/Stype/Stype.app/Contents/MacOS/openless"),
            "https://stype.sopc.club/test.dmg",
        );
        #[cfg(target_os = "macos")]
        {
            assert!(!dmg.can_in_place_update);
            assert_eq!(dmg.readonly_kind, Some(ReadOnlyFallbackKind::MountedDmg));
            assert_eq!(dmg.manual_download_url, "https://stype.sopc.club/test.dmg");

            let translocated = classify_exe_installability(
                Path::new(
                    "/private/var/folders/xx/yy/T/AppTranslocation/1234/d/Stype.app/Contents/MacOS/openless",
                ),
                "",
            );
            assert!(!translocated.can_in_place_update);
            assert_eq!(
                translocated.readonly_kind,
                Some(ReadOnlyFallbackKind::AppTranslocation)
            );
        }
    }

    #[test]
    fn sha256_and_ed25519_verifier_rejects_invalid_signature_or_tampered_digest() {
        let payload = b"stype-updater-test-payload";
        let actual_hash = sha256_hex(payload);
        assert_eq!(actual_hash.len(), 64);
        let err = verify_ed25519_and_sha256(payload, "invalid-sig", Some(&actual_hash));
        assert!(err.is_err());

        // 验证真实 Tauri CLI minisign 标准测试向量可正常通过 minisign-verify 校验，且篡改 1 字节立即失败
        let test_pub_box = "untrusted comment: minisign public key: A49EF4746FA6E6D7\nRWTX5qZvdPSepDGWg2bz8n6ArQnBMwgQK1geVosorcbLzcunD+KJ+cYe\n";
        let test_sig_box = "untrusted comment: signature from tauri secret key\nRUTX5qZvdPSepPF2zsjvP/L/TQtBLRnWRvaq+4omK1UEugtQp/USrGiI1v762sDy3id3aor7bRC9ETyeot6lMHHrWoZ5hjUM1Qc=\ntrusted comment: timestamp:1791649051\tfile:payload\tversion:2.0.0\nDDq2CLOEl5cQmC2eJRHlnZPVViOZsu1CjpPKQoei4A/XBfkDqGO0B+QMrcrHgEQ5qV3mne75tdFWhJpqUXh9AA==";
        let pk = minisign_verify::PublicKey::decode(test_pub_box).expect("decode test pubkey");
        let sig = minisign_verify::Signature::decode(test_sig_box).expect("decode test sig");
        pk.verify(b"test", &sig, true)
            .expect("tauri pure Ed25519 signature must pass with allow_legacy=true");
        assert!(pk.verify(b"test-tampered", &sig, true).is_err());
    }

    #[test]
    fn live_signed_bundle_manifest_verifies_when_present() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let bundle_dir = manifest_dir.join("target/release/bundle");
        let manifest_path = bundle_dir.join("updater/latest.json");
        let archive_path = bundle_dir.join("macos/Stype.app.tar.gz");
        if !manifest_path.is_file() || !archive_path.is_file() {
            return;
        }
        let raw_manifest = fs::read_to_string(&manifest_path).expect("read updater/latest.json");
        let parsed: serde_json::Value =
            serde_json::from_str(&raw_manifest).expect("parse updater/latest.json");
        let (expected_sha256, manual_url) = extract_manifest_metadata(
            &parsed,
            "darwin-aarch64",
            parsed["version"].as_str().unwrap_or("1.4.0"),
        );
        assert!(
            expected_sha256.as_deref().is_some_and(|h| h.len() == 64),
            "updater/latest.json must expose 64-char sha256"
        );
        assert!(manual_url.starts_with("https://"));

        let signature = parsed["platforms"]["darwin-aarch64"]["signature"]
            .as_str()
            .expect("darwin-aarch64 signature");
        let archive_bytes = fs::read(&archive_path).expect("read Stype.app.tar.gz");
        let (actual_sha256, sha256_verified) =
            verify_ed25519_and_sha256(&archive_bytes, signature, expected_sha256.as_deref())
                .expect("Rust client must verify real signed Stype.app.tar.gz + latest.json");
        assert!(sha256_verified);
        assert_eq!(Some(actual_sha256.as_str()), expected_sha256.as_deref());
    }
}
