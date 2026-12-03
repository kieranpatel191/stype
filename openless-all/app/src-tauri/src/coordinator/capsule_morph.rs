//! Stype 2.0 Morphing Liquid Capsule — State 2 (Surgical Diff Preview),
//! State 3 (X-Ray Attribution & Instant Raw Revert), and In-Place Offline Rescue.
//!
//! Keeps `dictation.rs` clean and decoupled while giving users zero-focus-stealing,
//! first-click-responsive actions directly on the floating capsule window.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{async_runtime, Emitter, LogicalSize, Manager};

use crate::coordinator::{
    emit_capsule, restore_focus_target_if_possible, schedule_capsule_idle, Coordinator, Inner,
};
use crate::coordinator_state::SessionPhase;
use crate::types::{
    CapsuleState, DictationResultCardPayload, DictationSession, InsertStatus,
};

const SURGICAL_PREVIEW_HOLD_MS: u64 = 60_000;
const COMMAND_CARD_HOLD_MS: u64 = 75_000;
const OFFLINE_RESCUE_HOLD_MS: u64 = 14_000;
const XRAY_TOAST_HOLD_MS: u64 = 4_200;
const LEARNED_EDIT_HOLD_MS: u64 = 7_500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CapsuleMorphPayload {
    None,
    #[serde(rename_all = "camelCase")]
    SurgicalDiff {
        session_id: String,
        instruction: String,
        original_text: String,
        proposed_text: String,
        diff: stype_intent::SurgicalDiffPreview,
    },
    #[serde(rename_all = "camelCase")]
    CommandCard {
        session_id: String,
        instruction: String,
        output_text: String,
        citations: Vec<crate::types::WebCitation>,
    },
    #[serde(rename_all = "camelCase")]
    OfflineRescue {
        session_id: String,
        error_title: String,
        duration_ms: u64,
        local_model_ready: bool,
    },
    #[serde(rename_all = "camelCase")]
    XrayToast {
        session_id: String,
        locked_count: usize,
        auto_guarded: bool,
        style_label: String,
        can_revert_raw: bool,
    },
    #[serde(rename_all = "camelCase")]
    LearnedEdit {
        edit_id: String,
        edit_kind: crate::types::StyleEditLearningKind,
        summary: String,
        wrong: Option<String>,
        right: Option<String>,
        app_name: Option<String>,
    },
}

#[derive(Clone)]
pub(super) struct PendingSurgicalEdit {
    pub focus_target: Option<usize>,
    pub front_app_bundle_id: Option<String>,
    pub proposed_text: String,
    pub prepared_session: DictationSession,
    pub prepared_card: DictationResultCardPayload,
}

#[derive(Clone)]
pub(super) struct PendingOfflineRescue {
    pub session_id: String,
    pub focus_target: Option<usize>,
    pub front_app_name: Option<String>,
    pub front_app_bundle_id: Option<String>,
    pub duration_ms: u64,
}

#[derive(Clone)]
pub(super) struct LastReversibleInsert {
    pub session_id: String,
    pub focus_target: Option<usize>,
    pub front_app_bundle_id: Option<String>,
    pub raw_transcript: String,
}

#[derive(Default)]
pub(super) struct CapsuleMorphStore {
    epoch_counter: u64,
    active_hold_epoch: Option<u64>,
    expanded_bounds: bool,
    pub pending_surgical: Option<PendingSurgicalEdit>,
    pub pending_rescue: Option<PendingOfflineRescue>,
    pub last_reversible: Option<LastReversibleInsert>,
}

impl CapsuleMorphStore {
    pub fn next_epoch(&mut self) -> u64 {
        self.epoch_counter = self.epoch_counter.wrapping_add(1).max(1);
        self.epoch_counter
    }

    pub fn is_holding_capsule_open(&self) -> bool {
        self.active_hold_epoch.is_some()
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded_bounds
    }

    pub fn clear_all(&mut self) -> bool {
        let was_expanded = self.expanded_bounds;
        self.active_hold_epoch = None;
        self.expanded_bounds = false;
        self.pending_surgical = None;
        self.pending_rescue = None;
        was_expanded
    }
}

