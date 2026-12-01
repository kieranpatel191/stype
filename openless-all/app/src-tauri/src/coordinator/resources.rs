use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use stype_audio::{PreRollRingBuffer, SessionAudioTap, DEFAULT_PRE_ROLL_MS};

use crate::coordinator_state::{SessionId, SessionPhase};
use crate::recorder::{AudioConsumer, Recorder, RecorderError};
use crate::types::CapsuleState;
use tauri::Manager;

use super::{emit_capsule, ActiveAsr, Inner};

struct TapOnlyConsumer {
    downstream: Arc<dyn AudioConsumer>,
    tap: Arc<SessionAudioTap>,
}

impl AudioConsumer for TapOnlyConsumer {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        self.tap.record_chunk(pcm);
        self.downstream.consume_pcm_chunk(pcm);
    }
}

struct WarmRelayInner {
    active: Option<(Arc<dyn AudioConsumer>, Arc<SessionAudioTap>)>,
    active_level: Option<Arc<dyn Fn(f32) + Send + Sync>>,
    pre_roll: PreRollRingBuffer,
}

pub(super) struct WarmAudioRelay {
    state: Mutex<WarmRelayInner>,
}

impl WarmAudioRelay {
    fn new_attached(
        consumer: Arc<dyn AudioConsumer>,
        tap: Arc<SessionAudioTap>,
        level_handler: Arc<dyn Fn(f32) + Send + Sync>,
    ) -> Self {
        Self {
            state: Mutex::new(WarmRelayInner {
                active: Some((consumer, tap)),
                active_level: Some(level_handler),
                pre_roll: PreRollRingBuffer::with_duration_ms(DEFAULT_PRE_ROLL_MS),
            }),
        }
    }

    fn attach_session(
        &self,
        consumer: Arc<dyn AudioConsumer>,
        tap: Arc<SessionAudioTap>,
        level_handler: Arc<dyn Fn(f32) + Send + Sync>,
    ) -> (Vec<u8>, u32) {
        let mut guard = self.state.lock();
        let pre_roll_ms = guard.pre_roll.len_ms();
        let pre_roll_bytes = guard.pre_roll.drain_snapshot();
        guard.active = Some((consumer, tap));
        guard.active_level = Some(level_handler);
        (pre_roll_bytes, pre_roll_ms)
    }

    fn detach_session(&self) {
        let mut guard = self.state.lock();
        guard.active = None;
        guard.active_level = None;
        guard.pre_roll.clear();
    }

    fn forward_level(&self, level: f32) {
        let cb = self.state.lock().active_level.clone();
        if let Some(cb) = cb {
            cb(level);
        }
    }
}

impl AudioConsumer for WarmAudioRelay {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        let active = {
            let mut guard = self.state.lock();
            if let Some(pair) = guard.active.as_ref() {
                Some((Arc::clone(&pair.0), Arc::clone(&pair.1)))
            } else {
                guard.pre_roll.push_pcm_bytes(pcm);
                None
            }
        };
        if let Some((consumer, tap)) = active {
            tap.record_chunk(pcm);
            consumer.consume_pcm_chunk(pcm);
        }
    }
}

struct WarmMicEntry {
    device_name: Option<String>,
    recorder: Recorder,
    relay: Arc<WarmAudioRelay>,
}

pub(super) struct WarmMicPoolState {
    entry: Option<WarmMicEntry>,
    active_session_id: Option<SessionId>,
    lease_epoch: u64,
}

impl WarmMicPoolState {
    pub(super) fn new() -> Self {
        Self {
            entry: None,
            active_session_id: None,
            lease_epoch: 0,
        }
    }
}

pub(super) struct SessionResource<T> {
    pub(super) session_id: SessionId,
    resource: T,
}

impl<T> SessionResource<T> {
    pub(super) fn new(session_id: SessionId, resource: T) -> Self {
        Self {
            session_id,
            resource,
        }
    }

