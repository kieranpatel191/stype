//! Volcengine SAUC bigmodel streaming ASR client.
//!
//! Direct port of the Swift `VolcengineStreamingASR`. Battle-tested protocol
//! quirks are preserved verbatim — see comments tagged with `[asr]` for the
//! original learnings (especially the "definite=true is NOT stream end" bug).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use once_cell::sync::Lazy;
use parking_lot::Mutex as ParkingMutex;
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex, Notify};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{HeaderMap, HeaderValue};
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{
    client_async_tls_with_config, connect_async_with_config, MaybeTlsStream, WebSocketStream,
};
use uuid::Uuid;

use super::frame::{self, Flags, MessageType, Serialization};
use super::{AudioConsumer, DictionaryHotword, RawTranscript};

const ENDPOINT: &str = "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async";
/// 100 ms of 16 kHz / 16-bit / mono PCM (ByteDance SAUC V3 golden streaming packet stride).
const TARGET_AUDIO_CHUNK_BYTES: usize = 3_200;
/// 16 kHz · 16-bit · mono = 32 000 bytes/sec → 32 bytes/ms.
const BYTES_PER_MS: f64 = 32.0;
/// Keep Volcengine SAUC V3 hotwords inside the official ~200-token sweet spot so high-priority
/// user dictionary + live cursor entities + host bilingual terms are never tail-truncated.
const HOTWORD_CAP: usize = 52;
/// 正常 P95 `asrFinalMs` 为 ~1.55s；超过 2.2s 未收到负序号终帧即判定连接尾包停滞，
/// 立即优先无损回收已流式 `last_partial_text`（若为空则秒级转交本机离线 SenseVoice），彻底根除 12s 假死。
const FINAL_RESULT_TIMEOUT: Duration = Duration::from_millis(2_200);
/// 活跃对话窗口内单条预热 WS 的最长复用寿命（24s < 云端 LB / NAT 30~60s 空闲阈值）；
/// 若服务端提前关闭，`open_session` 发送首帧 `seq=1` 时会自动捕获并无缝重连。
const WARM_WS_MAX_AGE: Duration = Duration::from_millis(24_000);
/// 同凭据预热连接年龄 < 16s 时跳过重复建连；配合 18s 活跃保活心跳实现零空窗平滑续热。
const WARM_WS_REFRESH_MIN_AGE: Duration = Duration::from_millis(16_000);
/// 单次 WebSocket (DNS + TCP + TLS + HTTP 101) 握手预算：超过 2.2s 或遇瞬时 EOF 立即重试一次，
/// 斩断代理抖动导致的 5.5s 冷建连盲等。
const WS_CONNECT_ATTEMPT_TIMEOUT: Duration = Duration::from_millis(2_200);

#[derive(Clone, Debug)]
pub struct VolcengineCredentials {
    pub endpoint: String,
    pub api_key: String,
    pub app_id: String,
    pub access_token: String,
    pub resource_id: String,
}

impl VolcengineCredentials {
    pub fn endpoint(&self) -> &str {
        let endpoint = self.endpoint.trim();
        if endpoint.is_empty() {
            ENDPOINT
        } else {
            endpoint
        }
    }

    pub fn known_resource_ids() -> &'static [&'static str] {
        &[
            "volc.seedasr.sauc.duration",
            "volc.seedasr.sauc.concurrent",
            "volc.bigasr.sauc.duration",
            "volc.bigasr.sauc.concurrent",
        ]
    }

    pub fn default_resource_id() -> &'static str {
        "volc.bigasr.sauc.duration"
    }

    pub fn is_configured(&self) -> bool {
        has_text(&self.resource_id)
            && (has_text(&self.api_key) || (has_text(&self.app_id) && has_text(&self.access_token)))
    }

    fn use_api_key_auth(&self) -> bool {
        has_text(&self.api_key)
    }

    fn insert_auth_headers(
        &self,
        headers: &mut HeaderMap<HeaderValue>,
        connect_id: &str,
    ) -> Result<(), VolcengineASRError> {
        if self.use_api_key_auth() {
            headers.insert("X-Api-Key", header_value(&self.api_key)?);
        } else {
            headers.insert("X-Api-App-Key", header_value(&self.app_id)?);
            headers.insert("X-Api-Access-Key", header_value(&self.access_token)?);
        }
        headers.insert("X-Api-Resource-Id", header_value(&self.resource_id)?);
        headers.insert("X-Api-Connect-Id", header_value(connect_id)?);
        headers.insert("X-Api-Request-Id", header_value(connect_id)?);
        headers.insert("X-Api-Sequence", header_value("-1")?);
        Ok(())
    }

    pub fn warm_pool_fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.endpoint().hash(&mut h);
        self.resource_id.trim().hash(&mut h);
        self.api_key.trim().hash(&mut h);
        self.app_id.trim().hash(&mut h);
        self.access_token.trim().hash(&mut h);
        h.finish()
    }
}

struct WarmVolcWsEntry {
    fingerprint: u64,
    connect_id: String,
    ws: WsStream,
    created_at: Instant,
}

static WARM_VOLC_WS_SLOT: Lazy<ParkingMutex<Option<WarmVolcWsEntry>>> =
    Lazy::new(|| ParkingMutex::new(None));
static WARM_VOLC_CONNECTING: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "macos")]
async fn connect_macos_physical_tcp_stream(
    host: &str,
    port: u16,
    if_name: &str,
) -> Option<TcpStream> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;

    const IP_BOUND_IF: libc::c_int = 25;

    let addrs = tokio::time::timeout(
        Duration::from_millis(800),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .ok()?
    .ok()?;
    let target_v4 = addrs
        .into_iter()
        .find(|sa| sa.is_ipv4() && !crate::types::is_fake_ip_addr(sa.ip()))?;

    let c_if = CString::new(if_name).ok()?;
    let if_index = unsafe { libc::if_nametoindex(c_if.as_ptr()) };
    if if_index == 0 {
        return None;
    }

    let socket = tokio::net::TcpSocket::new_v4().ok()?;
    let idx_val = if_index as libc::c_int;
    let rc = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            IP_BOUND_IF,
            &idx_val as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        return None;
    }

    let stream = tokio::time::timeout(Duration::from_millis(1_300), socket.connect(target_v4))
        .await
        .ok()?
        .ok()?;
    let _ = stream.set_nodelay(true);
    Some(stream)
}