pub(super) fn sync_capsule_morph_window_bounds(inner: &Arc<Inner>, expanded: bool) {
    let Some(app) = inner.app.lock().clone() else {
        return;
    };
    let inner_for_main = Arc::clone(inner);
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = app_for_main.get_webview_window("capsule") else {
            return;
        };
        let policy = inner_for_main.prefs.get().capsule_monitor_policy;
        let Some(monitor) = crate::resolve_capsule_monitor(&window, policy).ok().flatten() else {
            return;
        };
        let (width, height, bottom_inset) = morph_bounds_for_platform(expanded);
        let _ = window.set_size(LogicalSize::new(width, height));

        let scale = monitor.scale_factor();
        let mon_pos = monitor.position();
        let mon_size = monitor.size();
        let phys_w = (width * scale).round() as i32;
        let phys_h = (height * scale).round() as i32;
        let bottom_phys = (bottom_inset * scale).round() as i32;
        let phys_x = mon_pos.x + ((mon_size.width as i32 - phys_w) / 2);
        let phys_y = mon_pos.y + (mon_size.height as i32 - phys_h - bottom_phys).max(0);
        let _ = window.set_position(tauri::PhysicalPosition::new(phys_x, phys_y));
        // Invalidate cached layout so normal positioning refreshes cleanly afterwards
        *inner_for_main.capsule_layout.lock() = None;
    });
}

fn morph_bounds_for_platform(expanded: bool) -> (f64, f64, f64) {
    #[cfg(target_os = "windows")]
    {
        if expanded {
            (468.0, 292.0, 12.0)
        } else {
            (220.0, 84.0, 12.0)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if expanded {
            (560.0, 326.0, 0.0)
        } else {
            (560.0, 168.0, 0.0)
        }
    }
}

pub(super) fn emit_morph_payload(inner: &Arc<Inner>, payload: &CapsuleMorphPayload) {
    if let Some(app) = inner.app.lock().clone() {
        let _ = app.emit_to("capsule", "capsule:morph", payload);
        let _ = app.emit_to("main", "capsule:morph", payload);
    }
}

pub(super) fn clear_morph_on_session_start(inner: &Arc<Inner>) {
    let need_shrink = inner.capsule_morph.lock().clear_all();
    if need_shrink {
        sync_capsule_morph_window_bounds(inner, false);
    }
    emit_morph_payload(inner, &CapsuleMorphPayload::None);
}

fn schedule_morph_expiry(inner: &Arc<Inner>, expected_epoch: u64, hold_ms: u64) {
    let inner_clone = Arc::clone(inner);
    async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(hold_ms)).await;
        let expired = {
            let mut store = inner_clone.capsule_morph.lock();
            if store.active_hold_epoch == Some(expected_epoch) {
                store.clear_all();
                true
            } else {
                false
            }
        };
        if expired {
            sync_capsule_morph_window_bounds(&inner_clone, false);
            emit_morph_payload(&inner_clone, &CapsuleMorphPayload::None);
            if inner_clone.state.lock().phase == SessionPhase::Idle {
                emit_capsule(&inner_clone, CapsuleState::Idle, 0.0, 0, None, None);
            }
        }
    });
}

pub(super) fn present_surgical_diff_preview(
    inner: &Arc<Inner>,
    focus_target: Option<usize>,
    front_app_bundle_id: Option<String>,
    instruction: String,
    original_text: String,
    proposed_text: String,
    prepared_session: DictationSession,
    prepared_card: DictationResultCardPayload,
) {
    let diff = stype_intent::compute_surgical_diff(&original_text, &proposed_text);
    let session_id = prepared_session.id.clone();
    let epoch = {
        let mut store = inner.capsule_morph.lock();
        let ep = store.next_epoch();
        store.active_hold_epoch = Some(ep);
        store.expanded_bounds = true;
        store.pending_rescue = None;
        store.pending_surgical = Some(PendingSurgicalEdit {
            focus_target,
            front_app_bundle_id,
            proposed_text: proposed_text.clone(),
            prepared_session,
            prepared_card,
        });
        ep
    };

    sync_capsule_morph_window_bounds(inner, true);
    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        0,
        Some("✦ 预览改写对比 · 确认后替换".to_string()),
        Some(proposed_text.chars().count() as u32),
    );
    emit_morph_payload(
        inner,
        &CapsuleMorphPayload::SurgicalDiff {
            session_id,
            instruction,
            original_text,
            proposed_text,
            diff,
        },
    );
    schedule_morph_expiry(inner, epoch, SURGICAL_PREVIEW_HOLD_MS);
}

