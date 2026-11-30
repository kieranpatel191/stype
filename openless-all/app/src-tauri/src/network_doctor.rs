//! 本机网络/代理环境与上屏速度四维智能诊断引擎。
//!
//! 遵循仓库模块边界约定：本模块仅依赖 `crate::types` 与标准库/基础网络库，
//! 跨模块凭据与历史记录聚合统一在 `coordinator.rs` 完成并构造 `SpeedDoctorInput` 传入。

use std::net::IpAddr;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::types::{
    is_domestic_direct_host, is_loopback_host, DictationSession, DictationWaterfallSummary,
    EndpointRouteRace, LlmStreamingProbeResult, ProxyEnvironmentProbe, SpeedBottleneckKind,
    SpeedDoctorInput, SpeedDoctorReport, SpeedHealthGrade, SpeedRemedyAction,
    SpeedRemedyActionKind,
};

const PROBE_TIMEOUT_MS: u64 = 2_600;
const LLM_STREAM_PROBE_TIMEOUT_MS: u64 = 6_500;
const SUBPROCESS_TIMEOUT_MS: u64 = 450;
const HISTORY_WATERFALL_MAX_SAMPLES: usize = 20;

pub const CLASH_DIRECT_RULES_SNIPPET: &str = "\
PROCESS-NAME,openless,DIRECT
DOMAIN-SUFFIX,volces.com,DIRECT
DOMAIN-SUFFIX,bytedance.com,DIRECT
DOMAIN-SUFFIX,aliyuncs.com,DIRECT
DOMAIN-SUFFIX,deepseek.com,DIRECT
DOMAIN-SUFFIX,siliconflow.cn,DIRECT";

/// 判断解析出的 IP 是否落入 Clash / Surge / Mihomo / Stash 常用的 Fake-IP 网段（RFC 2544 `198.18.0.0/15`）。
pub fn is_fake_ip_addr(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
        }
        IpAddr::V6(_) => false,
    }
}

/// 解析 macOS `scutil --proxy` 输出，返回 `(http_enabled, socks_enabled, proxy_url)`。
pub fn parse_macos_scutil_proxy(output: &str) -> (bool, bool, Option<String>) {
    let mut kv = std::collections::HashMap::<&str, &str>::new();
    for line in output.lines() {
        if let Some((k, v)) = line.split_once(':') {
            kv.insert(k.trim(), v.trim());
        }
    }

    let https_enabled = kv.get("HTTPSEnable").copied() == Some("1");
    let http_enabled = kv.get("HTTPEnable").copied() == Some("1") || https_enabled;
    let socks_enabled = kv.get("SOCKSEnable").copied() == Some("1");

    let proxy_url = if https_enabled {
        match (kv.get("HTTPSProxy"), kv.get("HTTPSPort")) {
            (Some(host), Some(port)) if !host.is_empty() && !port.is_empty() => {
                Some(format!("http://{host}:{port}"))
            }
            _ => None,
        }
    } else if http_enabled {
        match (kv.get("HTTPProxy"), kv.get("HTTPPort")) {
            (Some(host), Some(port)) if !host.is_empty() && !port.is_empty() => {
                Some(format!("http://{host}:{port}"))
            }
            _ => None,
        }
    } else if socks_enabled {
        match (kv.get("SOCKSProxy"), kv.get("SOCKSPort")) {
            (Some(host), Some(port)) if !host.is_empty() && !port.is_empty() => {
                Some(format!("socks5h://{host}:{port}"))
            }
            _ => None,
        }
    } else {
        None
    };

    (http_enabled, socks_enabled, proxy_url)
}

/// 解析 macOS `/sbin/ifconfig` 输出，仅提取绑定了 IPv4 (`inet `) 地址的活跃 `utun*` 虚拟网卡，
/// 排除 macOS 系统服务（iCloud/AirDrop）默认创建的纯 IPv6 `fe80::` 空闲 `utun0..3`。
pub fn parse_macos_active_tun_interfaces(ifconfig_output: &str) -> Vec<String> {
    let mut active = Vec::new();
    let mut current_utun: Option<String> = None;
    let mut current_has_ipv4 = false;

    for line in ifconfig_output.lines() {
        let starts_new_iface = !line.starts_with('\t') && !line.starts_with(' ') && line.contains(':');
        if starts_new_iface {
            if let (Some(name), true) = (current_utun.take(), current_has_ipv4) {
                active.push(name);
            }
            current_has_ipv4 = false;
            let name = line.split(':').next().unwrap_or("").trim();
            if name.starts_with("utun") {
                current_utun = Some(name.to_string());
            }
            continue;
        }

        if current_utun.is_some() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("inet ") {
                current_has_ipv4 = true;
            }
        }
    }

    if let (Some(name), true) = (current_utun.take(), current_has_ipv4) {
        active.push(name);
    }
    active
}

fn read_env_proxy_url() -> Option<String> {
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

async fn run_quick_command(program: &str, args: &[&str]) -> Option<String> {
    let fut = tokio::process::Command::new(program).args(args).output();
    let output = tokio::time::timeout(Duration::from_millis(SUBPROCESS_TIMEOUT_MS), fut)
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn normalize_probe_http_url(raw_url: &str) -> Option<(String, String)> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        trimmed.to_string()
    };

    let parsed = reqwest::Url::parse(&normalized).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let origin = match parsed.port() {
        Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
        None => format!("{}://{}", parsed.scheme(), host),
    };
    Some((origin, host))
}

async fn resolve_host_ips(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip];
    }
    let lookup = tokio::time::timeout(
        Duration::from_millis(900),
        tokio::net::lookup_host((host, 443)),
    )
    .await;
    let Ok(Ok(addrs)) = lookup else {
        return Vec::new();
    };
    let mut ips = Vec::new();
    for sock in addrs {
        if !ips.contains(&sock.ip()) {
            ips.push(sock.ip());
        }
    }
    ips
}