async fn connect_volcengine_ws_once(
    credentials: &VolcengineCredentials,
) -> Result<(String, WsStream), VolcengineASRError> {
    let connect_id = Uuid::new_v4().to_string();
    let mut request = credentials
        .endpoint()
        .into_client_request()
        .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))?;
    credentials.insert_auth_headers(request.headers_mut(), &connect_id)?;

    #[cfg(target_os = "macos")]
    if let Some(host) = request.uri().host() {
        let host_owned = host.to_string();
        let port = request.uri().port_u16().unwrap_or(443);
        if let Some(if_name) =
            crate::types::detect_macos_physical_direct_interface_for_host(&host_owned)
        {
            if let Some(tcp_stream) =
                connect_macos_physical_tcp_stream(&host_owned, port, &if_name).await
            {
                match client_async_tls_with_config(request, tcp_stream, None, None).await {
                    Ok((ws, _resp)) => return Ok((connect_id, ws)),
                    Err(ws_err) => {
                        let mapped = map_ws_connect_error(ws_err);
                        if matches!(
                            mapped,
                            VolcengineASRError::AuthenticationFailed
                                | VolcengineASRError::CredentialsMissing
                        ) {
                            return Err(mapped);
                        }
                        crate::types::note_macos_physical_direct_failure();
                        log::warn!(
                            "[asr] physical NIC ({if_name}) WS TLS failed ({mapped}); falling back to default route"
                        );
                    }
                }
            } else {
                crate::types::note_macos_physical_direct_failure();
                log::warn!(
                    "[asr] physical NIC ({if_name}) TCP connect failed; falling back to default route"
                );
            }
            let mut fallback_req = credentials
                .endpoint()
                .into_client_request()
                .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))?;
            credentials.insert_auth_headers(fallback_req.headers_mut(), &connect_id)?;
            let (ws, _resp) = connect_async_with_config(fallback_req, None, true)
                .await
                .map_err(map_ws_connect_error)?;
            return Ok((connect_id, ws));
        }
    }

    let (ws, _resp) = connect_async_with_config(request, None, true)
        .await
        .map_err(map_ws_connect_error)?;
    Ok((connect_id, ws))
}

async fn connect_volcengine_ws_with_budget(
    credentials: &VolcengineCredentials,
    attempt_timeout: Duration,
) -> Result<(String, WsStream), VolcengineASRError> {
    for attempt in 1..=2u8 {
        match tokio::time::timeout(attempt_timeout, connect_volcengine_ws_once(credentials)).await {
            Ok(Ok(connected)) => return Ok(connected),
            Ok(Err(VolcengineASRError::AuthenticationFailed)) => {
                return Err(VolcengineASRError::AuthenticationFailed);
            }
            Ok(Err(VolcengineASRError::CredentialsMissing)) => {
                return Err(VolcengineASRError::CredentialsMissing);
            }
            Ok(Err(err)) if attempt == 1 => {
                log::warn!(
                    "[asr] Volcengine WS connect attempt #1 failed ({err}); retrying immediately"
                );
            }
            Ok(Err(err)) => return Err(err),
            Err(_) if attempt == 1 => {
                log::warn!(
                    "[asr] Volcengine WS connect attempt #1 timed out after {}ms; retrying immediately",
                    attempt_timeout.as_millis()
                );
            }
            Err(_) => {
                return Err(VolcengineASRError::ConnectionFailed(format!(
                    "WebSocket handshake timed out after 2 attempts ({}ms each)",
                    attempt_timeout.as_millis()
                )));
            }
        }
    }
    unreachable!("2-attempt WS connect loop always returns")
}

async fn connect_volcengine_ws_nodelay(
    credentials: &VolcengineCredentials,
) -> Result<(String, WsStream), VolcengineASRError> {
    connect_volcengine_ws_with_budget(credentials, WS_CONNECT_ATTEMPT_TIMEOUT).await
}

pub fn evict_warm_volcengine_ws() {
    let _ = WARM_VOLC_WS_SLOT.lock().take();
}

fn take_warm_volcengine_ws(credentials: &VolcengineCredentials) -> Option<(String, WsStream, u64)> {
    let fp = credentials.warm_pool_fingerprint();
    let entry = WARM_VOLC_WS_SLOT.lock().take()?;
    let age = entry.created_at.elapsed();
    if entry.fingerprint == fp && age <= WARM_WS_MAX_AGE {
        Some((entry.connect_id, entry.ws, age.as_millis() as u64))
    } else {
        None
    }
}

/// 后台非阻塞预建火山 SAUC WebSocket 隧道（含 DNS + TCP_NODELAY + TLS 1.3 + HTTP 101 升级），
/// 让下一次按键开口实现 `0ms` 握手直发音频帧；空闲超时后不产生持续请求。
pub fn prewarm_volcengine_ws_in_background(credentials: VolcengineCredentials) {
    if !credentials.is_configured() {
        return;
    }
    let fp = credentials.warm_pool_fingerprint();
    {
        let guard = WARM_VOLC_WS_SLOT.lock();
        if let Some(existing) = guard.as_ref() {
            if existing.fingerprint == fp && existing.created_at.elapsed() < WARM_WS_REFRESH_MIN_AGE
            {
                return;
            }
        }
    }
    if WARM_VOLC_CONNECTING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let prewarm_task = async move {
        let started = Instant::now();
        match connect_volcengine_ws_nodelay(&credentials).await {
            Ok((connect_id, ws)) => {
                *WARM_VOLC_WS_SLOT.lock() = Some(WarmVolcWsEntry {
                    fingerprint: fp,
                    connect_id,
                    ws,
                    created_at: Instant::now(),
                });
                log::info!(
                    "[asr-warm] pre-warmed Volcengine WS tunnel ready in {}ms",
                    started.elapsed().as_millis()
                );
            }
            Err(err) => {
                log::debug!("[asr-warm] background WS pre-warm skipped: {err}");
            }
        }
        WARM_VOLC_CONNECTING.store(false, Ordering::SeqCst);
    };
    if let Ok(handle) = Handle::try_current() {
        handle.spawn(prewarm_task);
    } else {
        tauri::async_runtime::spawn(prewarm_task);
    }
}

fn has_text(value: &str) -> bool {
    !value.trim().is_empty()
}

fn header_value(value: &str) -> Result<HeaderValue, VolcengineASRError> {
    HeaderValue::from_str(value.trim())
        .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))
}