pub(super) fn present_command_card_preview(
    inner: &Arc<Inner>,
    focus_target: Option<usize>,
    front_app_bundle_id: Option<String>,
    instruction: String,
    output_text: String,
    citations: Vec<crate::types::WebCitation>,
    prepared_session: DictationSession,
    prepared_card: DictationResultCardPayload,
) {
    let session_id = prepared_session.id.clone();
    let epoch = {
        let mut store = inner.capsule_morph.lock();
        let ep = store.next_epoch();
        store.active_hold_epoch = Some(ep);
        store.expanded_bounds = true;
        store.pending_rescue = None;
        store.pending_surgical = Some(PendingSurgicalEdit {
            focus_target,
            front_app_bundle_id,
            proposed_text: output_text.clone(),
            prepared_session,
            prepared_card,
        });
        ep
    };

    sync_capsule_morph_window_bounds(inner, true);
    let msg = if citations.is_empty() {
        "✦ AI 生成就绪 · 确认后填入光标".to_string()
    } else {
        format!("✦ 已联网参考 {} 处来源 · 可净文填入", citations.len())
    };
    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        0,
        Some(msg),
        Some(output_text.chars().count() as u32),
    );
    emit_morph_payload(
        inner,
        &CapsuleMorphPayload::CommandCard {
            session_id,
            instruction,
            output_text,
            citations,
        },
    );
    schedule_morph_expiry(inner, epoch, COMMAND_CARD_HOLD_MS);
}

pub(super) fn present_learned_edit_toast(
    inner: &Arc<Inner>,
    edit: crate::types::ObservedPostInsertEdit,
) {
    let epoch = {
        let mut store = inner.capsule_morph.lock();
        if store.pending_surgical.is_some() || store.pending_rescue.is_some() {
            return;
        }
        let ep = store.next_epoch();
        store.active_hold_epoch = Some(ep);
        store.expanded_bounds = false;
        ep
    };

    emit_capsule(
        inner,
        CapsuleState::Done,
        0.0,
        0,
        Some("💡 检测到改字 · 可一键记入词库".to_string()),
        None,
    );
    emit_morph_payload(
        inner,
        &CapsuleMorphPayload::LearnedEdit {
            edit_id: edit.id,
            edit_kind: edit.candidate.kind,
            summary: edit.candidate.summary,
            wrong: edit.candidate.wrong,
            right: edit.candidate.right,
            app_name: edit.app_name,
        },
    );
    schedule_morph_expiry(inner, epoch, LEARNED_EDIT_HOLD_MS);
}

pub(super) fn present_offline_rescue(
    inner: &Arc<Inner>,
    session_id: String,
    focus_target: Option<usize>,
    front_app_name: Option<String>,
    front_app_bundle_id: Option<String>,
    duration_ms: u64,
    error_title: &str,
) {
    let local_model_ready = is_any_local_offline_model_ready();
    let epoch = {
        let mut store = inner.capsule_morph.lock();
        let ep = store.next_epoch();
        store.active_hold_epoch = Some(ep);
        store.expanded_bounds = true;
        store.pending_surgical = None;
        store.pending_rescue = Some(PendingOfflineRescue {
            session_id: session_id.clone(),
            focus_target,
            front_app_name,
            front_app_bundle_id,
            duration_ms,
        });
        ep
    };

    sync_capsule_morph_window_bounds(inner, true);
    emit_morph_payload(
        inner,
        &CapsuleMorphPayload::OfflineRescue {
            session_id,
            error_title: error_title.to_string(),
            duration_ms,
            local_model_ready,
        },
    );
    schedule_morph_expiry(inner, epoch, OFFLINE_RESCUE_HOLD_MS);
}

pub(super) fn present_xray_toast(
    inner: &Arc<Inner>,
    session_id: String,
    focus_target: Option<usize>,
    front_app_bundle_id: Option<String>,
    raw_transcript: String,
    inserted_text: String,
    locked_count: usize,
    auto_guarded: bool,
    style_label: String,
) {
    let can_revert_raw = !raw_transcript.trim().is_empty()
        && raw_transcript.trim() != inserted_text.trim();
    if locked_count == 0 && !auto_guarded && !can_revert_raw {
        return;
    }

    let epoch = {
        let mut store = inner.capsule_morph.lock();
        let ep = store.next_epoch();
        store.active_hold_epoch = Some(ep);
        store.expanded_bounds = false;
        store.last_reversible = Some(LastReversibleInsert {
            session_id: session_id.clone(),
            focus_target,
            front_app_bundle_id,
            raw_transcript,
        });
        ep
    };

    emit_morph_payload(
        inner,
        &CapsuleMorphPayload::XrayToast {
            session_id,
            locked_count,
            auto_guarded,
            style_label,
            can_revert_raw,
        },
    );
    schedule_morph_expiry(inner, epoch, XRAY_TOAST_HOLD_MS);
}