async fn probe_proxy_environment(
    asr_url: Option<&str>,
    llm_url: Option<&str>,
    llm_upstream_url: Option<&str>,
) -> (ProxyEnvironmentProbe, Option<String>) {
    let env_proxy = read_env_proxy_url();
    let env_proxy_configured = env_proxy.is_some();

    #[allow(unused_mut)]
    let mut system_http_proxy_enabled = false;
    #[allow(unused_mut)]
    let mut system_socks_proxy_enabled = false;
    #[allow(unused_mut)]
    let mut scutil_proxy_url: Option<String> = None;
    #[allow(unused_mut)]
    let mut tun_interface_names = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let (scutil_out, ifconfig_out) = tokio::join!(
            run_quick_command("/usr/sbin/scutil", &["--proxy"]),
            run_quick_command("/sbin/ifconfig", &[]),
        );
        if let Some(text) = scutil_out {
            let (http_on, socks_on, url) = parse_macos_scutil_proxy(&text);
            system_http_proxy_enabled = http_on;
            system_socks_proxy_enabled = socks_on;
            scutil_proxy_url = url;
        }
        if let Some(text) = ifconfig_out {
            tun_interface_names = parse_macos_active_tun_interfaces(&text);
        }
    }

    let loopback_accelerator_active = llm_url
        .and_then(normalize_probe_http_url)
        .is_some_and(|(_, host)| is_loopback_host(&host));

    let mut domestic_hosts = Vec::new();
    for candidate in [asr_url, llm_upstream_url.or(llm_url)]
        .into_iter()
        .flatten()
    {
        if let Some((_, host)) = normalize_probe_http_url(candidate) {
            if is_domestic_direct_host(&host) && !domestic_hosts.contains(&host) {
                domestic_hosts.push(host);
            }
        }
    }

    let mut resolved_ips = Vec::new();
    let mut fake_ip_hijacked = false;
    for host in &domestic_hosts {
        for ip in resolve_host_ips(host).await {
            if is_fake_ip_addr(ip) {
                fake_ip_hijacked = true;
            }
            let text = ip.to_string();
            if !resolved_ips.contains(&text) {
                resolved_ips.push(text);
            }
        }
    }

    let effective_proxy_url = scutil_proxy_url.or(env_proxy);
    (
        ProxyEnvironmentProbe {
            env_proxy_configured,
            system_http_proxy_enabled,
            system_socks_proxy_enabled,
            tun_interface_detected: !tun_interface_names.is_empty() || fake_ip_hijacked,
            tun_interface_names,
            fake_ip_hijacked,
            resolved_ips,
            loopback_accelerator_active,
        },
        effective_proxy_url,
    )
}

async fn measure_http_rtt(client: &reqwest::Client, url: &str) -> Result<u64, String> {
    let started = Instant::now();
    let response = client
        .get(url)
        .header("Connection", "close")
        .send()
        .await
        .map_err(|err| sanitize_probe_error(&err.to_string()))?;
    let _status = response.status();
    Ok(started.elapsed().as_millis().max(1) as u64)
}

fn sanitize_probe_error(raw: &str) -> String {
    let compact = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    compact.chars().take(120).collect()
}

async fn probe_endpoint_race(
    target_label: &str,
    probe_url: Option<&str>,
    is_local: bool,
    stype_bypasses_system_proxy: bool,
    effective_proxy_url: Option<&str>,
    run_live_network: bool,
) -> EndpointRouteRace {
    if is_local {
        return EndpointRouteRace {
            target_label: target_label.to_string(),
            host: "local-device".to_string(),
            is_domestic: true,
            is_local: true,
            stype_bypasses_system_proxy: true,
            direct_ms: Some(0),
            direct_error: None,
            proxy_ms: None,
            proxy_error: None,
            detour_slowdown_ratio: None,
            physical_nic_ms: Some(0),
        };
    }

    let Some((origin, host)) = probe_url.and_then(normalize_probe_http_url) else {
        return EndpointRouteRace {
            target_label: target_label.to_string(),
            host: String::new(),
            is_domestic: false,
            is_local: false,
            stype_bypasses_system_proxy,
            direct_ms: None,
            direct_error: None,
            proxy_ms: None,
            proxy_error: None,
            detour_slowdown_ratio: None,
            physical_nic_ms: None,
        };
    };

    let is_domestic = is_domestic_direct_host(&host) || is_loopback_host(&host);
    if !run_live_network {
        return EndpointRouteRace {
            target_label: target_label.to_string(),
            host,
            is_domestic,
            is_local: false,
            stype_bypasses_system_proxy,
            direct_ms: None,
            direct_error: None,
            proxy_ms: None,
            proxy_error: None,
            detour_slowdown_ratio: None,
            physical_nic_ms: None,
        };
    }

    let direct_client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS))
        .connect_timeout(Duration::from_millis(1_800))
        .build();

    let proxy_client = if !is_loopback_host(&host) {
        effective_proxy_url.and_then(|proxy_url| {
            let proxy = reqwest::Proxy::all(proxy_url).ok()?;
            reqwest::Client::builder()
                .proxy(proxy)
                .timeout(Duration::from_millis(PROBE_TIMEOUT_MS))
                .connect_timeout(Duration::from_millis(1_800))
                .build()
                .ok()
        })
    } else {
        None
    };

    let direct_fut = async {
        match direct_client {
            Ok(ref client) => measure_http_rtt(client, &origin).await,
            Err(err) => Err(sanitize_probe_error(&err.to_string())),
        }
    };
    let proxy_fut = async {
        match proxy_client {
            Some(ref client) => Some(measure_http_rtt(client, &origin).await),
            None => None,
        }
    };

    let phys_host = host.clone();
    let phys_origin = origin.clone();
    let phys_fut = async move {
        if is_loopback_host(&phys_host) {
            return None;
        }
        tokio::task::spawn_blocking(move || probe_physical_nic_tcp_rtt(&phys_origin, &phys_host))
            .await
            .ok()
            .flatten()
    };

    let (direct_res, proxy_res, physical_nic_ms) = tokio::join!(direct_fut, proxy_fut, phys_fut);
    let (direct_ms, direct_error) = match direct_res {
        Ok(ms) => (Some(ms), None),
        Err(err) => (None, Some(err)),
    };
    let (proxy_ms, proxy_error) = match proxy_res {
        Some(Ok(ms)) => (Some(ms), None),
        Some(Err(err)) => (None, Some(err)),
        None => (None, None),
    };

    let detour_slowdown_ratio = match (direct_ms, proxy_ms) {
        (Some(d), Some(p)) if d > 0 => Some(((p as f64 / d as f64) * 10.0).round() / 10.0),
        _ => None,
    };

    EndpointRouteRace {
        target_label: target_label.to_string(),
        host,
        is_domestic,
        is_local: false,
        stype_bypasses_system_proxy,
        direct_ms,
        direct_error,
        proxy_ms,
        proxy_error,
        detour_slowdown_ratio,
        physical_nic_ms,
    }
}