fn map_ws_connect_error(error: WsError) -> VolcengineASRError {
    match error {
        WsError::Http(response) if response.status().as_u16() == 403 => {
            VolcengineASRError::AuthenticationFailed
        }
        WsError::Http(response) => {
            VolcengineASRError::ConnectionFailed(format!("HTTP {}", response.status().as_u16()))
        }
        other => VolcengineASRError::ConnectionFailed(other.to_string()),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VolcengineASRError {
    #[error("credentials missing")]
    CredentialsMissing,
    #[error("connection failed: {0}")]
    ConnectionFailed(String),
    #[error("凭据被拒（403）")]
    AuthenticationFailed,
    #[error("no final result")]
    NoFinalResult,
    #[error("final result timed out")]
    FinalResultTimeout,
    #[error("decode failed: {0}")]
    DecodeFailed(String),
}

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;
type WsSink = futures_util::stream::SplitSink<WsStream, Message>;
type SharedWriter = Arc<AsyncMutex<Option<WsSink>>>;

/// Sync state shared across the receive loop, the public API, and the
/// audio-consumer fast path.
#[derive(Default)]
struct SyncState {
    pending_audio: Vec<u8>,
    next_sequence: i32,
    bytes_sent: usize,
    frames_sent: usize,
    is_connected: bool,
    final_tx: Option<oneshot::Sender<Result<RawTranscript, VolcengineASRError>>>,
    runtime: Option<Handle>,
    start: Option<Instant>,
    /// 最近一次 partial（非 final）的累积 transcript。服务端在 final 帧到达前
    /// 关闭连接 / 网络中断时，作为 fallback 回给上层，避免「用户的话已经识别出来
    /// 但没拿到 final」就丢光。
    last_partial_text: String,
    first_partial_ms: Option<u64>,
}

type PartialTranscriptCallback = Arc<dyn Fn(String) + Send + Sync>;

pub struct VolcengineStreamingASR {
    credentials: VolcengineCredentials,
    hotwords: Vec<DictionaryHotword>,
    state: ParkingMutex<SyncState>,
    /// Guards the WebSocket write half so concurrent `send` calls serialize.
    /// Stored as Arc so spawned send tasks can hold their own clone — independent
    /// of the lifetime of any particular `&self` borrow.
    writer: SharedWriter,
    final_rx: ParkingMutex<Option<oneshot::Receiver<Result<RawTranscript, VolcengineASRError>>>>,
    /// 单 worker 模式：consume_pcm_chunk 把 (seq, chunk) 入队这个 channel，
    /// open_session 里 spawn 出的唯一 worker 串行 recv + send_binary，
    /// 保证 seq 顺序严格等于实际发送顺序。session 结束时 take() 掉这个 sender，
    /// worker 的 recv() 返回 None 自动退出。
    audio_tx: ParkingMutex<Option<mpsc::UnboundedSender<(i32, Vec<u8>)>>>,
    partial_callback: ParkingMutex<Option<PartialTranscriptCallback>>,
    /// 队列里 + worker 在飞的 audio 帧总数。consume +N，worker send 完一帧 -1。
    /// send_last_frame 必须等它降到 0 才能安全发末帧，否则末帧可能被服务端先收到
    /// 而把后续 chunk 当成「stream 已结束」之后的多余数据丢弃 → 尾句丢失。
    pending_sends: Arc<AtomicUsize>,
    send_done: Arc<Notify>,
}

impl VolcengineStreamingASR {
    pub fn new(credentials: VolcengineCredentials, hotwords: Vec<DictionaryHotword>) -> Self {
        Self {
            credentials,
            hotwords,
            state: ParkingMutex::new(SyncState::default()),
            writer: Arc::new(AsyncMutex::new(None)),
            final_rx: ParkingMutex::new(None),
            audio_tx: ParkingMutex::new(None),
            partial_callback: ParkingMutex::new(None),
            pending_sends: Arc::new(AtomicUsize::new(0)),
            send_done: Arc::new(Notify::new()),
        }
    }

    pub fn set_partial_callback(&self, callback: PartialTranscriptCallback) {
        *self.partial_callback.lock() = Some(callback);
    }

    pub async fn open_session(self: &Arc<Self>) -> Result<(), VolcengineASRError> {
        if !self.credentials.is_configured() {
            return Err(VolcengineASRError::CredentialsMissing);
        }

        let first_seq: i32 = 1;
        let build_first_frame = |cid: &str| -> Result<Vec<u8>, VolcengineASRError> {
            let payload_json = self.build_first_frame_payload(cid);
            let payload_bytes = serde_json::to_vec(&payload_json)
                .map_err(|e| VolcengineASRError::DecodeFailed(e.to_string()))?;
            Ok(frame::build(
                MessageType::FullClientRequest,
                Flags::PositiveSequence,
                Serialization::Json,
                &payload_bytes,
                Some(first_seq),
            ))
        };

        let (write, read) = if let Some((warm_cid, warm_ws, age_ms)) =
            take_warm_volcengine_ws(&self.credentials)
        {
            let first_frame = build_first_frame(&warm_cid)?;
            let (mut w, r) = warm_ws.split();
            match w.send(Message::Binary(first_frame)).await {
                Ok(()) => {
                    log::info!(
                        "[asr-warm] warm Volcengine WS hit (age={}ms, handshake=0ms)",
                        age_ms
                    );
                    (w, r)
                }
                Err(err) => {
                    log::info!(
                        "[asr-warm] warm WS closed on first frame ({err}); reconnecting with TCP_NODELAY"
                    );
                    let (fresh_cid, fresh_ws) =
                        connect_volcengine_ws_nodelay(&self.credentials).await?;
                    let fresh_first = build_first_frame(&fresh_cid)?;
                    let (mut fw, fr) = fresh_ws.split();
                    fw.send(Message::Binary(fresh_first))
                        .await
                        .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))?;
                    (fw, fr)
                }
            }
        } else {
            let connect_started = Instant::now();
            let (fresh_cid, fresh_ws) =
                connect_volcengine_ws_nodelay(&self.credentials).await?;
            let fresh_first = build_first_frame(&fresh_cid)?;
            let (mut fw, fr) = fresh_ws.split();
            fw.send(Message::Binary(fresh_first))
                .await
                .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))?;
            log::info!(
                "[asr] fresh Volcengine WS (TCP_NODELAY) connected + seq=1 sent in {}ms",
                connect_started.elapsed().as_millis()
            );
            (fw, fr)
        };

        let (tx, rx) = oneshot::channel();

        // Reset sync state for the new session (seq=1 already sent above -> next_sequence=2).
        {
            let mut st = self.state.lock();
            st.pending_audio.clear();
            st.next_sequence = 2;
            st.bytes_sent = 0;
            st.frames_sent = 0;
            st.is_connected = true;
            st.final_tx = Some(tx);
            st.runtime = Some(Handle::current());
            st.start = Some(Instant::now());
            st.last_partial_text.clear();
            st.first_partial_ms = None;
        }
        self.pending_sends.store(0, Ordering::SeqCst);
        *self.final_rx.lock() = Some(rx);
        *self.writer.lock().await = Some(write);

        // 起一个唯一的 audio worker：consume_pcm_chunk 把 (seq, chunk) 推到 audio_tx，
        // worker 这边 FIFO recv 然后串行 send_binary。session 结束后调用方
        // (cancel / handle_frame error / fallback_to_partial_or_error) 会 take 掉
        // self.audio_tx，channel 关闭，worker 自然退出。
        let (audio_tx, mut audio_rx) = mpsc::unbounded_channel::<(i32, Vec<u8>)>();
        *self.audio_tx.lock() = Some(audio_tx);
        let writer_for_worker = Arc::clone(&self.writer);
        let pending_for_worker = Arc::clone(&self.pending_sends);
        let notify_for_worker = Arc::clone(&self.send_done);
        tokio::spawn(async move {
            while let Some((seq, chunk)) = audio_rx.recv().await {
                let frame = frame::build(
                    MessageType::AudioOnlyRequest,
                    Flags::PositiveSequence,
                    Serialization::None,
                    &chunk,
                    Some(seq),
                );
                if let Err(e) = send_binary(&writer_for_worker, frame).await {
                    log::error!("[asr] audio frame seq={} send 失败: {}", seq, e);
                }
                if pending_for_worker.fetch_sub(1, Ordering::SeqCst) == 1 {
                    notify_for_worker.notify_waiters();
                }
            }
        });

        // Spawn the receive loop. Holds a Weak<Self> so it doesn't keep
        // the struct alive forever if callers drop their Arcs.
        let weak_self = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut read = read;
            while let Some(msg) = read.next().await {
                let Some(this) = weak_self.upgrade() else {
                    break;
                };
                match msg {
                    Ok(Message::Binary(data)) => {
                        if !this.handle_frame(&data) {
                            break;
                        }
                    }
                    Ok(Message::Close(_)) => {
                        // 服务端没发 final 就关连接 → 用最近一次 partial 兜底，不丢已识别的文字。
                        this.fallback_to_partial_or_error(VolcengineASRError::NoFinalResult);
                        break;
                    }
                    Ok(_) => { /* ignore text/ping/pong */ }
                    Err(e) => {
                        log::error!("[asr] receive loop error: {}", e);
                        // 网络中断同样回退到 partial，让用户至少拿到已经识别的部分。
                        this.fallback_to_partial_or_error(VolcengineASRError::ConnectionFailed(
                            e.to_string(),
                        ));
                        break;
                    }
                }
                if !this.state.lock().is_connected {
                    break;
                }
            }
        });

        Ok(())
    }

    pub async fn send_last_frame(&self) -> Result<(), VolcengineASRError> {
        // 等所有 fire-and-forget 发送完成。否则末帧（NegativeSequence）可能比尾部
        // chunk 先到服务端，被识别为「流已结束」之后再到的 chunk 全部丢弃 = 尾句吞掉。
        // 给一个 800ms 上限避免极端网络下永远等。
        let drain_deadline = Instant::now() + std::time::Duration::from_millis(800);
        while self.pending_sends.load(Ordering::SeqCst) > 0 {
            let remaining = drain_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                log::warn!(
                    "[asr] send_last_frame: pending {} 帧未发送完，超时强制继续",
                    self.pending_sends.load(Ordering::SeqCst)
                );
                break;
            }
            // notified() 返回 future，被 timeout 包住 → 等待发送完成或超时
            let _ = tokio::time::timeout(remaining, self.send_done.notified()).await;
        }

        // Drain leftover audio (if any) into one final positive-sequence frame.
        let leftover = {
            let mut st = self.state.lock();
            if st.pending_audio.is_empty() {
                None
            } else {
                Some(std::mem::take(&mut st.pending_audio))
            }
        };

        if let Some(buf) = leftover {
            let seq = self.allocate_positive_seq();
            let len = buf.len();
            let frame = frame::build(
                MessageType::AudioOnlyRequest,
                Flags::PositiveSequence,
                Serialization::None,
                &buf,
                Some(seq),
            );
            {
                let mut st = self.state.lock();
                st.bytes_sent += len;
                st.frames_sent += 1;
            }
            send_binary(&self.writer, frame).await?;
        }

        // Final frame: negativeSequence + negative seq number signals stream end.
        // 末帧用 negativeSequence + 负序号收尾，告诉服务端"流到此结束"。
        let final_seq = {
            let mut st = self.state.lock();
            let s = -st.next_sequence;
            st.next_sequence += 1;
            s
        };
        let frame = frame::build(
            MessageType::AudioOnlyRequest,
            Flags::NegativeSequence,
            Serialization::None,
            &[],
            Some(final_seq),
        );
        send_binary(&self.writer, frame).await?;

        let (total_bytes, total_frames) = {
            let st = self.state.lock();
            (st.bytes_sent, st.frames_sent)
        };
        let duration_ms = (total_bytes as f64 / BYTES_PER_MS) as u64;
        log::info!(
            "[asr] 发送总结：{} audio frames, {} bytes (~{} ms)",
            total_frames,
            total_bytes,
            duration_ms
        );
        Ok(())
    }

    pub async fn await_final_result(&self) -> Result<RawTranscript, VolcengineASRError> {
        self.await_final_result_with_timeout(FINAL_RESULT_TIMEOUT)
            .await
    }

    pub async fn await_final_result_with_timeout(
        &self,
        timeout: Duration,
    ) -> Result<RawTranscript, VolcengineASRError> {
        let rx = self.final_rx.lock().take();
        let Some(rx) = rx else {
            if let Some(rescued) = self.rescue_streamed_partial_or_cancel() {
                return Ok(rescued);
            }
            return Err(VolcengineASRError::NoFinalResult);
        };
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                if let Some(rescued) = self.rescue_streamed_partial_or_cancel() {
                    return Ok(rescued);
                }
                Err(VolcengineASRError::NoFinalResult)
            }
            Err(_) => {
                if let Some(rescued) = self.rescue_streamed_partial_or_cancel() {
                    log::warn!(
                        "[asr] final result timed out after {} ms; rescued streamed partial ({} chars)",
                        timeout.as_millis(),
                        rescued.text.chars().count()
                    );
                    return Ok(rescued);
                }
                log::error!(
                    "[asr] final result timed out after {} ms (no partial buffered)",
                    timeout.as_millis()
                );
                Err(VolcengineASRError::FinalResultTimeout)
            }
        }
    }

    /// 主动中断尾帧等待并无损回收当前已收到的最新流式转写（供尾包超时或用户停录后按 Esc 跳过等待使用）。
    pub fn rescue_streamed_partial_or_cancel(&self) -> Option<RawTranscript> {
        let (partial, duration_ms, asr_first_partial_ms) = {
            let st = self.state.lock();
            (
                st.last_partial_text.trim().to_string(),
                st.start
                    .map(|s| s.elapsed().as_millis() as u64)
                    .unwrap_or(0),
                st.first_partial_ms,
            )
        };
        self.cancel();
        if partial.is_empty() {
            None
        } else {
            Some(RawTranscript {
                text: partial,
                duration_ms,
                asr_first_partial_ms,
            })
        }
    }

    pub fn cancel(&self) {
        let runtime = {
            let mut st = self.state.lock();
            st.is_connected = false;
            st.pending_audio.clear();
            st.runtime.clone()
        };
        // Drop audio sender → worker.recv() 返回 None → worker 退出，不再 hold writer。
        *self.audio_tx.lock() = None;
        if let Some(runtime) = runtime {
            // Close the writer asynchronously so the receive loop sees EOF.
            let writer = Arc::clone(&self.writer);
            runtime.spawn(async move {
                if let Some(mut w) = writer.lock().await.take() {
                    let _ = w.close().await;
                }
            });
        }
        self.signal_error(VolcengineASRError::NoFinalResult);
    }

    // ---- internals ----

    fn build_first_frame_payload(&self, connect_id: &str) -> Value {
        // 启用火山豆包 Seed-ASR V3 官方「流式一阶段显字 + 非流式二阶段全句重评 (`enable_nonstream`)」
        // 与「口语顺滑去磕绊 (`enable_ddc`)」+ 全量历史分句防丢帧 (`result_type: "full"`).
        let mut request = json!({
            "model_name": "bigmodel",
            "result_type": "full",
            "enable_itn": true,
            "enable_punc": true,
            "enable_ddc": true,
            "enable_nonstream": true,
            "show_utterances": true,
        });
        if let Some(context) = hotword_context(&self.hotwords) {
            request["context"] = Value::String(context);
            let enabled_count = self.hotwords.iter().filter(|h| h.enabled).count();
            log::info!("[asr] hotwords injected: {}", enabled_count);
        }
        json!({
            "user": { "uid": connect_id },
            "audio": {
                "format": "pcm",
                "rate": 16000,
                "bits": 16,
                "channel": 1,
                "codec": "raw",
            },
            "request": request,
        })
    }

    fn allocate_positive_seq(&self) -> i32 {
        let mut st = self.state.lock();
        let s = st.next_sequence;
        st.next_sequence += 1;
        s
    }

    /// Returns `false` once the session has terminated (caller should stop reading).
    fn handle_frame(&self, data: &[u8]) -> bool {
        let Some(parsed) = frame::parse(data) else {
            log::error!("[asr] 帧解析失败 raw={}", hex_prefix(data, 32));
            return true;
        };

        if parsed.message_type == Some(MessageType::ErrorMessage) {
            let body = String::from_utf8_lossy(&parsed.payload).to_string();
            let code = parsed.error_code.unwrap_or(0);
            log::error!(
                "[asr] error frame code={} body_chars={}",
                code,
                body.chars().count()
            );
            self.signal_error(VolcengineASRError::ConnectionFailed(format!(
                "ASR error {}",
                code
            )));
            self.state.lock().is_connected = false;
            *self.audio_tx.lock() = None;
            return false;
        }

        if parsed.message_type != Some(MessageType::FullServerResponse) {
            return true;
        }

        let json: Value = match serde_json::from_slice(&parsed.payload) {
            Ok(v) => v,
            Err(_) => return true,
        };
        let has_final = parsed.is_final();
        if has_final {
            log::info!(
                "[asr] server response {}",
                asr_response_log_summary(&json, true)
            );
        } else {
            log::debug!(
                "[asr] server response {}",
                asr_response_log_summary(&json, false)
            );
        }
        let Some(result) = normalized_result(&json) else {
            return true;
        };

        // 流结束信号只信帧头 flags（lastPacket / negativeSequence）。
        // 之前误把 utterance.definite=true 当成流结束——但那只代表"这一段语音已固化"，
        // 用户可能还在继续说。结果一收到第一个 definite=true 就关掉接收，
        // 后面用户讲的内容全部丢失（实测丢了 9 秒）。
        let mut full_text = result
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if let Some(utterances) = result.get("utterances").and_then(|v| v.as_array()) {
            // 优先用 utterances 拼接的文本（包含全部分段，不论 definite 与否）
            let pieces: Vec<&str> = utterances
                .iter()
                .filter_map(|u| u.get("text").and_then(|t| t.as_str()))
                .collect();
            if !pieces.is_empty() {
                full_text = pieces.join("");
            }
        }

        // 缓存最新的 partial transcript：服务端在 final 帧前断连时 fallback 用。
        // 仅在非空且不是 final 时更新（final 走另一条路径）。
        if !has_final && !full_text.is_empty() {
            let mut state = self.state.lock();
            if state.first_partial_ms.is_none() {
                let first_ms = state.start.map(|s| s.elapsed().as_millis() as u64);
                state.first_partial_ms = first_ms;
                log::info!(
                    "[asr] first partial received at {:?}ms {}",
                    first_ms,
                    asr_response_log_summary(&json, false)
                );
            }
            state.last_partial_text = full_text.clone();
            if let Some(callback) = self.partial_callback.lock().clone() {
                callback(full_text.clone());
            }
        }

        if has_final {
            let (duration_ms, asr_first_partial_ms) = {
                let state = self.state.lock();
                (
                    state
                        .start
                        .map(|s| s.elapsed().as_millis() as u64)
                        .unwrap_or(0),
                    state.first_partial_ms,
                )
            };
            let transcript = RawTranscript {
                text: full_text,
                duration_ms,
                asr_first_partial_ms,
            };
            self.signal_success(transcript);
            self.state.lock().is_connected = false;
            *self.audio_tx.lock() = None;
            return false;
        }
        true
    }

    fn signal_success(&self, transcript: RawTranscript) {
        let tx = self.state.lock().final_tx.take();
        if let Some(tx) = tx {
            let _ = tx.send(Ok(transcript));
        }
    }

    fn signal_error(&self, err: VolcengineASRError) {
        let tx = self.state.lock().final_tx.take();
        if let Some(tx) = tx {
            let _ = tx.send(Err(err));
        }
    }

    /// 服务端 close / 网络中断时调用：如果有缓存的 partial 文本，作为 transcript
    /// 兜底返回；否则才报错。配合 `last_partial_text` 实现「至少不丢用户已识别出的话」。
    fn fallback_to_partial_or_error(&self, err: VolcengineASRError) {
        let (partial, duration_ms, asr_first_partial_ms) = {
            let st = self.state.lock();
            (
                st.last_partial_text.clone(),
                st.start
                    .map(|s| s.elapsed().as_millis() as u64)
                    .unwrap_or(0),
                st.first_partial_ms,
            )
        };
        if !partial.is_empty() {
            log::warn!(
                "[asr] {}; 使用 partial 兜底（{} 字）",
                err,
                partial.chars().count()
            );
            self.signal_success(RawTranscript {
                text: partial,
                duration_ms,
                asr_first_partial_ms,
            });
        } else {
            self.signal_error(err);
        }
        self.state.lock().is_connected = false;
        *self.audio_tx.lock() = None;
    }
}