    fn into_inner(self) -> T {
        self.resource
    }
}

pub(super) struct SharedRecordingMuteState {
    guard: Option<crate::audio_mute::AudioMuteGuard>,
    holders: u32,
}

impl SharedRecordingMuteState {
    pub(super) fn new() -> Self {
        Self {
            guard: None,
            holders: 0,
        }
    }
}

pub(super) fn take_session_resource<T>(
    slot: &mut Option<SessionResource<T>>,
    session_id: SessionId,
) -> Option<T> {
    if slot
        .as_ref()
        .map(|resource| resource.session_id == session_id)
        .unwrap_or(false)
    {
        slot.take().map(SessionResource::into_inner)
    } else {
        None
    }
}

pub(super) fn store_asr_for_session(inner: &Arc<Inner>, session_id: SessionId, asr: ActiveAsr) {
    *inner.asr.lock() = Some(SessionResource::new(session_id, asr));
}

pub(super) fn take_asr_for_session(inner: &Arc<Inner>, session_id: SessionId) -> Option<ActiveAsr> {
    let mut slot = inner.asr.lock();
    take_session_resource(&mut slot, session_id)
}

pub(super) fn cancel_active_asr(asr: ActiveAsr) {
    match asr {
        ActiveAsr::Volcengine(v) => v.cancel(),
        ActiveAsr::Whisper(w) => w.cancel(),
        ActiveAsr::Bailian(b) => b.cancel(),
        #[cfg(target_os = "windows")]
        ActiveAsr::FoundryLocalWhisper(local) => local.cancel(),
        #[cfg(target_os = "macos")]
        ActiveAsr::Local(local) => local.cancel(),
    }
}

pub(super) fn cancel_asr_for_session(inner: &Arc<Inner>, session_id: SessionId) {
    if let Some(asr) = take_asr_for_session(inner, session_id) {
        cancel_active_asr(asr);
    }
}

pub(super) fn store_recorder_for_session(
    inner: &Arc<Inner>,
    session_id: SessionId,
    recorder: Recorder,
) {
    *inner.recorder.lock() = Some(SessionResource::new(session_id, recorder));
}