#[cfg(target_os = "macos")]
fn probe_physical_nic_tcp_rtt(origin: &str, host: &str) -> Option<u64> {
    use std::ffi::CString;
    use std::net::ToSocketAddrs;

    const IP_BOUND_IF: libc::c_int = 25;

    let port = reqwest::Url::parse(origin)
        .ok()
        .and_then(|u| u.port_or_known_default())
        .unwrap_or(443);
    let if_name = detect_macos_active_physical_interface()?;
    let c_if = CString::new(if_name).ok()?;
    let if_index = unsafe { libc::if_nametoindex(c_if.as_ptr()) };
    if if_index == 0 {
        return None;
    }

    let addr = (host, port)
        .to_socket_addrs()
        .ok()?
        .find(|sa| sa.is_ipv4() && !is_fake_ip_addr(sa.ip()))?;
    let std::net::SocketAddr::V4(v4) = addr else {
        return None;
    };

    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return None;
        }
        struct FdGuard(libc::c_int);
        impl Drop for FdGuard {
            fn drop(&mut self) {
                unsafe {
                    libc::close(self.0);
                }
            }
        }
        let _guard = FdGuard(fd);

        let idx_val = if_index as libc::c_int;
        if libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            IP_BOUND_IF,
            &idx_val as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        ) != 0
        {
            return None;
        }

        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) != 0 {
            return None;
        }

        let sin = libc::sockaddr_in {
            sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: v4.port().to_be(),
            sin_addr: libc::in_addr {
                s_addr: u32::from_ne_bytes(v4.ip().octets()),
            },
            sin_zero: [0; 8],
        };

        let started = Instant::now();
        let rc = libc::connect(
            fd,
            &sin as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        );
        if rc == 0 {
            return Some(started.elapsed().as_millis().max(1) as u64);
        }
        let errno = *libc::__error();
        if errno != libc::EINPROGRESS {
            return None;
        }

        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        let poll_rc = libc::poll(&mut pfd, 1, 1_200);
        if poll_rc <= 0 || (pfd.revents & libc::POLLOUT) == 0 {
            return None;
        }

        let mut so_error: libc::c_int = 0;
        let mut opt_len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            &mut so_error as *const _ as *mut libc::c_void,
            &mut opt_len,
        ) != 0
            || so_error != 0
        {
            return None;
        }

        Some(started.elapsed().as_millis().max(1) as u64)
    }
}

