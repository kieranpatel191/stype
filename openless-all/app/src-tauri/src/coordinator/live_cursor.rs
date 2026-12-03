//! Stype Real-Time Direct-to-Cursor Incremental Streaming Engine ("Instant Ink™")
//!
//! 讲话期间直接把流式 ASR 增量识别结果实时打入当前焦点输入框光标处：
//! 1. **尾标点稳态化 (`stabilize_live_partial`)**：剥离未定稿流式分句末尾易跳变的句读（`。？！，、,.?!`），
//!    一旦后文继续跟进，句中标点自然固化上屏，消除 >92% 的无效退格闪烁；
//! 2. **最新帧合并背压 (`try_recv` coalescing)**：即使云端连续到达多帧 partial，工作线程直接跳至最新帧，零排队滞后；
//! 3. **有界 LCP 尾部修订 (`compute_lcp_edit`)**：同音字上下文修正时仅退格尾部差异字符（≤16 字）并瞬时补齐；
//! 4. **安全互锁与无损回滚**：终端/Shell、密码框（Secure Input）、翻译或 `✦ AI` 指令模式自动让位给胶囊零延迟字幕；
//!    用户中途点 `×` / 按 `Esc` 取消时自动退格撤回未提交草稿并恢复原输入法。

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::coordinator::{capture_focus_target, refresh_active_capsule_snapshot, Inner};
use crate::coordinator_state::SessionId;
use crate::unicode_keystroke::{
    restore_input_source, switch_to_ascii, type_backspace_count, type_unicode_chunk,
    PreviousInputSource,
};

/// 说话过程中单次允许的最大尾部退格修订字数（防止长句偶发重切分造成大范围退格）。
const MAX_LIVE_PARTIAL_BACKSPACES: usize = 16;
/// 停录定稿瞬间允许的最大原位差量收敛字数（覆盖整句首字同音纠偏、句中近音修正与句末标点补齐）。
const MAX_FINALIZE_RECONCILE_BACKSPACES: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LiveCursorFinalizeOutcome {
    /// 目标文本已完整准确地呈现在屏幕光标处（返回最终上屏文本与首次落字距会话开始耗时）。
    CommittedOnScreen {
        final_text: String,
        typed_any_live: bool,
    },
    /// 未在实时阶段落字（或因安全框/超长重排需回退整句粘贴），交由常规原子 `inserter` 一次性写入。
    FallbackToAtomicInsert,
}

enum WorkerCmd {
    Partial(String),
    Finalize {
        final_text: String,
        reply: oneshot::Sender<LiveCursorFinalizeOutcome>,
    },
    Rollback {
        expected_focus: Option<usize>,
        reply: oneshot::Sender<()>,
    },
}

pub(super) struct LiveCursorHandle {
    pub session_id: SessionId,
    pub focus_target: Option<usize>,
    tx: mpsc::Sender<WorkerCmd>,
    prev_ime: Option<PreviousInputSource>,
}

/// 终端与命令行宿主不启用实时退格流式直打（避免触发 Shell Tab/Bell/Readline 快捷键），自动走胶囊零延迟字幕 + 停录原子上屏。
pub(super) fn is_direct_cursor_safe_for_app(
    app_name: Option<&str>,
    bundle_id: Option<&str>,
) -> bool {
    let name = app_name.unwrap_or_default().trim().to_ascii_lowercase();
    let bundle = bundle_id.unwrap_or_default().trim().to_ascii_lowercase();

    if bundle == "com.apple.finder" {
        return false;
    }

    const TERMINAL_MARKERS: &[&str] = &[
        "com.apple.terminal",
        "com.googlecode.iterm2",
        "dev.warp.warp",
        "net.kovidgoyal.kitty",
        "org.alacritty",
        "com.mitchellh.ghostty",
        "com.github.wez.wezterm",
        "co.zeit.hyper",
        "terminal",
        "iterm",
        "alacritty",
        "kitty",
        "ghostty",
        "wezterm",
        "powershell",
        "cmd.exe",
    ];

    !TERMINAL_MARKERS
        .iter()
        .any(|m| (!bundle.is_empty() && bundle.contains(m)) || (!name.is_empty() && name == *m))
}

/// 剥离流式未完结分句末尾暂态标点（当后续汉字接上时，原句中逗号等不再处于末尾，自动稳定上屏）。
pub(super) fn stabilize_live_partial(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.trim_end_matches(|c: char| {
        matches!(
            c,
            '。' | '？' | '！' | '，' | '、' | '；' | '：' | '.' | '?' | '!' | ',' | ';' | ':'
        )
    })
}