pub(super) fn selected_microphone_device_name(inner: &Arc<Inner>) -> Option<String> {
    let name = inner.prefs.get().microphone_device_name.trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub(super) fn stop_microphone_preview_monitor(inner: &Arc<Inner>, owner: &str) {
    if owner != "dictation recorder" {
        evict_warm_mic_pool(inner, owner);
    }
    let Some(app) = inner.app.lock().as_ref().cloned() else {
        return;
    };
    let state = app.state::<crate::commands::MicrophoneMonitorState>();
    let recorder = state.lock().take();
    if let Some(recorder) = recorder {
        log::info!("[recorder] stopping microphone preview monitor before {owner}");
        recorder.stop();
    }
}

/// Acquire system-output mute for the duration of a recording session.
///
/// `AudioMuteGuard::activate()` on macOS shells out to `osascript` (~100–300 ms)
/// and on Linux to `wpctl`/`pactl` (similar). When called from the async
/// `begin_session` path that blocks the tokio worker thread for the entire
/// duration, delaying the recorder start by exactly that much. Wrap the
/// activate + bookkeeping in `spawn_blocking` so the tokio worker is freed
/// while the shell-out runs. Parking-lot `Mutex` guards never cross an await
/// (they live entirely inside the blocking task). Audit 3.2.4.
pub(super) async fn acquire_recording_mute(inner: &Arc<Inner>, owner: &'static str) {
    if !inner.prefs.get().mute_during_recording {
        return;
    }
    let inner = Arc::clone(inner);
    let join_result = tokio::task::spawn_blocking(move || {
        let mut mute = inner.recording_mute.lock();
        if mute.holders == 0 {
            match crate::audio_mute::AudioMuteGuard::activate() {
                Ok(guard) => {
                    mute.guard = Some(guard);
                    log::info!("[audio-mute] system output muted for recording");
                }
                Err(err) => {
                    log::warn!("[audio-mute] failed to mute output for {owner}: {err}");
                    return;
                }
            }
        }
        mute.holders = mute.holders.saturating_add(1);
        log::info!("[audio-mute] acquired by {owner}; holders={}", mute.holders);
    })
    .await;
    // 显式记录 spawn_blocking 任务的 panic（之前是 `let _ = .await` 静默吞掉）。
    // holders/guard 状态本身在 panic 路径下仍然一致 —— 因为 panic 只能发生在
    // activate() 抛 / lock 抛，前者会让 holders 不增 + guard 仍 None，后者根本
    // 进不到 mutate 阶段；但用户碰到 system audio 在录音时漏出系统声却找不到
    // 任何 [audio-mute] 日志，没法 debug。pr_agent feedback on PR #391。
    if let Err(join_err) = join_result {
        log::error!(
            "[audio-mute] acquire task panicked for {owner}: {join_err}; mute did not activate"
        );
    }
}

/// Release the recording-mute guard. The Drop impl on `AudioMuteGuard` shells
/// out to `osascript` / `wpctl` again, so when holders reaches 0 we hand the
/// drop off to a blocking task to keep the tokio worker free. Audit 3.2.4.
///
/// Fire-and-forget (no await): callers — `cancel_session`, `end_session`,
/// recorder error monitor — don't need the mute restoration to complete
/// before they continue. The user has already stopped recording; system audio
/// recovery happening 100 ms later is fine.
///
/// `release_recording_mute` is also called from non-tokio threads (the recorder
/// error monitor uses `std::thread::spawn`), so fall back to a synchronous
/// run when there's no current tokio handle — running synchronously on a std
/// thread blocks nothing.
pub(super) fn release_recording_mute(inner: &Arc<Inner>, owner: &'static str) {
    let inner = Arc::clone(inner);
    let work = move || {
        let mut mute = inner.recording_mute.lock();
        if mute.holders == 0 {
            return;
        }
        mute.holders -= 1;
        log::info!("[audio-mute] released by {owner}; holders={}", mute.holders);
        if mute.holders == 0 {
            mute.guard.take();
            log::info!("[audio-mute] system output mute restored after recording");
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(work);
    } else {
        work();
    }
}

pub(super) fn stop_qa_recorder(inner: &Arc<Inner>) {
    if let Some(rec) = inner.qa_recorder.lock().take() {
        rec.stop();
        release_recording_mute(inner, "qa");
    }
}

pub(super) fn take_recorder_for_session(
    inner: &Arc<Inner>,
    session_id: SessionId,
) -> Option<Recorder> {
    let mut slot = inner.recorder.lock();
    take_session_resource(&mut slot, session_id)
}

pub(super) enum DictationCaptureStartOutcome {
    WarmHit { pre_roll_ms: u32 },
    ColdStarted { rx: Receiver<RecorderError> },
}

pub(super) fn start_dictation_audio_capture(
    inner: &Arc<Inner>,
    session_id: SessionId,
    microphone_device_name: Option<String>,
    consumer: Arc<dyn AudioConsumer>,
    level_handler: Arc<dyn Fn(f32) + Send + Sync>,
) -> Result<DictationCaptureStartOutcome, RecorderError> {
    let prefs = inner.prefs.get();
    let tap = Arc::new(SessionAudioTap::new(prefs.audio_vault_enabled));
    *inner.session_audio_tap.lock() = Some(SessionResource::new(session_id, Arc::clone(&tap)));

    let warm_hold_secs = prefs.warm_stream_hold_secs;
    if warm_hold_secs > 0 {
        let warm_hit = {
            let mut pool = inner.warm_mic_pool.lock();
            if pool.active_session_id.is_none() {
                if let Some(entry) = pool.entry.as_ref() {
                    if entry.device_name == microphone_device_name {
                        let relay = Arc::clone(&entry.relay);
                        pool.active_session_id = Some(session_id);
                        pool.lease_epoch = pool.lease_epoch.wrapping_add(1);
                        Some(relay)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(relay) = warm_hit {
            let (pre_roll_bytes, pre_roll_ms) = relay.attach_session(
                Arc::clone(&consumer),
                Arc::clone(&tap),
                Arc::clone(&level_handler),
            );
            if !pre_roll_bytes.is_empty() {
                tap.record_chunk(&pre_roll_bytes);
                consumer.consume_pcm_chunk(&pre_roll_bytes);
            }
            *inner.session_warm_meta.lock() = Some((session_id, true, pre_roll_ms));
            level_handler(0.02);
            log::info!(
                "[warm-mic] warm stream hit for session={session_id} pre_roll={}ms ({} bytes)",
                pre_roll_ms,
                pre_roll_bytes.len()
            );
            return Ok(DictationCaptureStartOutcome::WarmHit { pre_roll_ms });
        }

        evict_warm_mic_pool(inner, "warm-device-rebind");
        let relay = Arc::new(WarmAudioRelay::new_attached(consumer, tap, level_handler));
        let relay_for_audio: Arc<dyn AudioConsumer> = Arc::clone(&relay) as Arc<dyn AudioConsumer>;
        let relay_for_level = Arc::clone(&relay);
        let relay_level_cb: Arc<dyn Fn(f32) + Send + Sync> =
            Arc::new(move |lvl| relay_for_level.forward_level(lvl));
        let (rec, rx) =
            Recorder::start(microphone_device_name.clone(), relay_for_audio, relay_level_cb)?;
        {
            let mut pool = inner.warm_mic_pool.lock();
            pool.lease_epoch = pool.lease_epoch.wrapping_add(1);
            pool.active_session_id = Some(session_id);
            pool.entry = Some(WarmMicEntry {
                device_name: microphone_device_name,
                recorder: rec,
                relay,
            });
        }
        *inner.session_warm_meta.lock() = Some((session_id, false, 0));
        return Ok(DictationCaptureStartOutcome::ColdStarted { rx });
    }

    evict_warm_mic_pool(inner, "warm-disabled");
    let wrapped: Arc<dyn AudioConsumer> = Arc::new(TapOnlyConsumer {
        downstream: consumer,
        tap,
    });
    let (rec, rx) = Recorder::start(microphone_device_name, wrapped, level_handler)?;
    store_recorder_for_session(inner, session_id, rec);
    *inner.session_warm_meta.lock() = Some((session_id, false, 0));
    Ok(DictationCaptureStartOutcome::ColdStarted { rx })
}

pub(super) fn park_or_stop_dictation_recorder(inner: &Arc<Inner>, session_id: SessionId) -> bool {
    let hold_secs = inner.prefs.get().warm_stream_hold_secs;
    let mut parked_or_stopped = false;
    let mut to_stop_now: Option<Recorder> = None;
    let mut schedule_lease_epoch: Option<u64> = None;

    {
        let mut pool = inner.warm_mic_pool.lock();
        if pool.active_session_id == Some(session_id) {
            pool.active_session_id = None;
            pool.lease_epoch = pool.lease_epoch.wrapping_add(1);
            let epoch = pool.lease_epoch;
            if let Some(entry) = pool.entry.as_ref() {
                entry.relay.detach_session();
            }
            if hold_secs == 0 {
                to_stop_now = pool.entry.take().map(|e| e.recorder);
            } else {
                schedule_lease_epoch = Some(epoch);
            }
            parked_or_stopped = true;
        }
    }

    if let Some(rec) = to_stop_now {
        rec.stop();
    } else if let Some(epoch) = schedule_lease_epoch {
        schedule_warm_mic_lease_expiry(inner, epoch, hold_secs);
    }

    if let Some(rec) = take_recorder_for_session(inner, session_id) {
        rec.stop();
        parked_or_stopped = true;
    }

    if parked_or_stopped {
        release_recording_mute(inner, "dictation");
    }
    parked_or_stopped
}

fn schedule_warm_mic_lease_expiry(inner: &Arc<Inner>, expected_epoch: u64, hold_secs: u32) {
    let inner_weak = Arc::downgrade(inner);
    let wait = Duration::from_secs(u64::from(hold_secs.max(1)));
    let expire_fn = move || {
        let Some(inner) = inner_weak.upgrade() else {
            return;
        };
        let expired_rec = {
            let mut pool = inner.warm_mic_pool.lock();
            if pool.lease_epoch == expected_epoch && pool.active_session_id.is_none() {
                pool.entry.take().map(|e| e.recorder)
            } else {
                None
            }
        };
        if let Some(rec) = expired_rec {
            log::info!(
                "[warm-mic] idle lease ({hold_secs}s) expired; closing microphone stream to extinguish privacy indicator"
            );
            rec.stop();
        }
    };

    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            tokio::time::sleep(wait).await;
            let _ = tokio::task::spawn_blocking(expire_fn).await;
        });
    } else {
        std::thread::Builder::new()
            .name("stype-warm-mic-lease".into())
            .spawn(move || {
                std::thread::sleep(wait);
                expire_fn();
            })
            .ok();
    }
}

pub(super) fn evict_warm_mic_pool(inner: &Arc<Inner>, reason: &str) {
    let evicted = {
        let mut pool = inner.warm_mic_pool.lock();
        pool.lease_epoch = pool.lease_epoch.wrapping_add(1);
        pool.active_session_id = None;
        pool.entry.take().map(|e| e.recorder)
    };
    if let Some(rec) = evicted {
        log::info!("[warm-mic] evicting warm microphone stream (reason={reason})");
        rec.stop();
    }
}

pub(super) fn take_session_audio_tap_wav(
    inner: &Arc<Inner>,
    session_id: SessionId,
    min_duration_ms: u64,
) -> Option<(Vec<u8>, u64)> {
    let mut slot = inner.session_audio_tap.lock();
    let tap = take_session_resource(&mut slot, session_id)?;
    tap.take_encoded_wav(min_duration_ms)
}

pub(super) fn take_session_warm_meta(inner: &Arc<Inner>, session_id: SessionId) -> (bool, u32) {
    let mut guard = inner.session_warm_meta.lock();
    if let Some((stored_id, hit, pre_roll_ms)) = *guard {
        if stored_id == session_id {
            *guard = None;
            return (hit, pre_roll_ms);
        }
    }
    (false, 0)
}

pub(super) fn stop_recorder_for_session(inner: &Arc<Inner>, session_id: SessionId) {
    let _ = take_session_audio_tap_wav(inner, session_id, u64::MAX);
    let _ = take_session_warm_meta(inner, session_id);
    park_or_stop_dictation_recorder(inner, session_id);
}

pub(super) fn discard_startup_resources_for_session(inner: &Arc<Inner>, session_id: SessionId) {
    stop_recorder_for_session(inner, session_id);
    cancel_asr_for_session(inner, session_id);
}

pub(super) fn stop_recorder_if_pending_start_stop(inner: &Arc<Inner>) {
    let (should_stop, session_id) = {
        let state = inner.state.lock();
        (
            state.phase == SessionPhase::Starting && state.pending_stop,
            state.session_id,
        )
    };
    if !should_stop {
        return;
    }
    if park_or_stop_dictation_recorder(inner, session_id) {
        let elapsed = inner.state.lock().started_at.elapsed().as_millis() as u64;
        emit_capsule(inner, CapsuleState::Transcribing, 0.0, elapsed, None, None);
        log::info!("[coord] stopped recorder while ASR is still connecting");
    }
}