#[cfg(target_os = "macos")]
fn detect_macos_active_physical_interface() -> Option<String> {
    let out = std::process::Command::new("ifconfig").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut current: Option<String> = None;
    let mut has_ipv4 = false;
    let mut active = false;

    let is_candidate_phys = |name: &str| {
        name.starts_with("en")
            && !name.starts_with("utun")
            && !name.starts_with("awdl")
            && !name.starts_with("llw")
    };

    for line in text.lines() {
        if !line.starts_with('\t') && !line.starts_with(' ') {
            if let Some(prev) = current.take() {
                if is_candidate_phys(&prev) && has_ipv4 && active {
                    return Some(prev);
                }
            }
            current = line.split(':').next().map(|s| s.trim().to_string());
            has_ipv4 = false;
            active = false;
        } else {
            let trimmed = line.trim();
            if trimmed.starts_with("inet ") && !trimmed.starts_with("inet 127.") {
                has_ipv4 = true;
            } else if trimmed == "status: active" {
                active = true;
            }
        }
    }
    if let Some(prev) = current {
        if is_candidate_phys(&prev) && has_ipv4 && active {
            return Some(prev);
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn probe_physical_nic_tcp_rtt(_origin: &str, _host: &str) -> Option<u64> {
    None
}

/// 向当前激活的 OpenAI-compatible LLM 发送极短流式探测请求，真实测量：
/// 1) 建连与响应头耗时 (`connect_and_headers_ms`)
/// 2) 首字到达时间 (`ttft_ms`)
/// 3) 推理空转 token (`reasoning_tokens`) 与前缀缓存命中 (`cached_prompt_tokens`)
pub async fn probe_llm_streaming(
    provider_id: &str,
    base_url: Option<&str>,
    api_key: Option<&str>,
    model: &str,
    thinking_enabled: bool,
    bypass_proxy: bool,
) -> LlmStreamingProbeResult {
    let Some(raw_base) = base_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return LlmStreamingProbeResult {
            probed: false,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            connect_and_headers_ms: None,
            ttft_ms: None,
            total_ms: None,
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: None,
        };
    };

    if provider_id == "gemini" || provider_id == "codex_oauth" {
        return LlmStreamingProbeResult {
            probed: false,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            connect_and_headers_ms: None,
            ttft_ms: None,
            total_ms: None,
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: None,
        };
    }

    let trimmed_base = raw_base
        .trim_end_matches("/chat/completions")
        .trim_end_matches('/');
    let is_loopback = normalize_probe_http_url(trimmed_base)
        .is_some_and(|(_, host)| is_loopback_host(&host));
    let key = api_key.unwrap_or("").trim();
    if key.is_empty() && !is_loopback {
        return LlmStreamingProbeResult {
            probed: false,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            connect_and_headers_ms: None,
            ttft_ms: None,
            total_ms: None,
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: None,
        };
    }

    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_millis(LLM_STREAM_PROBE_TIMEOUT_MS))
        .connect_timeout(Duration::from_millis(2_200));
    if bypass_proxy || is_loopback {
        builder = builder.no_proxy();
    }
    let Ok(client) = builder.build() else {
        return LlmStreamingProbeResult {
            probed: true,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            connect_and_headers_ms: None,
            ttft_ms: None,
            total_ms: None,
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: Some("client build error".into()),
        };
    };

    let url = format!("{trimmed_base}/chat/completions");
    let mut body = json!({
        "model": model,
        "stream": true,
        "max_tokens": 8,
        "temperature": 0.0,
        "stream_options": { "include_usage": true },
        "messages": [
            { "role": "user", "content": "只回复OK" }
        ]
    });

    if provider_id == "ark" {
        body["thinking"] = json!({
            "type": if thinking_enabled { "enabled" } else { "disabled" }
        });
    } else if matches!(provider_id, "alibabaCoding" | "siliconflow") {
        body["enable_thinking"] = json!(thinking_enabled);
    }

    let started = Instant::now();
    let mut req = client.post(&url).json(&body);
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }

    let response = match req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            return LlmStreamingProbeResult {
                probed: true,
                provider_id: provider_id.to_string(),
                model: model.to_string(),
                connect_and_headers_ms: None,
                ttft_ms: None,
                total_ms: None,
                reasoning_tokens: None,
                cached_prompt_tokens: None,
                suspected_thinking_stall_ms: None,
                error: Some(sanitize_probe_error(&err.to_string())),
            };
        }
    };

    let connect_and_headers_ms = started.elapsed().as_millis().max(1) as u64;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        return LlmStreamingProbeResult {
            probed: true,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            connect_and_headers_ms: Some(connect_and_headers_ms),
            ttft_ms: None,
            total_ms: Some(connect_and_headers_ms),
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: Some(format!("HTTP {code}")),
        };
    }

    let mut ttft_ms: Option<u64> = None;
    let mut reasoning_tokens_from_usage: Option<u32> = None;
    let mut reasoning_delta_chunks: u32 = 0;
    let mut cached_prompt_tokens: Option<u32> = None;
    let mut pending = String::new();
    let mut stream = response.bytes_stream();

    while let Some(item) = stream.next().await {
        let Ok(chunk) = item else {
            break;
        };
        pending.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(newline_pos) = pending.find('\n') {
            let line = pending[..newline_pos].trim().to_string();
            pending.drain(..=newline_pos);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let payload = data.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            let Ok(parsed) = serde_json::from_str::<Value>(payload) else {
                continue;
            };

            if let Some(delta) = parsed.pointer("/choices/0/delta") {
                if delta
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                {
                    reasoning_delta_chunks = reasoning_delta_chunks.saturating_add(1);
                }
                if delta
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                    && ttft_ms.is_none()
                {
                    ttft_ms = Some(started.elapsed().as_millis().max(1) as u64);
                }
            }

            if let Some(usage) = parsed.get("usage") {
                if let Some(rt) = usage
                    .pointer("/completion_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
                {
                    reasoning_tokens_from_usage = Some(rt as u32);
                }
                let cached = usage
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
                    .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64));
                if let Some(ct) = cached {
                    cached_prompt_tokens = Some(ct as u32);
                }
            }
        }
    }

    let total_ms = started.elapsed().as_millis().max(1) as u64;
    let effective_ttft = ttft_ms.unwrap_or(total_ms);
    let reasoning_tokens = reasoning_tokens_from_usage.or_else(|| {
        if reasoning_delta_chunks > 0 {
            Some(reasoning_delta_chunks)
        } else {
            None
        }
    });

    let gap_after_headers = effective_ttft.saturating_sub(connect_and_headers_ms);
    let suspected_thinking_stall_ms = if reasoning_tokens.unwrap_or(0) > 0
        || (thinking_enabled && gap_after_headers >= 750)
    {
        Some(gap_after_headers)
    } else {
        None
    };

    LlmStreamingProbeResult {
        probed: true,
        provider_id: provider_id.to_string(),
        model: model.to_string(),
        connect_and_headers_ms: Some(connect_and_headers_ms),
        ttft_ms: Some(effective_ttft),
        total_ms: Some(total_ms),
        reasoning_tokens,
        cached_prompt_tokens,
        suspected_thinking_stall_ms,
        error: None,
    }
}