impl AudioConsumer for VolcengineStreamingASR {
    fn consume_pcm_chunk(&self, pcm: &[u8]) {
        // 单 worker 串行 send 模式：在 state 锁内 drain 并分配 seq（seq 单调），
        // 然后把 (seq, chunk) push 进 mpsc。worker 端按入队顺序 send，
        // 哪怕跨多个 consume 调用、多个 spawn 也不会再有 writer 锁竞争。
        let chunks: Vec<(i32, Vec<u8>)> = {
            let mut st = self.state.lock();
            if !st.is_connected {
                return;
            }
            st.pending_audio.extend_from_slice(pcm);

            let mut out: Vec<(i32, Vec<u8>)> = Vec::new();
            while st.pending_audio.len() >= TARGET_AUDIO_CHUNK_BYTES {
                let chunk: Vec<u8> = st.pending_audio.drain(..TARGET_AUDIO_CHUNK_BYTES).collect();
                let seq = st.next_sequence;
                st.next_sequence += 1;
                st.bytes_sent += chunk.len();
                st.frames_sent += 1;
                out.push((seq, chunk));
            }
            out
        };

        if chunks.is_empty() {
            return;
        }
        let Some(tx) = self.audio_tx.lock().as_ref().cloned() else {
            return;
        };

        for entry in chunks {
            // pending_sends 必须在 tx.send 之前 +1：否则 worker 可能先 recv + 发送 +
            // 减 1，把 usize 计数器 underflow。
            self.pending_sends.fetch_add(1, Ordering::SeqCst);
            if tx.send(entry).is_err() {
                // worker 已退出（cancel / 错误路径里 audio_tx 被 take）。
                // 撤销刚才的 +1，避免 send_last_frame 的 wait 永远等不到 0。
                if self.pending_sends.fetch_sub(1, Ordering::SeqCst) == 1 {
                    self.send_done.notify_waiters();
                }
                log::warn!("[asr] audio queue closed; dropping subsequent frames");
                return;
            }
        }
    }
}