fn is_any_local_offline_model_ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::asr::local::models::ModelId::all()
            .iter()
            .any(|&id| crate::asr::local::models::is_downloaded(id))
    }
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        false
    }
}

fn insert_text_into_captured_target(
    inner: &Arc<Inner>,
    focus_target: Option<usize>,
    front_app_bundle_id: Option<&str>,
    text: &str,
) -> InsertStatus {
    let focus_ready = restore_focus_target_if_possible(focus_target);
    let prefs = inner.prefs.get();
    inner.live_clipboard.lock().note_self_clipboard_write(text);
    if focus_ready {
        #[cfg(target_os = "macos")]
        {
            return inner.inserter.insert_macos_with_ax_preference(
                text,
                prefs.restore_clipboard_after_paste,
                prefs.macos_ax_direct_insert_enabled,
                front_app_bundle_id,
                prefs.paste_shortcut,
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = front_app_bundle_id;
            return inner.inserter.insert(
                text,
                prefs.restore_clipboard_after_paste,
                prefs.paste_shortcut,
            );
        }
    }
    inner.inserter.copy_fallback(text)
}

impl Coordinator {
    pub async fn capsule_apply_surgical_edit(&self) -> Result<String, String> {
        let pending = {
            let mut store = self.inner.capsule_morph.lock();
            let item = store
                .pending_surgical
                .take()
                .ok_or_else(|| "当前没有待确认的选区改写预览".to_string())?;
            store.clear_all();
            item
        };
        sync_capsule_morph_window_bounds(&self.inner, false);
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);

        let status = insert_text_into_captured_target(
            &self.inner,
            pending.focus_target,
            pending.front_app_bundle_id.as_deref(),
            &pending.proposed_text,
        );

        let mut session = pending.prepared_session;
        session.insert_status = status;
        let mut card = pending.prepared_card;
        card.insert_status = status;

        let _ = self
            .inner
            .history
            .append_with_retention(session, self.inner.prefs.get().history_retention_days);
        super::dictation::emit_result_card(&self.inner, card);

        let chars = pending.proposed_text.chars().count() as u32;
        let done_msg = match status {
            InsertStatus::Inserted | InsertStatus::PasteSent => format!("✓ 已替换 {chars} 字"),
            _ => "✓ 已复制改写稿（⌘V 粘贴）".to_string(),
        };
        emit_capsule(
            &self.inner,
            CapsuleState::Done,
            0.0,
            0,
            Some(done_msg),
            Some(chars),
        );
        schedule_capsule_idle(&self.inner, 1300);
        Ok(pending.proposed_text)
    }

    pub fn capsule_discard_surgical_edit(&self) {
        let was_expanded = self.inner.capsule_morph.lock().clear_all();
        if was_expanded {
            sync_capsule_morph_window_bounds(&self.inner, false);
        }
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);
        emit_capsule(&self.inner, CapsuleState::Cancelled, 0.0, 0, None, None);
        schedule_capsule_idle(&self.inner, 900);
    }

    /// 连续口述微调：将当前 `proposed_text` 作为新一轮上下文锚点，无需重新框选原文，直接开口说“再简短一半”！
    pub async fn capsule_refine_surgical_edit(&self) -> Result<(), String> {
        let pending = {
            let mut store = self.inner.capsule_morph.lock();
            let item = store
                .pending_surgical
                .take()
                .ok_or_else(|| "当前没有可继续微调的改写草稿".to_string())?;
            store.clear_all();
            item
        };
        sync_capsule_morph_window_bounds(&self.inner, false);
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);

        let _ = restore_focus_target_if_possible(pending.focus_target);
        self.inner.command_modifier_pending.store(true, Ordering::SeqCst);
        self.start_dictation().await?;
        // 覆盖注入上一轮生成草稿作为继续微调基线（即使用户焦点选区尚未落盘）
        *self.inner.active_dictation_selection.lock() = Some(pending.proposed_text);
        self.inner
            .active_selection_attached
            .store(true, Ordering::SeqCst);
        Ok(())
    }

    /// 断网/超时现场一键离线重识别：读取本机 AudioVault 刚刚落盘的 WAV，调用端侧离线引擎直接救回并上屏！
    pub async fn capsule_offline_rescue_retry(&self) -> Result<String, String> {
        let rescue = {
            let mut store = self.inner.capsule_morph.lock();
            let item = store
                .pending_rescue
                .take()
                .ok_or_else(|| "当前没有待抢救的离线录音".to_string())?;
            store.clear_all();
            item
        };
        sync_capsule_morph_window_bounds(&self.inner, false);
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);

        emit_capsule(
            &self.inner,
            CapsuleState::Transcribing,
            0.0,
            rescue.duration_ms,
            Some("⚡ 正在使用本机离线引擎重识别…".to_string()),
            None,
        );

        let wav_path = crate::persistence::recording_path_for_session(&rescue.session_id)
            .map_err(|e| e.to_string())?;
        if !wav_path.is_file() {
            emit_capsule(
                &self.inner,
                CapsuleState::Error,
                0.0,
                0,
                Some("未找到本地录音缓存".to_string()),
                None,
            );
            schedule_capsule_idle(&self.inner, 1600);
            return Err("未找到本地录音缓存".into());
        }
        let wav_bytes = tokio::fs::read(&wav_path)
            .await
            .map_err(|e| format!("读取本地录音失败: {e}"))?;
        let (pcm_bytes, _, _) = stype_audio::decode_wav_pcm16le(&wav_bytes)
            .map_err(|e| format!("解析本地 WAV 失败: {e}"))?;

        let raw_res =
            super::dictation::retranscribe_pcm_bytes_prefer_offline(&self.inner, &pcm_bytes)
                .await?;
        let raw_text = raw_res.text.trim().to_string();
        if raw_text.is_empty() {
            emit_capsule(
                &self.inner,
                CapsuleState::Error,
                0.0,
                0,
                Some("离线重识别未检出语音".to_string()),
                None,
            );
            schedule_capsule_idle(&self.inner, 1600);
            return Err("离线重识别未检出有效语音".into());
        }

        let vocab_entries = self.inner.vocab.list().unwrap_or_default();
        let (corrected, _) = super::dictation::apply_personal_term_corrections_to_text(
            &raw_text,
            &vocab_entries,
            rescue.front_app_name.as_deref(),
            rescue.front_app_bundle_id.as_deref(),
        );

        let status = insert_text_into_captured_target(
            &self.inner,
            rescue.focus_target,
            rescue.front_app_bundle_id.as_deref(),
            &corrected,
        );
        let _ = self
            .inner
            .history
            .update_final_text(&rescue.session_id, &corrected);

        let chars = corrected.chars().count() as u32;
        let done_msg = match status {
            InsertStatus::Inserted | InsertStatus::PasteSent => {
                format!("⚡ 离线抢救已上屏 ({chars}字)")
            }
            _ => format!("⚡ 离线抢救已复制 ({chars}字 · ⌘V粘贴)"),
        };
        emit_capsule(
            &self.inner,
            CapsuleState::Done,
            0.0,
            rescue.duration_ms,
            Some(done_msg),
            Some(chars),
        );
        schedule_capsule_idle(&self.inner, 1600);
        Ok(corrected)
    }

    /// X-Ray 透视签一键退回原话：当用户觉得润色稿不如原话自然时，当场一键恢复口述原文（并复制到剪贴板保底）。
    pub fn capsule_revert_xray_to_raw(&self) -> Result<String, String> {
        let rev = {
            let mut store = self.inner.capsule_morph.lock();
            let item = store
                .last_reversible
                .take()
                .ok_or_else(|| "当前没有可回退的上屏记录".to_string())?;
            store.clear_all();
            item
        };
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);

        let raw_clean = rev.raw_transcript.trim().to_string();
        if raw_clean.is_empty() {
            return Err("原文为空".into());
        }

        // 先尝试对原目标发送 Cmd+Z / Ctrl+Z 撤销刚刚的润色插入，再写入纯原文；若焦点已切走则安全写入剪贴板
        let focus_ready = restore_focus_target_if_possible(rev.focus_target);
        if focus_ready {
            let _ = self.inner.inserter.simulate_undo_shortcut();
            std::thread::sleep(Duration::from_millis(45));
        }
        let status = insert_text_into_captured_target(
            &self.inner,
            rev.focus_target,
            rev.front_app_bundle_id.as_deref(),
            &raw_clean,
        );
        let _ = self
            .inner
            .history
            .update_final_text(&rev.session_id, &raw_clean);

        let msg = match status {
            InsertStatus::Inserted | InsertStatus::PasteSent => "↩ 已退回口述原话".to_string(),
            _ => "↩ 原话已复制（⌘V 粘贴）".to_string(),
        };
        emit_capsule(
            &self.inner,
            CapsuleState::Done,
            0.0,
            0,
            Some(msg),
            Some(raw_clean.chars().count() as u32),
        );
        schedule_capsule_idle(&self.inner, 1400);
        Ok(raw_clean)
    }

    /// 上屏后 8 秒改字观测胶囊直通入库：一键把手工纠正的词条同时写入个人词典（热词+同音索引）与纠错规则！
    pub fn capsule_accept_learned_edit(&self, edit_id: String) -> Result<String, String> {
        let found = {
            let mut learner = self.inner.post_insert_learning.lock();
            let item = learner
                .list()
                .into_iter()
                .find(|e| e.id == edit_id)
                .ok_or_else(|| "该改字学习建议已过期或已处理".to_string())?;
            let _ = learner.dismiss(&edit_id);
            item
        };
        crate::coordinator::emit_style_learning_updated(&self.inner);

        let was_expanded = self.inner.capsule_morph.lock().clear_all();
        if was_expanded {
            sync_capsule_morph_window_bounds(&self.inner, false);
        }
        emit_morph_payload(&self.inner, &CapsuleMorphPayload::None);

        let cand = found.candidate;
        let toast = match cand.kind {
            crate::types::StyleEditLearningKind::Replacement => {
                let wrong = cand.wrong.unwrap_or_default().trim().to_string();
                let right = cand.right.unwrap_or_default().trim().to_string();
                if right.is_empty() {
                    return Err("目标词条为空".into());
                }
                if !wrong.is_empty() && wrong != right {
                    let _ = self.inner.correction_rules.add(wrong.clone(), right.clone());
                }
                let wrong_vec = if wrong.is_empty() {
                    Vec::new()
                } else {
                    vec![wrong]
                };
                let app_vec = cand
                    .scope_app
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| vec![s.to_string()])
                    .unwrap_or_default();
                // Ignore duplicate error if already in dictionary; correction rule still applies
                let _ = self.inner.vocab.add(
                    right.clone(),
                    Some("改字自动学习".into()),
                    Vec::new(),
                    wrong_vec,
                    app_vec,
                    crate::types::TermPriority::Normal,
                );
                format!("✓ 已记入词库：{right}")
            }
            crate::types::StyleEditLearningKind::BlockedExpression => {
                if let Some(blocked) = cand.blocked.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    if let Ok(mut profile) = self.inner.style_memory.get() {
                        profile.enabled = true;
                        if !profile.blocked_expressions.contains(&blocked) {
                            profile.blocked_expressions.push(blocked.clone());
                        }
                        let _ = self.inner.style_memory.save(profile);
                    }
                    format!("✓ 已记住禁用表达：{blocked}")
                } else {
                    "✓ 已记入表达习惯".to_string()
                }
            }
            crate::types::StyleEditLearningKind::ScopedAppHabit => {
                if let Ok(mut profile) = self.inner.style_memory.get() {
                    profile.enabled = true;
                    let summary = cand.summary.trim().to_string();
                    if !summary.is_empty() && !profile.global_summary.contains(&summary) {
                        if profile.global_summary.trim().is_empty() {
                            profile.global_summary = summary;
                        } else {
                            profile.global_summary = format!("{}\n{}", profile.global_summary.trim(), summary);
                        }
                    }
                    let _ = self.inner.style_memory.save(profile);
                }
                "✓ 已记入表达习惯".to_string()
            }
        };

        emit_capsule(
            &self.inner,
            CapsuleState::Done,
            0.0,
            0,
            Some(toast.clone()),
            None,
        );
        schedule_capsule_idle(&self.inner, 1300);
        Ok(toast)
    }
}