/// 聚合最近 `max_samples` 条成功听写会话的分段耗时瀑布流统计。
pub fn summarize_dictation_waterfall(
    sessions: &[DictationSession],
    max_samples: usize,
) -> DictationWaterfallSummary {
    let mut totals = Vec::new();
    let mut mic_vals = Vec::new();
    let mut asr_vals = Vec::new();
    let mut llm_first_vals = Vec::new();
    let mut llm_span_vals = Vec::new();
    let mut insert_span_vals = Vec::new();
    let mut fast_bypass_count = 0usize;

    for session in sessions
        .iter()
        .filter(|s| s.error_code.is_none() && s.latency.is_some())
        .take(max_samples)
    {
        let Some(lat) = session.latency.as_ref() else {
            continue;
        };
        if lat.fast_bypass_reason.is_some() {
            fast_bypass_count += 1;
        }
        if let Some(total) = lat.total_ms.filter(|&v| v > 0) {
            totals.push(total);
        }
        if let Some(mic) = lat.mic_ready_ms.filter(|&v| v > 0) {
            mic_vals.push(mic);
        }
        if let Some(asr) = lat.asr_final_ms {
            asr_vals.push(asr);
            if let Some(llm_done) = lat.llm_done_ms {
                llm_span_vals.push(llm_done.saturating_sub(asr));
                if let Some(ins_done) = lat.insert_done_ms.or(lat.total_ms) {
                    insert_span_vals.push(ins_done.saturating_sub(llm_done));
                }
            } else if let Some(ins_done) = lat.insert_done_ms.or(lat.total_ms) {
                insert_span_vals.push(ins_done.saturating_sub(asr));
            }
        }
        if let Some(first_tok) = lat.llm_first_token_ms {
            let base = lat.asr_final_ms.unwrap_or(0);
            llm_first_vals.push(first_tok.saturating_sub(base));
        }
    }

    totals.sort_unstable();
    let sample_count = totals.len();
    let median_total_ms = percentile_sorted(&totals, 50);
    let p90_total_ms = percentile_sorted(&totals, 90);

    DictationWaterfallSummary {
        sample_count,
        median_total_ms,
        p90_total_ms,
        avg_mic_ready_ms: mean_u64(&mic_vals),
        avg_asr_final_ms: mean_u64(&asr_vals),
        avg_llm_first_token_ms: mean_u64(&llm_first_vals),
        avg_llm_done_ms: mean_u64(&llm_span_vals),
        avg_insert_ms: mean_u64(&insert_span_vals),
        fast_bypass_count,
    }
}

fn percentile_sorted(sorted: &[u64], pct: usize) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted.get(idx).copied()
}

fn mean_u64(values: &[u64]) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let sum: u128 = values.iter().map(|&v| u128::from(v)).sum();
    Some((sum / (values.len() as u128)) as u64)
}