async fn send_binary(writer: &SharedWriter, data: Vec<u8>) -> Result<(), VolcengineASRError> {
    let mut guard = writer.lock().await;
    let Some(sink) = guard.as_mut() else {
        return Err(VolcengineASRError::ConnectionFailed(
            "websocket not open".into(),
        ));
    };
    sink.send(Message::Binary(data))
        .await
        .map_err(|e| VolcengineASRError::ConnectionFailed(e.to_string()))
}

fn hex_prefix(data: &[u8], n: usize) -> String {
    data.iter()
        .take(n)
        .map(|b| format!("{:02x}", b))
        .collect::<Vec<_>>()
        .join("")
}

fn normalized_result(json: &Value) -> Option<&Value> {
    if let Some(obj) = json.get("result") {
        if obj.is_object() {
            return Some(obj);
        }
        if let Some(arr) = obj.as_array() {
            if let Some(first) = arr.first() {
                return Some(first);
            }
        }
    }
    if json.get("text").and_then(|v| v.as_str()).is_some() {
        return Some(json);
    }
    None
}

fn asr_response_log_summary(json: &Value, final_frame: bool) -> String {
    let mut parts = vec![format!("final_frame={final_frame}")];
    if let Some(duration) = json
        .pointer("/audio_info/duration")
        .or_else(|| json.pointer("/result/audio_info/duration"))
        .and_then(|v| v.as_u64())
    {
        parts.push(format!("duration_ms={duration}"));
    }
    if let Some(result) = normalized_result(json) {
        let mut text_chars = result
            .get("text")
            .and_then(|v| v.as_str())
            .map(|text| text.chars().count())
            .unwrap_or(0);
        if let Some(utterances) = result.get("utterances").and_then(|v| v.as_array()) {
            let utterance_text_chars: usize = utterances
                .iter()
                .filter_map(|u| u.get("text").and_then(|t| t.as_str()))
                .map(|text| text.chars().count())
                .sum();
            if utterance_text_chars > 0 {
                text_chars = utterance_text_chars;
            }
            let definite_count = utterances
                .iter()
                .filter(|u| u.get("definite").and_then(|v| v.as_bool()) == Some(true))
                .count();
            parts.push(format!("utterances={}", utterances.len()));
            parts.push(format!("definite={definite_count}"));
        }
        parts.push(format!("text_chars={text_chars}"));
    } else {
        parts.push("result=absent".into());
    }
    parts.join(" ")
}