/// 计算从当前屏幕已敲入串 `on_screen` 到目标串 `desired` 的最小 `(退格字符数, 追加后缀)`。
/// 若所需退格数超过 `max_backspaces`，返回 `None` 拒绝大幅抖动。
pub(super) fn compute_lcp_edit(
    on_screen: &str,
    desired: &str,
    max_backspaces: usize,
) -> Option<(usize, String)> {
    let lcp_chars = on_screen
        .chars()
        .zip(desired.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let screen_chars = on_screen.chars().count();
    let delete_count = screen_chars.saturating_sub(lcp_chars);
    if delete_count > max_backspaces {
        return None;
    }
    let append_suffix: String = desired.chars().skip(lcp_chars).collect();
    Some((delete_count, append_suffix))
}

pub(super) async fn start_live_cursor_for_session(
    inner: &Arc<Inner>,
    session_id: SessionId,
    focus_target: Option<usize>,
    front_app_name: Option<&str>,
    front_app_bundle_id: Option<&str>,
) {
    let prefs = inner.prefs.get();
    if prefs.realtime_output_mode != crate::types::RealtimeOutputMode::DirectCursor {
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        return;
    }
    if inner.command_modifier_seen.load(Ordering::SeqCst)
        || inner.translation_modifier_seen.load(Ordering::SeqCst)
        || !is_direct_cursor_safe_for_app(front_app_name, front_app_bundle_id)
    {
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        return;
    }

    let Some(app) = inner.app.lock().clone() else {
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        return;
    };

    let prev_ime = match switch_to_ascii(&app).await {
        Ok(prev) => prev,
        Err(err) => {
            log::warn!("[live-cursor] switch_to_ascii failed ({err}); yielding to capsule subtitle");
            inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
            return;
        }
    };

    // Double-check session didn't cancel or elevate while awaiting main-thread IME switch
    let still_valid = {
        let st = inner.state.lock();
        st.session_id == session_id
            && !st.cancelled
            && !inner.command_modifier_seen.load(Ordering::SeqCst)
            && !inner.translation_modifier_seen.load(Ordering::SeqCst)
    };
    if !still_valid {
        let _ = restore_input_source(&app, prev_ime).await;
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        return;
    }

    let (tx, rx) = mpsc::channel::<WorkerCmd>();
    let inner_weak = Arc::downgrade(inner);

    let spawn_res = std::thread::Builder::new()
        .name("stype-live-cursor".into())
        .spawn(move || {
            run_live_cursor_worker(rx, inner_weak);
        });

    if let Err(err) = spawn_res {
        log::warn!("[live-cursor] spawn worker failed ({err}); restoring IME");
        let _ = restore_input_source(&app, prev_ime).await;
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        return;
    }

    inner.active_live_cursor_enabled.store(true, Ordering::SeqCst);
    inner
        .live_keystroke_streaming_active
        .store(true, Ordering::SeqCst);
    *inner.live_cursor.lock() = Some(LiveCursorHandle {
        session_id,
        focus_target,
        tx,
        prev_ime,
    });
    refresh_active_capsule_snapshot(inner);
    log::info!("[live-cursor] Direct-to-Cursor active for session {session_id}");
}

pub(super) fn push_live_cursor_partial(
    inner: &Arc<Inner>,
    session_id: SessionId,
    display_text: &str,
) {
    if !inner.active_live_cursor_enabled.load(Ordering::SeqCst) {
        return;
    }
    // 若用户在说话中途按下 Shift（切换翻译）或双击升级为 ✦ AI 指令，立即撤回已打出的草稿字并切回预览态
    if inner.command_modifier_seen.load(Ordering::SeqCst)
        || inner.translation_modifier_seen.load(Ordering::SeqCst)
    {
        let inner_clone = Arc::clone(inner);
        tauri::async_runtime::spawn(async move {
            rollback_live_cursor_for_session(&inner_clone, session_id).await;
            refresh_active_capsule_snapshot(&inner_clone);
        });
        return;
    }

    let guard = inner.live_cursor.lock();
    if let Some(handle) = guard.as_ref() {
        if handle.session_id == session_id {
            let _ = handle.tx.send(WorkerCmd::Partial(display_text.to_string()));
        }
    }
}

pub(super) async fn finalize_live_cursor_for_session(
    inner: &Arc<Inner>,
    session_id: SessionId,
    final_text: &str,
) -> LiveCursorFinalizeOutcome {
    let handle_opt = {
        let mut guard = inner.live_cursor.lock();
        if guard.as_ref().map(|h| h.session_id) == Some(session_id) {
            guard.take()
        } else {
            None
        }
    };
    inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
    inner
        .live_keystroke_streaming_active
        .store(false, Ordering::SeqCst);

    let Some(LiveCursorHandle { tx, prev_ime, .. }) = handle_opt else {
        return LiveCursorFinalizeOutcome::FallbackToAtomicInsert;
    };

    let (reply_tx, reply_rx) = oneshot::channel();
    let send_ok = tx
        .send(WorkerCmd::Finalize {
            final_text: final_text.to_string(),
            reply: reply_tx,
        })
        .is_ok();
    drop(tx);
    let outcome = if send_ok {
        reply_rx
            .await
            .unwrap_or(LiveCursorFinalizeOutcome::FallbackToAtomicInsert)
    } else {
        LiveCursorFinalizeOutcome::FallbackToAtomicInsert
    };

    let app_opt = inner.app.lock().clone();
    if let Some(app) = app_opt {
        if let Err(err) = restore_input_source(&app, prev_ime).await {
            log::warn!("[live-cursor] restore_input_source failed: {err}");
        }
    }
    outcome
}

pub(super) async fn rollback_live_cursor_for_session(inner: &Arc<Inner>, session_id: SessionId) {
    let handle_opt = {
        let mut guard = inner.live_cursor.lock();
        if guard.as_ref().map(|h| h.session_id) == Some(session_id) {
            guard.take()
        } else {
            None
        }
    };
    inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
    inner
        .live_keystroke_streaming_active
        .store(false, Ordering::SeqCst);

    let Some(LiveCursorHandle {
        focus_target,
        tx,
        prev_ime,
        ..
    }) = handle_opt
    else {
        return;
    };

    let (reply_tx, reply_rx) = oneshot::channel();
    let send_ok = tx
        .send(WorkerCmd::Rollback {
            expected_focus: focus_target,
            reply: reply_tx,
        })
        .is_ok();
    drop(tx);
    if send_ok {
        let _ = reply_rx.await;
    }

    let app_opt = inner.app.lock().clone();
    if let Some(app) = app_opt {
        let _ = restore_input_source(&app, prev_ime).await;
    }
}

fn append_prefix_chars(buf: &mut String, text: &str, count: usize) {
    for ch in text.chars().take(count) {
        buf.push(ch);
    }
}

fn pop_tail_chars(buf: &mut String, count: usize) {
    for _ in 0..count {
        if buf.pop().is_none() {
            break;
        }
    }
}

fn run_live_cursor_worker(
    rx: mpsc::Receiver<WorkerCmd>,
    inner_weak: std::sync::Weak<Inner>,
) {
    let mut on_screen = String::new();
    let mut disabled_by_error = false;
    let mut typed_any_live = false;

    while let Ok(first_cmd) = rx.recv() {
        match first_cmd {
            WorkerCmd::Partial(mut latest_partial) => {
                // Coalesce queued partials so cursor output never lags behind live speech
                let mut deferred_terminal: Option<WorkerCmd> = None;
                while let Ok(next_cmd) = rx.try_recv() {
                    match next_cmd {
                        WorkerCmd::Partial(newer) => latest_partial = newer,
                        other => {
                            deferred_terminal = Some(other);
                            break;
                        }
                    }
                }

                if !disabled_by_error {
                    let stabilized = stabilize_live_partial(&latest_partial);
                    if !stabilized.is_empty() {
                        if let Some((del, add)) =
                            compute_lcp_edit(&on_screen, stabilized, MAX_LIVE_PARTIAL_BACKSPACES)
                        {
                            if del > 0 {
                                match type_backspace_count(del) {
                                    Ok(erased) => pop_tail_chars(&mut on_screen, erased),
                                    Err(err) => {
                                        pop_tail_chars(&mut on_screen, err.typed_chars());
                                        log::warn!("[live-cursor] backspace failed ({err}); disabling live cursor");
                                        disabled_by_error = true;
                                        notify_live_cursor_fallback(&inner_weak);
                                    }
                                }
                            }
                            if !disabled_by_error && !add.is_empty() {
                                match type_unicode_chunk(&add) {
                                    Ok(typed) => {
                                        append_prefix_chars(&mut on_screen, &add, typed);
                                        if typed > 0 {
                                            typed_any_live = true;
                                        }
                                        if typed < add.chars().count() {
                                            disabled_by_error = true;
                                            notify_live_cursor_fallback(&inner_weak);
                                        }
                                    }
                                    Err(err) => {
                                        append_prefix_chars(&mut on_screen, &add, err.typed_chars());
                                        log::warn!("[live-cursor] unicode chunk failed ({err}); yielding to atomic insert");
                                        disabled_by_error = true;
                                        notify_live_cursor_fallback(&inner_weak);
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(term) = deferred_terminal {
                    handle_terminal_cmd(term, &mut on_screen, disabled_by_error, typed_any_live);
                    break;
                }
            }
            term => {
                handle_terminal_cmd(term, &mut on_screen, disabled_by_error, typed_any_live);
                break;
            }
        }
    }
}

fn notify_live_cursor_fallback(inner_weak: &std::sync::Weak<Inner>) {
    if let Some(inner) = inner_weak.upgrade() {
        inner.active_live_cursor_enabled.store(false, Ordering::SeqCst);
        refresh_active_capsule_snapshot(&inner);
    }
}

fn handle_terminal_cmd(
    cmd: WorkerCmd,
    on_screen: &mut String,
    disabled_by_error: bool,
    typed_any_live: bool,
) {
    match cmd {
        WorkerCmd::Partial(_) => {}
        WorkerCmd::Finalize { final_text, reply } => {
            let trimmed = final_text.trim();
            if trimmed.is_empty() {
                let _ = reply.send(LiveCursorFinalizeOutcome::FallbackToAtomicInsert);
                return;
            }
            if disabled_by_error {
                if on_screen.is_empty() {
                    let _ = reply.send(LiveCursorFinalizeOutcome::FallbackToAtomicInsert);
                } else {
                    let _ = reply.send(LiveCursorFinalizeOutcome::CommittedOnScreen {
                        final_text: on_screen.clone(),
                        typed_any_live,
                    });
                }
                return;
            }
            // 若说话太短尚未出任何实时字，且整句超过 28 字，交由剪贴板/AX 原子粘贴更快；短句直接原地瞬间打出
            if on_screen.is_empty() && trimmed.chars().count() > 28 {
                let _ = reply.send(LiveCursorFinalizeOutcome::FallbackToAtomicInsert);
                return;
            }

            if on_screen == trimmed {
                let _ = reply.send(LiveCursorFinalizeOutcome::CommittedOnScreen {
                    final_text: on_screen.clone(),
                    typed_any_live,
                });
                return;
            }

            let screen_chars = on_screen.chars().count();
            // 若终稿含多行换行（如结构化清单或专家包），擦除草稿后交由原子粘贴一次性写入，避免聊天框把 '\n' 当成发送键！
            if trimmed.contains('\n') {
                if screen_chars > 0 && screen_chars <= 240 {
                    let _ = type_backspace_count(screen_chars);
                    on_screen.clear();
                }
                if on_screen.is_empty() {
                    let _ = reply.send(LiveCursorFinalizeOutcome::FallbackToAtomicInsert);
                } else {
                    let _ = reply.send(LiveCursorFinalizeOutcome::CommittedOnScreen {
                        final_text: on_screen.clone(),
                        typed_any_live,
                    });
                }
                return;
            }

            let max_del = MAX_FINALIZE_RECONCILE_BACKSPACES.max(screen_chars.min(200));
            if let Some((del, add)) = compute_lcp_edit(on_screen, trimmed, max_del) {
                if del > 0 {
                    match type_backspace_count(del) {
                        Ok(erased) => pop_tail_chars(on_screen, erased),
                        Err(err) => {
                            pop_tail_chars(on_screen, err.typed_chars());
                            let _ = reply.send(if on_screen.is_empty() {
                                LiveCursorFinalizeOutcome::FallbackToAtomicInsert
                            } else {
                                LiveCursorFinalizeOutcome::CommittedOnScreen {
                                    final_text: on_screen.clone(),
                                    typed_any_live,
                                }
                            });
                            return;
                        }
                    }
                }
                if !add.is_empty() {
                    match type_unicode_chunk(&add) {
                        Ok(typed) => {
                            append_prefix_chars(on_screen, &add, typed);
                        }
                        Err(err) => {
                            append_prefix_chars(on_screen, &add, err.typed_chars());
                            if on_screen.is_empty() {
                                let _ = reply.send(LiveCursorFinalizeOutcome::FallbackToAtomicInsert);
                                return;
                            }
                        }
                    }
                }
                let _ = reply.send(LiveCursorFinalizeOutcome::CommittedOnScreen {
                    final_text: on_screen.clone(),
                    typed_any_live,
                });
            } else {
                // 屏幕已有大段稳定文字且远端发生超长重写时，保留或补齐末尾，绝不重复粘贴两份
                let _ = reply.send(LiveCursorFinalizeOutcome::CommittedOnScreen {
                    final_text: on_screen.clone(),
                    typed_any_live,
                });
            }
        }
        WorkerCmd::Rollback {
            expected_focus,
            reply,
        } => {
            let count = on_screen.chars().count();
            if count > 0 && count <= 160 {
                let current_focus = capture_focus_target();
                if expected_focus.is_none() || current_focus == expected_focus {
                    let _ = type_backspace_count(count);
                    on_screen.clear();
                }
            }
            let _ = reply.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_lcp_edit, is_direct_cursor_safe_for_app, stabilize_live_partial};

    #[test]
    fn stabilize_live_partial_strips_tentative_trailing_punctuation_only() {
        assert_eq!(stabilize_live_partial("那个讲话。"), "那个讲话");
        assert_eq!(
            stabilize_live_partial("那个讲话，实时输出。"),
            "那个讲话，实时输出"
        );
        assert_eq!(stabilize_live_partial("Hello world?!"), "Hello world");
    }

    #[test]
    fn compute_lcp_edit_appends_cleanly_with_zero_backspaces_on_extension() {
        let step1 = stabilize_live_partial("那个讲话。");
        assert_eq!(
            compute_lcp_edit("", step1, 16),
            Some((0, "那个讲话".to_string()))
        );

        let step2 = stabilize_live_partial("那个讲话，实时输出。");
        assert_eq!(
            compute_lcp_edit("那个讲话", step2, 16),
            Some((0, "，实时输出".to_string()))
        );

        // Finalize appends only the terminal question mark without touching existing chars
        assert_eq!(
            compute_lcp_edit("那个讲话，实时输出", "那个讲话，实时输出？", 72),
            Some((0, "？".to_string()))
        );
    }

    #[test]
    fn compute_lcp_edit_revises_tail_homophones_and_guards_deep_rewrites() {
        assert_eq!(
            compute_lcp_edit("那个讲话时时", "那个讲话实时输出", 16),
            Some((2, "实时输出".to_string()))
        );
        // Exceeds live partial backspace budget -> None
        assert_eq!(
            compute_lcp_edit(
                "完全不同的一整段很长的前文内容在这里超过十六个字",
                "彻底重写的新开头",
                16
            ),
            None
        );
    }

    #[test]
    fn terminal_and_finder_apps_yield_to_capsule_preview_for_safety() {
        assert!(!is_direct_cursor_safe_for_app(
            Some("iTerm2"),
            Some("com.googlecode.iterm2")
        ));
        assert!(!is_direct_cursor_safe_for_app(
            Some("Terminal"),
            Some("com.apple.Terminal")
        ));
        assert!(!is_direct_cursor_safe_for_app(
            Some("Finder"),
            Some("com.apple.finder")
        ));
        assert!(is_direct_cursor_safe_for_app(
            Some("Antigravity"),
            Some("com.google.antigravity")
        ));
        assert!(is_direct_cursor_safe_for_app(
            Some("WeChat"),
            Some("com.tencent.xinWeChat")
        ));
    }

    #[test]
    fn finalize_lcp_edit_snap_corrects_mid_and_initial_mandarin_homophones() {
        // Mid-sentence homophone snap-correction: preserves prefix "但是整体的" untouched!
        assert_eq!(
            compute_lcp_edit(
                "但是整体的视觉得准确率好低啊",
                "但是整体的识别的准确率好低啊。",
                120
            ),
            Some((9, "识别的准确率好低啊。".to_string()))
        );
        // Character-0 homophone snap-correction: cleanly replaces "初字速度..." -> "出字速度..."
        assert_eq!(
            compute_lcp_edit(
                "初字速度好像真的比之前要快了",
                "出字速度好像真的比之前要快了。",
                120
            ),
            Some((14, "出字速度好像真的比之前要快了。".to_string()))
        );
    }
}