pub fn evaluate_speed_verdict(
    input: &SpeedDoctorInput,
    proxy_env: &ProxyEnvironmentProbe,
    asr_race: &EndpointRouteRace,
    llm_race: &EndpointRouteRace,
    llm_probe: &LlmStreamingProbeResult,
    waterfall: &DictationWaterfallSummary,
) -> (
    SpeedHealthGrade,
    SpeedBottleneckKind,
    Option<u64>,
    Option<u64>,
    Vec<SpeedRemedyAction>,
) {
    let mut remedies = Vec::new();

    if !input.asr_configured {
        remedies.push(SpeedRemedyAction {
            kind: SpeedRemedyActionKind::OpenProviderSettings,
            payload: None,
        });
        return (
            SpeedHealthGrade::Bottleneck,
            SpeedBottleneckKind::Unconfigured,
            None,
            None,
            remedies,
        );
    }

    let estimated_ms = waterfall.median_total_ms.or_else(|| {
        let asr_part = asr_race.direct_ms.unwrap_or(80);
        let llm_part = llm_probe
            .ttft_ms
            .or(llm_race.direct_ms)
            .or(llm_race.proxy_ms)
            .unwrap_or(0);
        if asr_part == 0 && llm_part == 0 {
            None
        } else {
            Some(asr_part + llm_part + 45)
        }
    });

    // 1. 隐藏思考链空转（最常见的大幅拖慢源：明明连接仅 40ms，首字却要 2~4s）
    if let Some(stall_ms) = llm_probe.suspected_thinking_stall_ms.filter(|&ms| ms >= 550) {
        if input.llm_thinking_enabled {
            remedies.push(SpeedRemedyAction {
                kind: SpeedRemedyActionKind::DisableLlmThinking,
                payload: None,
            });
        } else {
            remedies.push(SpeedRemedyAction {
                kind: SpeedRemedyActionKind::OpenProviderSettings,
                payload: None,
            });
        }
        return (
            if stall_ms >= 1_600 {
                SpeedHealthGrade::Bottleneck
            } else {
                SpeedHealthGrade::Slow
            },
            SpeedBottleneckKind::LlmHiddenThinking,
            estimated_ms,
            Some(stall_ms.saturating_sub(180)),
            remedies,
        );
    }

    // 2. Clash / Surge TUN 流量层劫持国内接口（覆盖 Fake-IP 与 redir-host 物理网卡比对双模态）
    let domestic_direct_slow = [asr_race, llm_race]
        .iter()
        .filter(|r| r.is_domestic && !r.is_local)
        .filter_map(|r| r.direct_ms)
        .max()
        .unwrap_or(0);
    let tun_phys_detour_savings = if proxy_env.tun_interface_detected {
        [asr_race, llm_race]
            .iter()
            .filter(|r| r.is_domestic && !r.is_local)
            .filter_map(|r| match (r.direct_ms, r.physical_nic_ms) {
                (Some(d), Some(p)) if d >= p.saturating_add(220) && d >= p * 2 => {
                    Some(d.saturating_sub(p))
                }
                _ => None,
            })
            .max()
    } else {
        None
    };
    if (proxy_env.fake_ip_hijacked && domestic_direct_slow >= 320)
        || tun_phys_detour_savings.is_some()
    {
        remedies.push(SpeedRemedyAction {
            kind: SpeedRemedyActionKind::CopyClashDirectRules,
            payload: Some(CLASH_DIRECT_RULES_SNIPPET.to_string()),
        });
        let savings = tun_phys_detour_savings.unwrap_or_else(|| domestic_direct_slow.saturating_sub(55));
        return (
            if domestic_direct_slow >= 900 {
                SpeedHealthGrade::Bottleneck
            } else {
                SpeedHealthGrade::Slow
            },
            SpeedBottleneckKind::TunFakeIpHijack,
            estimated_ms,
            Some(savings),
            remedies,
        );
    }

    // 3. 系统代理绕路（国内服务走代理显著慢于直连，或未命中直连白名单的自定义国内网关）
    for race in [llm_race, asr_race] {
        if let (Some(direct_ms), Some(proxy_ms)) = (race.direct_ms, race.proxy_ms) {
            if proxy_ms >= direct_ms.saturating_add(300) && proxy_ms >= direct_ms * 2 {
                if !race.stype_bypasses_system_proxy || proxy_env.fake_ip_hijacked {
                    remedies.push(SpeedRemedyAction {
                        kind: SpeedRemedyActionKind::CopyClashDirectRules,
                        payload: Some(CLASH_DIRECT_RULES_SNIPPET.to_string()),
                    });
                    return (
                        SpeedHealthGrade::Slow,
                        SpeedBottleneckKind::ProxyDetourDomestic,
                        estimated_ms,
                        Some(proxy_ms.saturating_sub(direct_ms)),
                        remedies,
                    );
                }
            }
        }
    }

    // 4. 海外接口直连不通/极慢但缺少可用系统代理
    for race in [llm_race, asr_race] {
        if !race.is_domestic && !race.is_local && !race.host.is_empty() {
            let direct_failed = race.direct_error.is_some() && race.proxy_ms.is_none();
            if direct_failed {
                remedies.push(SpeedRemedyAction {
                    kind: SpeedRemedyActionKind::OpenProviderSettings,
                    payload: None,
                });
                return (
                    SpeedHealthGrade::Bottleneck,
                    SpeedBottleneckKind::MissingProxyOverseas,
                    estimated_ms,
                    None,
                    remedies,
                );
            }
        }
    }

    // 5. 蓝牙耳机（HFP 协议切换）导致麦克风唤醒偏慢
    if let Some(mic_ms) = waterfall.avg_mic_ready_ms.filter(|&ms| ms >= 520) {
        remedies.push(SpeedRemedyAction {
            kind: SpeedRemedyActionKind::SwitchToBuiltInMicrophone,
            payload: None,
        });
        return (
            SpeedHealthGrade::Slow,
            SpeedBottleneckKind::MicWakeSlow,
            estimated_ms,
            Some(mic_ms.saturating_sub(80)),
            remedies,
        );
    }

    // 6. 常规推荐：若尚未开启短句极速免润色直通，提供一键提速动作
    if !input.short_utterance_bypass_enabled {
        remedies.push(SpeedRemedyAction {
            kind: SpeedRemedyActionKind::EnableShortUtteranceBypass,
            payload: None,
        });
    }
    if proxy_env.fake_ip_hijacked {
        remedies.push(SpeedRemedyAction {
            kind: SpeedRemedyActionKind::CopyClashDirectRules,
            payload: Some(CLASH_DIRECT_RULES_SNIPPET.to_string()),
        });
    }

    let grade = match estimated_ms {
        Some(ms) if ms <= 800 => SpeedHealthGrade::Excellent,
        Some(ms) if ms <= 1_450 => SpeedHealthGrade::Good,
        Some(ms) if ms <= 2_600 => SpeedHealthGrade::Slow,
        Some(_) => SpeedHealthGrade::Bottleneck,
        None => SpeedHealthGrade::Good,
    };

    let bottleneck = match grade {
        SpeedHealthGrade::Excellent | SpeedHealthGrade::Good => SpeedBottleneckKind::HealthyFast,
        SpeedHealthGrade::Slow | SpeedHealthGrade::Bottleneck => {
            if waterfall.avg_asr_final_ms.unwrap_or(0) > waterfall.avg_llm_done_ms.unwrap_or(0) {
                SpeedBottleneckKind::AsrEndpointSlow
            } else {
                SpeedBottleneckKind::LlmEndpointSlow
            }
        }
    };

    (grade, bottleneck, estimated_ms, None, remedies)
}