fn hotword_context(entries: &[DictionaryHotword]) -> Option<String> {
    let mut seen: Vec<String> = Vec::new();
    for entry in entries {
        if !entry.enabled {
            continue;
        }
        let trimmed = entry.phrase.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.iter().any(|w| w.eq_ignore_ascii_case(trimmed)) {
            continue;
        }
        seen.push(trimmed.to_string());
        if seen.len() >= HOTWORD_CAP {
            break;
        }
    }
    if seen.is_empty() {
        return None;
    }
    let words: Vec<Value> = seen.into_iter().map(|w| json!({ "word": w })).collect();
    let payload = json!({ "hotwords": words });
    serde_json::to_string(&payload).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotword_context_dedupes_case_insensitively_and_caps() {
        let mut entries = vec![
            DictionaryHotword {
                phrase: "Foo".into(),
                enabled: true,
            },
            DictionaryHotword {
                phrase: "foo".into(),
                enabled: true,
            },
            DictionaryHotword {
                phrase: "  ".into(),
                enabled: true,
            },
            DictionaryHotword {
                phrase: "Bar".into(),
                enabled: false,
            },
            DictionaryHotword {
                phrase: "Baz".into(),
                enabled: true,
            },
        ];
        for i in 0..200 {
            entries.push(DictionaryHotword {
                phrase: format!("w{}", i),
                enabled: true,
            });
        }
        let ctx = hotword_context(&entries).expect("should produce JSON");
        assert!(ctx.contains("\"hotwords\""));
        assert!(ctx.contains("Foo"));
        assert!(ctx.contains("Baz"));
        assert!(!ctx.contains("Bar"));
        let count = ctx.matches("\"word\"").count();
        assert!(count <= HOTWORD_CAP);
    }

    #[test]
    fn hotword_context_returns_none_when_all_disabled() {
        let entries = vec![DictionaryHotword {
            phrase: "Foo".into(),
            enabled: false,
        }];
        assert!(hotword_context(&entries).is_none());
    }

    #[test]
    fn asr_response_log_summary_redacts_transcript_text() {
        let payload = json!({
            "audio_info": { "duration": 1234 },
            "result": {
                "text": "不能进日志",
                "utterances": [
                    { "text": "第一句", "definite": true },
                    { "text": "第二句", "definite": false }
                ]
            }
        });

        let summary = asr_response_log_summary(&payload, true);

        assert!(summary.contains("final_frame=true"));
        assert!(summary.contains("duration_ms=1234"));
        assert!(summary.contains("utterances=2"));
        assert!(summary.contains("definite=1"));
        assert!(summary.contains("text_chars=6"));
        assert!(!summary.contains("不能进日志"));
        assert!(!summary.contains("第一句"));
        assert!(!summary.contains("第二句"));
    }

    #[test]
    fn default_resource_id_is_sauc_duration() {
        assert_eq!(
            VolcengineCredentials::default_resource_id(),
            "volc.bigasr.sauc.duration"
        );
    }

    #[test]
    fn known_resource_ids_cover_seed_and_big_models() {
        assert_eq!(
            VolcengineCredentials::known_resource_ids(),
            &[
                "volc.seedasr.sauc.duration",
                "volc.seedasr.sauc.concurrent",
                "volc.bigasr.sauc.duration",
                "volc.bigasr.sauc.concurrent",
            ]
        );
    }

    #[test]
    fn websocket_403_maps_to_credentials_rejected() {
        let response = tokio_tungstenite::tungstenite::http::Response::builder()
            .status(403)
            .body(None)
            .unwrap();
        let error = map_ws_connect_error(WsError::Http(response));

        assert!(matches!(error, VolcengineASRError::AuthenticationFailed));
        assert_eq!(error.to_string(), "凭据被拒（403）");
    }

    #[test]
    fn websocket_non_auth_http_error_keeps_status() {
        let response = tokio_tungstenite::tungstenite::http::Response::builder()
            .status(500)
            .body(None)
            .unwrap();
        let error = map_ws_connect_error(WsError::Http(response));

        assert!(matches!(
            error,
            VolcengineASRError::ConnectionFailed(ref message) if message == "HTTP 500"
        ));
    }

    #[test]
    fn relay_endpoint_and_site_token_override_upstream_credentials() {
        let mut credentials = VolcengineCredentials {
            endpoint: " wss://api.morewater.vip/asr/v3/sauc/bigmodel ".into(),
            api_key: "sk-test-site-token".into(),
            app_id: "old-app-id".into(),
            access_token: "old-access-token".into(),
            resource_id: "volc.seedasr.sauc.duration".into(),
        };
        assert_eq!(credentials.endpoint(), "wss://api.morewater.vip/asr/v3/sauc/bigmodel");
        let mut headers = HeaderMap::new();
        credentials.insert_auth_headers(&mut headers, "test-id").unwrap();
        assert_eq!(headers["X-Api-Key"], "sk-test-site-token");
        assert_eq!(headers["X-Api-Resource-Id"], "volc.seedasr.sauc.duration");
        assert!(!headers.contains_key("X-Api-App-Key"));
        assert!(!headers.contains_key("X-Api-Access-Key"));
        credentials.endpoint = " ".into();
        assert_eq!(credentials.endpoint(), ENDPOINT);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly provided test token and network"]
    async fn morewater_live_connection() {
        let asr = Arc::new(VolcengineStreamingASR::new(VolcengineCredentials {
            endpoint: "wss://api.morewater.vip/asr/v3/sauc/bigmodel".into(),
            api_key: std::env::var("STYPE_ASR_TEST_TOKEN").expect("test token required"),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: "volc.seedasr.sauc.duration".into(),
        }, Vec::new()));
        let result = tokio::time::timeout(Duration::from_secs(20), asr.open_session()).await;
        if let Ok(Ok(())) = &result {
            if let Ok(path) = std::env::var("STYPE_ASR_TEST_PCM") {
                let pcm = std::fs::read(path).expect("read 16k mono s16le test audio");
                for chunk in pcm.chunks(TARGET_AUDIO_CHUNK_BYTES) {
                    asr.consume_pcm_chunk(chunk);
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                asr.send_last_frame().await.expect("send last audio frame");
                let transcript = asr.await_final_result().await.expect("final transcript");
                assert!(!transcript.text.trim().is_empty(), "recognition must return text");
                if let Ok(expected) = std::env::var("STYPE_ASR_TEST_EXPECTED") {
                    assert!(transcript.text.contains(&expected), "transcript must contain fixture phrase");
                }
            }
        }
        asr.cancel();
        result.expect("connection timeout").expect("ASR connection failed");
    }

    #[test]
    fn api_key_auth_uses_new_console_header_only() {
        let credentials = VolcengineCredentials {
            endpoint: String::new(),
            api_key: "new-api-key".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: VolcengineCredentials::default_resource_id().into(),
        };
        assert!(credentials.is_configured());

        let mut headers = HeaderMap::new();
        credentials
            .insert_auth_headers(&mut headers, "connect-id")
            .expect("headers should be valid");

        assert_eq!(
            headers.get("X-Api-Key").and_then(|v| v.to_str().ok()),
            Some("new-api-key")
        );
        assert!(headers.get("X-Api-App-Key").is_none());
        assert!(headers.get("X-Api-Access-Key").is_none());
        assert_eq!(
            headers
                .get("X-Api-Resource-Id")
                .and_then(|v| v.to_str().ok()),
            Some(VolcengineCredentials::default_resource_id())
        );
        assert_eq!(
            headers
                .get("X-Api-Request-Id")
                .and_then(|v| v.to_str().ok()),
            Some("connect-id")
        );
        assert_eq!(
            headers.get("X-Api-Sequence").and_then(|v| v.to_str().ok()),
            Some("-1")
        );
    }

    #[test]
    fn legacy_auth_still_uses_app_and_access_headers() {
        let credentials = VolcengineCredentials {
            endpoint: String::new(),
            api_key: String::new(),
            app_id: "app".into(),
            access_token: "token".into(),
            resource_id: VolcengineCredentials::default_resource_id().into(),
        };
        assert!(credentials.is_configured());

        let mut headers = HeaderMap::new();
        credentials
            .insert_auth_headers(&mut headers, "connect-id")
            .expect("headers should be valid");

        assert!(headers.get("X-Api-Key").is_none());
        assert_eq!(
            headers.get("X-Api-App-Key").and_then(|v| v.to_str().ok()),
            Some("app")
        );
        assert_eq!(
            headers
                .get("X-Api-Access-Key")
                .and_then(|v| v.to_str().ok()),
            Some("token")
        );
    }

    #[tokio::test]
    async fn await_final_result_returns_error_when_final_frame_never_arrives() {
        let asr = VolcengineStreamingASR::new(
            VolcengineCredentials {
                endpoint: String::new(),
                api_key: String::new(),
                app_id: "app".into(),
                access_token: "token".into(),
                resource_id: VolcengineCredentials::default_resource_id().into(),
            },
            Vec::new(),
        );
        let (tx, rx) = oneshot::channel();
        asr.state.lock().final_tx = Some(tx);
        *asr.final_rx.lock() = Some(rx);

        let result = asr
            .await_final_result_with_timeout(std::time::Duration::from_millis(10))
            .await;

        assert!(matches!(
            result,
            Err(VolcengineASRError::FinalResultTimeout)
        ));
    }

    #[tokio::test]
    async fn await_final_result_rescues_streamed_partial_when_final_frame_stalls() {
        let asr = VolcengineStreamingASR::new(
            VolcengineCredentials {
                endpoint: String::new(),
                api_key: String::new(),
                app_id: "app".into(),
                access_token: "token".into(),
                resource_id: VolcengineCredentials::default_resource_id().into(),
            },
            Vec::new(),
        );
        let (_tx, rx) = oneshot::channel();
        // Keep `_tx` alive to simulate a dead/stalled WebSocket that never sends negative-seq final frame
        {
            let mut st = asr.state.lock();
            st.start = Some(Instant::now());
            st.first_partial_ms = Some(180);
            st.last_partial_text = "已经流式识别出的六十八个字长句绝不丢失".into();
        }
        *asr.final_rx.lock() = Some(rx);

        let rescued = asr
            .await_final_result_with_timeout(std::time::Duration::from_millis(15))
            .await
            .expect("must rescue streamed partial on final-frame stall");
        assert_eq!(rescued.text, "已经流式识别出的六十八个字长句绝不丢失");
        assert_eq!(rescued.asr_first_partial_ms, Some(180));
    }

    #[tokio::test]
    async fn ws_connect_budget_retries_immediately_when_first_attempt_stalls_or_eofs() {
        // Case A: First TCP handshake hangs without HTTP 101 upgrade; second upgrades immediately.
        let stall_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind stall mock");
        let stall_addr = stall_listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            let (hung_socket, _) = stall_listener.accept().await.expect("accept #1");
            let (healthy_socket, _) = stall_listener.accept().await.expect("accept #2");
            let _ws = tokio_tungstenite::accept_async(healthy_socket)
                .await
                .expect("ws upgrade #2");
            tokio::time::sleep(Duration::from_millis(250)).await;
            drop(hung_socket);
        });

        let stall_creds = VolcengineCredentials {
            endpoint: format!("ws://{stall_addr}"),
            api_key: "retry-stall-token".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: VolcengineCredentials::default_resource_id().into(),
        };
        let t0 = Instant::now();
        let (_cid, _ws) = connect_volcengine_ws_with_budget(&stall_creds, Duration::from_millis(50))
            .await
            .expect("second attempt must recover from stalled first socket");
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(
            (45..=220).contains(&elapsed_ms),
            "stalled first handshake must fail over at ~50ms budget, got {elapsed_ms}ms"
        );

        // Case B: First socket drops immediately (simulating proxy TLS handshake EOF); second upgrades.
        let eof_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind eof mock");
        let eof_addr = eof_listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            let (eof_socket, _) = eof_listener.accept().await.expect("accept #1");
            drop(eof_socket);
            let (healthy_socket, _) = eof_listener.accept().await.expect("accept #2");
            let _ws = tokio_tungstenite::accept_async(healthy_socket)
                .await
                .expect("ws upgrade #2");
            tokio::time::sleep(Duration::from_millis(120)).await;
        });

        let eof_creds = VolcengineCredentials {
            endpoint: format!("ws://{eof_addr}"),
            api_key: "retry-eof-token".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: VolcengineCredentials::default_resource_id().into(),
        };
        let (_cid2, _ws2) = connect_volcengine_ws_with_budget(&eof_creds, Duration::from_millis(300))
            .await
            .expect("second attempt must recover immediately from EOF on first socket");
    }

    #[tokio::test]
    async fn warm_ws_pool_retains_active_window_up_to_24s_and_evicts_expired() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind warm pool mock");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((sock, _)) = listener.accept().await {
                    let _ = tokio_tungstenite::accept_async(sock).await;
                }
            }
        });

        let creds = VolcengineCredentials {
            endpoint: format!("ws://{addr}"),
            api_key: "warm-window-token".into(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: VolcengineCredentials::default_resource_id().into(),
        };
        let fp = creds.warm_pool_fingerprint();

        // 19s old (< 24s WARM_WS_MAX_AGE, bridging the 18s active keep-warm interval) -> HIT
        let (cid1, ws1) = connect_volcengine_ws_once(&creds).await.expect("connect #1");
        *WARM_VOLC_WS_SLOT.lock() = Some(WarmVolcWsEntry {
            fingerprint: fp,
            connect_id: cid1.clone(),
            ws: ws1,
            created_at: Instant::now() - Duration::from_secs(19),
        });
        let hit = take_warm_volcengine_ws(&creds);
        assert!(hit.is_some(), "19s warm WS inside 24s window must hit");
        assert_eq!(hit.unwrap().0, cid1);

        // 26s old (> 24s WARM_WS_MAX_AGE) -> EVICTED
        let (cid2, ws2) = connect_volcengine_ws_once(&creds).await.expect("connect #2");
        *WARM_VOLC_WS_SLOT.lock() = Some(WarmVolcWsEntry {
            fingerprint: fp,
            connect_id: cid2,
            ws: ws2,
            created_at: Instant::now() - Duration::from_secs(26),
        });
        assert!(
            take_warm_volcengine_ws(&creds).is_none(),
            "26s stale warm WS must be evicted cleanly"
        );
    }
}