pub async fn run_speed_doctor(input: SpeedDoctorInput) -> SpeedDoctorReport {
    let waterfall = summarize_dictation_waterfall(&input.recent_sessions, HISTORY_WATERFALL_MAX_SAMPLES);
    let llm_race_target = input
        .llm_upstream_probe_url
        .as_deref()
        .or(input.llm_base_url.as_deref());

    let (proxy_env, effective_proxy_url) = probe_proxy_environment(
        input.asr_probe_url.as_deref(),
        input.llm_base_url.as_deref(),
        input.llm_upstream_probe_url.as_deref(),
    )
    .await;

    let asr_race_fut = probe_endpoint_race(
        &input.active_asr_provider,
        input.asr_probe_url.as_deref(),
        input.asr_is_local,
        input.asr_bypasses_system_proxy,
        effective_proxy_url.as_deref(),
        input.include_live_network_probe,
    );

    let llm_race_fut = probe_endpoint_race(
        &input.active_llm_provider,
        llm_race_target,
        false,
        input.llm_bypasses_system_proxy,
        effective_proxy_url.as_deref(),
        input.include_live_network_probe,
    );

    let llm_stream_fut = async {
        if input.include_live_network_probe && input.llm_configured {
            probe_llm_streaming(
                &input.active_llm_provider,
                input.llm_base_url.as_deref(),
                input.llm_api_key.as_deref(),
                &input.llm_model,
                input.llm_thinking_enabled,
                input.llm_bypasses_system_proxy,
            )
            .await
        } else {
            LlmStreamingProbeResult {
                probed: false,
                provider_id: input.active_llm_provider.clone(),
                model: input.llm_model.clone(),
                connect_and_headers_ms: None,
                ttft_ms: None,
                total_ms: None,
                reasoning_tokens: None,
                cached_prompt_tokens: None,
                suspected_thinking_stall_ms: None,
                error: None,
            }
        }
    };

    let (asr_race, llm_race, llm_probe) = tokio::join!(asr_race_fut, llm_race_fut, llm_stream_fut);

    let (grade, primary_bottleneck, estimated_end_to_end_ms, potential_savings_ms, remedies) =
        evaluate_speed_verdict(&input, &proxy_env, &asr_race, &llm_race, &llm_probe, &waterfall);

    SpeedDoctorReport {
        generated_at: Utc::now().to_rfc3339(),
        grade,
        primary_bottleneck,
        estimated_end_to_end_ms,
        potential_savings_ms,
        proxy_env,
        asr_race,
        llm_race,
        llm_probe,
        waterfall,
        remedies,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        ContextEvidenceSnapshot, ContextUsageSnapshot, DictationLatency, InsertStatus, PolishMode,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_session(total_ms: u64, mic_ms: u64, asr_ms: u64, llm_done_ms: u64, bypass: bool) -> DictationSession {
        DictationSession {
            id: format!("s-{total_ms}"),
            created_at: "2026-11-30T00:00:00Z".into(),
            raw_transcript: "测试".into(),
            final_text: "测试".into(),
            mode: PolishMode::Light,
            app_bundle_id: None,
            app_name: Some("Cursor".into()),
            window_title: None,
            app_profile_id: None,
            app_profile_label: None,
            dictionary_entry_count: None,
            duration_ms: Some(1200),
            insert_status: InsertStatus::Inserted,
            error_code: None,
            latency: Some(DictationLatency {
                mic_ready_ms: Some(mic_ms),
                asr_final_ms: Some(asr_ms),
                llm_first_token_ms: if bypass { None } else { Some(asr_ms + 180) },
                llm_done_ms: if bypass { None } else { Some(llm_done_ms) },
                insert_done_ms: Some(total_ms),
                total_ms: Some(total_ms),
                fast_bypass_reason: bypass.then(|| "shortUtterance".into()),
                ..DictationLatency::default()
            }),
            style_pack: None,
            style_pack_format_validation: None,
            context_usage: ContextUsageSnapshot::default(),
            context_evidence: ContextEvidenceSnapshot::default(),
            scene_recognition_route: None,
            personal_term_correction_count: 0,
            personal_term_corrections: Vec::new(),
        }
    }

    #[test]
    fn fake_ip_detection_matches_rfc2544_clash_surge_block_only() {
        assert!(is_fake_ip_addr("198.18.0.1".parse().unwrap()));
        assert!(is_fake_ip_addr("198.19.240.12".parse().unwrap()));
        assert!(!is_fake_ip_addr("198.17.255.255".parse().unwrap()));
        assert!(!is_fake_ip_addr("198.20.0.1".parse().unwrap()));
        assert!(!is_fake_ip_addr("101.126.30.8".parse().unwrap()));
        assert!(!is_fake_ip_addr("127.0.0.1".parse().unwrap()));
    }

    #[test]
    fn parses_scutil_proxy_http_and_socks_configurations() {
        let http_sample = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 7897\n  HTTPProxy : 127.0.0.1\n  SOCKSEnable : 0\n}";
        let (http_on, socks_on, url) = parse_macos_scutil_proxy(http_sample);
        assert!(http_on);
        assert!(!socks_on);
        assert_eq!(url.as_deref(), Some("http://127.0.0.1:7897"));

        let socks_sample = "<dictionary> {\n  HTTPEnable : 0\n  SOCKSEnable : 1\n  SOCKSPort : 7891\n  SOCKSProxy : 127.0.0.1\n}";
        let (http_on2, socks_on2, url2) = parse_macos_scutil_proxy(socks_sample);
        assert!(!http_on2);
        assert!(socks_on2);
        assert_eq!(url2.as_deref(), Some("socks5h://127.0.0.1:7891"));
    }

    #[test]
    fn ifconfig_parser_ignores_idle_ipv6_utuns_and_detects_ipv4_tun() {
        let sample = "\
utun0: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1380
\tinet6 fe80::1%utun0 prefixlen 64 scopeid 0x11
utun4: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 9000
\tinet 198.18.0.1 --> 198.18.0.1 netmask 0xffff0000
\tinet6 fe80::2%utun4 prefixlen 64 scopeid 0x15
";
        let active = parse_macos_active_tun_interfaces(sample);
        assert_eq!(active, vec!["utun4".to_string()]);
    }

    #[test]
    fn waterfall_summary_computes_median_stage_spans_and_fast_bypass_count() {
        let sessions = vec![
            sample_session(520, 60, 110, 480, false),
            sample_session(680, 70, 130, 630, false),
            sample_session(90, 50, 65, 65, true),
        ];
        let summary = summarize_dictation_waterfall(&sessions, 20);
        assert_eq!(summary.sample_count, 3);
        assert_eq!(summary.median_total_ms, Some(520));
        assert_eq!(summary.fast_bypass_count, 1);
        assert_eq!(summary.avg_mic_ready_ms, Some(60));
        assert_eq!(summary.avg_asr_final_ms, Some(101));
    }

    #[test]
    fn verdict_identifies_hidden_thinking_and_tun_hijack_accurately() {
        let base_input = SpeedDoctorInput {
            active_asr_provider: "volcengine".into(),
            asr_configured: true,
            asr_probe_url: Some("wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async".into()),
            asr_is_local: false,
            asr_bypasses_system_proxy: true,
            active_llm_provider: "ark".into(),
            llm_configured: true,
            llm_base_url: Some("https://ark.cn-beijing.volces.com/api/v3".into()),
            llm_upstream_probe_url: None,
            llm_api_key: Some("test".into()),
            llm_model: "doubao-seed-2-0-pro".into(),
            llm_thinking_enabled: true,
            llm_bypasses_system_proxy: true,
            short_utterance_bypass_enabled: true,
            include_live_network_probe: true,
            recent_sessions: Vec::new(),
        };

        let proxy_env = ProxyEnvironmentProbe {
            env_proxy_configured: false,
            system_http_proxy_enabled: false,
            system_socks_proxy_enabled: false,
            tun_interface_detected: false,
            tun_interface_names: Vec::new(),
            fake_ip_hijacked: false,
            resolved_ips: vec!["101.126.30.8".into()],
            loopback_accelerator_active: false,
        };
        let fast_race = EndpointRouteRace {
            target_label: "ark".into(),
            host: "ark.cn-beijing.volces.com".into(),
            is_domestic: true,
            is_local: false,
            stype_bypasses_system_proxy: true,
            direct_ms: Some(42),
            direct_error: None,
            proxy_ms: Some(1520),
            proxy_error: None,
            detour_slowdown_ratio: Some(36.2),
            physical_nic_ms: Some(28),
        };
        let thinking_probe = LlmStreamingProbeResult {
            probed: true,
            provider_id: "ark".into(),
            model: "doubao-seed-2-0-pro".into(),
            connect_and_headers_ms: Some(48),
            ttft_ms: Some(2450),
            total_ms: Some(2520),
            reasoning_tokens: Some(412),
            cached_prompt_tokens: Some(0),
            suspected_thinking_stall_ms: Some(2402),
            error: None,
        };

        let (grade, kind, _, savings, remedies) = evaluate_speed_verdict(
            &base_input,
            &proxy_env,
            &fast_race,
            &fast_race,
            &thinking_probe,
            &DictationWaterfallSummary::default(),
        );
        assert_eq!(grade, SpeedHealthGrade::Bottleneck);
        assert_eq!(kind, SpeedBottleneckKind::LlmHiddenThinking);
        assert!(savings.unwrap_or(0) > 2000);
        assert_eq!(remedies[0].kind, SpeedRemedyActionKind::DisableLlmThinking);
    }

    #[tokio::test]
    async fn streaming_probe_extracts_ttft_reasoning_and_cached_tokens() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = socket.read(&mut buf).await;
            let sse = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens_details\":{\"cached_tokens\":384},\"completion_tokens_details\":{\"reasoning_tokens\":29}}}\n\n",
                "data: [DONE]\n\n"
            );
            socket.write_all(sse.as_bytes()).await.unwrap();
        });

        let res = probe_llm_streaming(
            "ark",
            Some(&format!("http://{addr}/api/v3")),
            None,
            "doubao-seed-2-0-mini",
            false,
            true,
        )
        .await;
        server.await.unwrap();

        assert!(res.probed);
        assert!(res.error.is_none());
        assert!(res.ttft_ms.unwrap_or(0) >= 1);
        assert_eq!(res.reasoning_tokens, Some(29));
        assert_eq!(res.cached_prompt_tokens, Some(384));
    }

    #[test]
    fn verdict_detects_redir_host_tun_detour_via_physical_nic_delta() {
        let input = SpeedDoctorInput {
            active_asr_provider: "volcengine".into(),
            asr_configured: true,
            asr_probe_url: Some("wss://openspeech.bytedance.com/api/v3/sauc/bigmodel".into()),
            asr_is_local: false,
            asr_bypasses_system_proxy: true,
            active_llm_provider: "ark".into(),
            llm_configured: true,
            llm_base_url: Some("https://ark.cn-beijing.volces.com/api/v3".into()),
            llm_upstream_probe_url: None,
            llm_api_key: None,
            llm_model: "doubao-seed-2-0-mini".into(),
            llm_thinking_enabled: false,
            llm_bypasses_system_proxy: true,
            short_utterance_bypass_enabled: true,
            include_live_network_probe: true,
            recent_sessions: Vec::new(),
        };
        let proxy_env = ProxyEnvironmentProbe {
            env_proxy_configured: false,
            system_http_proxy_enabled: false,
            system_socks_proxy_enabled: false,
            tun_interface_detected: true,
            tun_interface_names: vec!["utun1024".into()],
            fake_ip_hijacked: false,
            resolved_ips: vec!["101.126.30.8".into()],
            loopback_accelerator_active: false,
        };
        let hijacked_race = EndpointRouteRace {
            target_label: "ark".into(),
            host: "ark.cn-beijing.volces.com".into(),
            is_domestic: true,
            is_local: false,
            stype_bypasses_system_proxy: true,
            direct_ms: Some(980),
            direct_error: None,
            proxy_ms: None,
            proxy_error: None,
            detour_slowdown_ratio: None,
            physical_nic_ms: Some(36),
        };
        let probe = LlmStreamingProbeResult {
            probed: false,
            provider_id: "ark".into(),
            model: "doubao-seed-2-0-mini".into(),
            connect_and_headers_ms: None,
            ttft_ms: None,
            total_ms: None,
            reasoning_tokens: None,
            cached_prompt_tokens: None,
            suspected_thinking_stall_ms: None,
            error: None,
        };
        let (grade, kind, _, savings, remedies) = evaluate_speed_verdict(
            &input,
            &proxy_env,
            &hijacked_race,
            &hijacked_race,
            &probe,
            &DictationWaterfallSummary::default(),
        );
        assert_eq!(grade, SpeedHealthGrade::Bottleneck);
        assert_eq!(kind, SpeedBottleneckKind::TunFakeIpHijack);
        assert_eq!(savings, Some(944));
        assert_eq!(remedies[0].kind, SpeedRemedyActionKind::CopyClashDirectRules);
    }
}
